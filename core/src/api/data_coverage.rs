//! # data_coverage.rs — классификация покрытия parquet по временному окну

use std::path::{Path, PathBuf};

/// Результат проверки наличия минутных баров для окна оптимизации.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoverageClass {
    /// `first <= start` и `last >= end` — данные полностью покрывают окно.
    Covers,
    /// Данные есть, но `last < end` — нужен update.
    Partial,
    /// Нет parquet или `first > end` — нужен add.
    Missing,
    /// Листинг позже `start` и хвост не дотягивает до `end` — нужен докат.
    ListingAfterStart,
}

/// Классифицировать покрытие символа для окна `[start_ms, end_ms]`.
///
/// Читает first/last `open_time` из metadata parquet-файлов в `data_dir/{symbol}/`.
/// Не вызывает `download_data.py check`.
pub fn classify_symbol_coverage(
    symbol: &str,
    start_ms: i64,
    end_ms: i64,
    data_dir: &Path,
) -> CoverageClass {
    let symbol_dir = data_dir.join(symbol);
    let (first_ts, last_ts) = match scan_symbol_timestamps(&symbol_dir) {
        Ok(ts) => ts,
        Err(_) => return CoverageClass::Missing,
    };
    classify_from_timestamps(first_ts, last_ts, start_ms, end_ms)
}

/// Длина минутного бара: свеча с open_time=T покрывает [T, T+60с).
/// Последняя свеча в файле считается закрывающей окно, даже если его конец
/// попадает внутрь этой минуты (иначе каждый прогон до последнего бара
/// считался бы недокачанным и лез в сеть за хвостом).
const BAR_MS: i64 = 60_000;

/// Классификация по уже известным границам данных (для тестов и переиспользования).
pub(crate) fn classify_from_timestamps(
    first_ts: Option<i64>,
    last_ts: Option<i64>,
    start_ms: i64,
    end_ms: i64,
) -> CoverageClass {
    let (Some(first), Some(last)) = (first_ts, last_ts) else {
        return CoverageClass::Missing;
    };
    if first > end_ms {
        return CoverageClass::Missing;
    }
    if last + BAR_MS <= end_ms {
        // Хвост не дотягивает до конца окна: если данные начинаются
        // позже start (листинг внутри окна) — ListingAfterStart,
        // иначе обычная недокачка (Partial).
        if first > start_ms {
            return CoverageClass::ListingAfterStart;
        }
        return CoverageClass::Partial;
    }
    // last >= end: данные покрывают конец окна. Если первый бар позже
    // start — это нормальный листинг внутри окна, данные полные.
    CoverageClass::Covers
}

/// Дыра внутри данных: (последний бар до дыры, первый бар после неё), мс.
pub type Hole = (i64, i64);

/// Файл с дырами, которых нет у самой биржи (пишет `download_data.py repair`).
fn exchange_gaps_path(data_dir: &Path) -> PathBuf {
    data_dir.join("exchange_gaps.json")
}

fn known_exchange_gaps(symbol: &str, data_dir: &Path) -> Vec<Hole> {
    let Ok(text) = std::fs::read_to_string(exchange_gaps_path(data_dir)) else {
        return Vec::new();
    };
    let Ok(json) = serde_json::from_str::<serde_json::Value>(&text) else {
        return Vec::new();
    };
    json.get(symbol)
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|p| Some((p.get(0)?.as_i64()?, p.get(1)?.as_i64()?)))
                .collect()
        })
        .unwrap_or_default()
}

/// Все `open_time` одного parquet-файла (читается только первый столбец).
fn read_open_times(path: &Path) -> Result<Vec<i64>, String> {
    use arrow::array::Int64Array;
    use parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder;
    use parquet::arrow::ProjectionMask;

    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let builder = ParquetRecordBatchReaderBuilder::try_new(file).map_err(|e| e.to_string())?;
    let mask = ProjectionMask::roots(builder.parquet_schema(), [0]);
    let reader = builder.with_projection(mask).build().map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for batch in reader {
        let batch = batch.map_err(|e| e.to_string())?;
        let col = batch
            .column(0)
            .as_any()
            .downcast_ref::<Int64Array>()
            .ok_or_else(|| "open_time не Int64".to_string())?;
        out.extend(col.iter().flatten());
    }
    Ok(out)
}

/// Дыры по отсортированным меткам времени: расстояние между соседними
/// барами больше `step_ms`, и дыра не входит в список известных
/// («у биржи этих данных нет»).
pub(crate) fn holes_from_timestamps(ts: &[i64], step_ms: i64, known: &[Hole]) -> Vec<Hole> {
    ts.windows(2)
        .filter(|w| w[1] - w[0] > step_ms)
        .map(|w| (w[0], w[1]))
        .filter(|(a, b)| !known.iter().any(|(ka, kb)| ka <= a && kb >= b))
        .collect()
}

/// Найти дыры между минутными барами внутри окна `[start_ms, end_ms]`.
///
/// Читает только те месячные файлы, которые пересекаются с окном. Дыры,
/// которые биржа физически не отдаёт (уже проверены `repair`), пропускаются —
/// иначе мы бы пытались докачать их при каждом запуске.
pub fn find_holes(symbol: &str, start_ms: i64, end_ms: i64, data_dir: &Path) -> Vec<Hole> {
    let symbol_dir = data_dir.join(symbol);
    let Ok(rd) = std::fs::read_dir(&symbol_dir) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = rd
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("parquet"))
        .collect();
    files.sort();

    let mut ts: Vec<i64> = Vec::new();
    for f in &files {
        // Имя файла YYYY-MM.parquet: пропускаем месяцы вне окна.
        if let Some(stem) = f.file_stem().and_then(|s| s.to_str()) {
            if let (Some(y), Some(m)) = (
                stem.get(0..4).and_then(|v| v.parse::<i32>().ok()),
                stem.get(5..7).and_then(|v| v.parse::<u32>().ok()),
            ) {
                use chrono::TimeZone;
                let lo = chrono::Utc.with_ymd_and_hms(y, m, 1, 0, 0, 0).single();
                let hi = if m == 12 {
                    chrono::Utc.with_ymd_and_hms(y + 1, 1, 1, 0, 0, 0).single()
                } else {
                    chrono::Utc.with_ymd_and_hms(y, m + 1, 1, 0, 0, 0).single()
                };
                if let (Some(lo), Some(hi)) = (lo, hi) {
                    if hi.timestamp_millis() <= start_ms || lo.timestamp_millis() > end_ms {
                        continue;
                    }
                }
            }
        }
        match read_open_times(f) {
            Ok(mut v) => ts.append(&mut v),
            Err(e) => tracing::warn!("поиск дыр {symbol}: {}: {e}", f.display()),
        }
    }
    ts.retain(|t| *t >= start_ms && *t <= end_ms);
    ts.sort_unstable();
    ts.dedup();
    holes_from_timestamps(&ts, 60_000, &known_exchange_gaps(symbol, data_dir))
}

/// Сканирует каталог символа и возвращает (first_open_time, last_open_time) в ms.
fn scan_symbol_timestamps(dir: &Path) -> Result<(Option<i64>, Option<i64>), String> {
    if !dir.is_dir() {
        return Ok((None, None));
    }

    let mut parquet_files: Vec<PathBuf> = std::fs::read_dir(dir)
        .map_err(|e| e.to_string())?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("parquet"))
        .collect();

    if parquet_files.is_empty() {
        return Ok((None, None));
    }

    parquet_files.sort();
    let first_ts = read_first_open_time(parquet_files.first().unwrap())?;
    let last_ts = read_last_open_time(parquet_files.last().unwrap())?;
    Ok((first_ts, last_ts))
}

/// Границы локальных данных символа: (первый, последний open_time), мс.
/// `None`, если parquet-файлов нет или не удалось прочитать метаданные.
pub fn symbol_time_bounds(symbol: &str, data_dir: &Path) -> Option<(i64, i64)> {
    let (first, last) = scan_symbol_timestamps(&data_dir.join(symbol)).ok()?;
    Some((first?, last?))
}

fn read_last_open_time(path: &Path) -> Result<Option<i64>, String> {
    use parquet::file::reader::{FileReader, SerializedFileReader};
    use parquet::file::statistics::Statistics;

    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let reader = SerializedFileReader::new(file).map_err(|e| e.to_string())?;
    let meta = reader.metadata();

    let mut max_ts: Option<i64> = None;
    for rg_idx in 0..meta.num_row_groups() {
        let rg = meta.row_group(rg_idx);
        if rg.num_columns() == 0 {
            continue;
        }
        if let Some(stats) = rg.column(0).statistics() {
            if let Statistics::Int64(typed) = stats {
                if typed.has_min_max_set() {
                    if let Some(v) = typed.max_opt() {
                        max_ts = Some(max_ts.map_or(*v, |m: i64| m.max(*v)));
                    }
                }
            }
        }
    }
    Ok(max_ts)
}

fn read_first_open_time(path: &Path) -> Result<Option<i64>, String> {
    use parquet::file::reader::{FileReader, SerializedFileReader};
    use parquet::file::statistics::Statistics;

    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let reader = SerializedFileReader::new(file).map_err(|e| e.to_string())?;
    let meta = reader.metadata();

    let mut min_ts: Option<i64> = None;
    for rg_idx in 0..meta.num_row_groups() {
        let rg = meta.row_group(rg_idx);
        if rg.num_columns() == 0 {
            continue;
        }
        if let Some(stats) = rg.column(0).statistics() {
            if let Statistics::Int64(typed) = stats {
                if typed.has_min_max_set() {
                    if let Some(v) = typed.min_opt() {
                        min_ts = Some(min_ts.map_or(*v, |m: i64| m.min(*v)));
                    }
                }
            }
        }
    }
    Ok(min_ts)
}

#[cfg(test)]
mod tests {
    use super::*;

    const START: i64 = 1_700_000_000_000;
    const END: i64 = 1_700_086_400_000;

    #[test]
    fn covers_when_range_fully_inside_data() {
        assert_eq!(
            classify_from_timestamps(Some(START - 1_000), Some(END + 1_000), START, END),
            CoverageClass::Covers
        );
    }

    #[test]
    fn partial_when_last_before_end() {
        assert_eq!(
            classify_from_timestamps(Some(START - 1_000), Some(END - 2 * BAR_MS), START, END),
            CoverageClass::Partial
        );
    }

    #[test]
    fn last_bar_covering_end_is_covers() {
        // Последняя минутная свеча начинается за секунду до конца окна,
        // но её минута накрывает конец окна — докачка не нужна.
        assert_eq!(
            classify_from_timestamps(Some(START - 1_000), Some(END - 1_000), START, END),
            CoverageClass::Covers
        );
    }

    #[test]
    fn missing_when_no_timestamps() {
        assert_eq!(
            classify_from_timestamps(None, None, START, END),
            CoverageClass::Missing
        );
    }

    #[test]
    fn covers_when_listing_inside_window_with_full_tail() {
        // Тикер залистен внутри окна (first > start), но хвост дотягивает
        // до конца окна — данных достаточно, повторно качать не нужно.
        assert_eq!(
            classify_from_timestamps(Some(START + 1_000), Some(END + 1_000), START, END),
            CoverageClass::Covers
        );
    }

    #[test]
    fn listing_after_start_only_when_tail_missing() {
        // Листинг внутри окна + недокачанный хвост — единственный случай
        // для ListingAfterStart; с полным хвостом это Covers.
        assert_eq!(
            classify_from_timestamps(Some(START + 1_000), Some(END - 2 * BAR_MS), START, END),
            CoverageClass::ListingAfterStart
        );
        assert_eq!(
            classify_from_timestamps(Some(START + 1_000), Some(END + 1_000), START, END),
            CoverageClass::Covers
        );
    }

    #[test]
    fn listing_after_start_when_first_after_start() {
        assert_eq!(
            classify_from_timestamps(Some(START + 1_000), Some(END - 2 * BAR_MS), START, END),
            CoverageClass::ListingAfterStart
        );
    }

    #[test]
    fn holes_found_between_bars() {
        let ts = [0, 60_000, 120_000, 600_000, 660_000];
        assert_eq!(holes_from_timestamps(&ts, 60_000, &[]), vec![(120_000, 600_000)]);
    }

    #[test]
    fn known_exchange_gap_is_ignored() {
        let ts = [0, 60_000, 600_000];
        assert!(holes_from_timestamps(&ts, 60_000, &[(60_000, 600_000)]).is_empty());
        // известная дыра меньше найденной — не скрывает её
        assert_eq!(
            holes_from_timestamps(&ts, 60_000, &[(60_000, 120_000)]),
            vec![(60_000, 600_000)]
        );
    }

    #[test]
    fn no_holes_in_continuous_data() {
        let ts: Vec<i64> = (0..100).map(|i| i * 60_000).collect();
        assert!(holes_from_timestamps(&ts, 60_000, &[]).is_empty());
    }

    #[test]
    fn missing_dir_returns_missing() {
        let dir = std::env::temp_dir().join("backtester_coverage_missing_test");
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(
            classify_symbol_coverage("NOPEUSDT", START, END, &dir),
            CoverageClass::Missing
        );
    }
}
