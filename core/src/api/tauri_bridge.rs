//! # tauri_bridge.rs — Tauri команды для UI
//!
//! Все команды вызываются через `invoke()` из Svelte.
//! Для потоковых данных (прогресс, live updates) — emit events.
//!
//! ## Команды MVP
//! - `get_symbols` → список доступных тикеров
//! - `get_candles` → свечи для графика
//! - `run_backtest` → запуск прогона, возвращает BacktestResult
//!
//! ## Использование из Svelte
//! ```typescript
//! import { invoke } from '@tauri-apps/api/core';
//! const result = await invoke('run_backtest', { config });
//! ```

use crate::backtest::runner::BacktestRunner;
use crate::data::Exchange;
use crate::data::{aggregate_candles, ArrowStore, ParquetLoader};
use crate::optimizer::metrics::{OptimizationTable, OptimizationTarget, OptimizedConfig};
use crate::optimizer::parameter_space::{ParameterGrid, ParameterRange};
use crate::optimizer::runner::{OptimizerOutput, OptimizerRunConfig, OptimizerRunner, ProgressCallback, DEFAULT_TOP_K_CACHE};
use crate::api::candle_cache::CandleCache;
use crate::api::data_coverage::{classify_symbol_coverage, CoverageClass};
use crate::api::state::{opt_pool, AppBridgeState, RangeCache};
use crate::storage::optimizer_history_db::{self, SaveOptimizerHistoryInput};
use crate::types::{
    BacktestConfig, BacktestMetrics, BacktestResult, BacktesterError, Candle, EquityPoint, Fill,
    GridBotConfig, GridDirection, PumpFilterConfig, RsiFilterConfig, SmaFilterConfig,
    StrategyConfig, StrategyType,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use chrono::{DateTime, NaiveDate, Utc};
use tauri::{Emitter, State, Window};

/// Максимум точек equity для передачи в UI (полный прогон считается в ядре)
/// Запрос свечей для отображения на графике
#[derive(Debug, Deserialize)]
pub struct CandleRequest {
    #[serde(default)]
    pub exchange: Exchange,
    pub symbol: String,
    pub from_ts: i64,
    pub to_ts: i64,
    /// Длина бара в миллисекундах. 60000 = M1 (без агрегации).
    /// Для 5m/15m/1h/... ядро само склеит M1-свечи и вернёт готовые бары.
    #[serde(default = "default_interval_ms")]
    pub interval_ms: i64,
}

/// Длина бара по умолчанию — 1 минута.
fn default_interval_ms() -> i64 {
    60_000
}

/// Ответ со свечами
#[derive(Debug, Serialize)]
pub struct CandleResponse {
    pub candles: Vec<Candle>,
    pub total_count: usize,
}

/// Получить список доступных символов
#[tauri::command]
pub async fn get_symbols(exchange: Option<Exchange>) -> Result<Vec<String>, String> {
    let loader = ParquetLoader::new(exchange.unwrap_or_default().data_dir());
    Ok(loader.available_symbols())
}

#[tauri::command]
pub async fn get_instrument_info(symbol: String, exchange: Option<Exchange>) -> Result<crate::data::exchange::InstrumentInfo, String> {
    crate::data::exchange::instrument_info(exchange.unwrap_or_default(), &symbol).await
}

/// Получить свечи для отображения на графике.
///
/// Агрегация M1-свечей в бары запрошенного таймфрейма выполняется в ядре
/// (Rust), а не в браузере. Полный ArrowStore символа держится в памяти
/// (`store_cache`) — диск трогается только один раз при первом показе
/// символа. Готовые бары кэшируются по `symbol|interval_ms` (без диапазона),
/// поэтому любая смена таймфрейма, возврат из оптимизатора и зум
/// обслуживаются из памяти мгновенно, независимо от запрошенного from/to.
#[tauri::command]
pub async fn get_candles(
    request: CandleRequest,
    state: State<'_, AppBridgeState>,
) -> Result<CandleResponse, String> {
    let interval_ms = request.interval_ms.max(1);
    let from_ts = request.from_ts;
    let to_ts = request.to_ts;
    let cache_key = CandleCache::key(&request.exchange.cache_key(&request.symbol), interval_ms, from_ts, to_ts);
    let range_key = RangeCache::key(&request.exchange.cache_key(&request.symbol), from_ts, to_ts);

    let t_total = Instant::now();

    // ВАРИАНТ А: грузим НЕ всю историю символа, а только окно графика
    // [from_ts, to_ts]. У старых монет (AAVE/XRP/DOGE) полная история ~2.7M
    // свечей (~7с), окно 7 дней — ~672 свечи (~0.1с). Кэш по диапазону
    // range_cache отдаёт повторный показ того же окна из памяти. store_cache
    // (весь стор) НЕ трогаем — он нужен бэктесту целиком.
    let t_disk = Instant::now();
    let (store, from_cache) = if let Some(cached) = state.range_cache.get(&range_key) {
        (cached, true)
    } else {
        let loaded = match load_store(request.exchange, &request.symbol, from_ts, to_ts) {
            Ok(s) => Arc::new(s),
            Err(e) => {
                tracing::error!("Ошибка загрузки диапазона {}: {}", request.symbol, e);
                Arc::new(ArrowStore::new(request.symbol.clone(), Vec::new()))
            }
        };
        state.range_cache.insert(range_key.clone(), Arc::clone(&loaded));
        (loaded, false)
    };
    if from_cache {
        tracing::info!(
            "[ТАЙМЕР] ТИКЕР {}: окно из ПАМЯТИ ({:.2} мс)",
            request.symbol,
            t_total.elapsed().as_secs_f64() * 1000.0
        );
    } else {
        tracing::info!(
            "[ТАЙМЕР] ТИКЕР {}: загрузка окна с ДИСКА {:.2} мс ({} свечей в окне)",
            request.symbol,
            t_disk.elapsed().as_secs_f64() * 1000.0,
            store.len()
        );
    }

    // Агрегация ТФ считается по загруженному окну (оно уже ограничено
    // диапазоном). Ключ кэша включает диапазон, чтобы зум/сдвиг окна не
    // «отравляли» кэш узким диапазоном.
    let all_bars = if let Some(cached) = state.candle_cache.get(&cache_key) {
        tracing::info!(
            "[ТАЙМЕР] ТФ {}|{}м: агрегация из КЭША ({:.2} мс)",
            request.symbol,
            interval_ms / 60_000,
            t_total.elapsed().as_secs_f64() * 1000.0
        );
        cached
    } else {
        let t_agg = Instant::now();
        let raw = store.candles();
        let bars = if interval_ms <= 60_000 {
            raw.to_vec()
        } else {
            aggregate_candles(raw, interval_ms)
        };
        state.candle_cache.insert(cache_key.clone(), bars.clone());
        tracing::info!(
            "[ТАЙМЕР] ТФ {}|{}м: агрегация с ВЫЧИСЛЕНИЕМ {:.2} мс ({} баров, окно {} свечей)",
            request.symbol,
            interval_ms / 60_000,
            t_agg.elapsed().as_secs_f64() * 1000.0,
            bars.len(),
            store.len()
        );
        bars
    };

    let start = all_bars.partition_point(|c| c.open_time < request.from_ts);
    let end = all_bars.partition_point(|c| c.open_time <= request.to_ts);
    let candles = all_bars[start..end].to_vec();

    tracing::info!(
        "[ТАЙМЕР] ИТОГ get_candles {}|{}м: {:.2} мс → вернули {} баров",
        request.symbol,
        interval_ms / 60_000,
        t_total.elapsed().as_secs_f64() * 1000.0,
        candles.len()
    );

    Ok(CandleResponse {
        candles,
        total_count: all_bars.len(),
    })
}

/// Запустить бэктест и вернуть результат
#[tauri::command]
pub async fn run_backtest(
    app: tauri::AppHandle,
    mut config: BacktestConfig,
    exchange: Option<Exchange>,
    _use_cache: Option<bool>,
    state: State<'_, AppBridgeState>,
) -> Result<BacktestResult, String> {
    let exchange = exchange.unwrap_or(config.exchange);
    config.exchange = exchange;
    let cfg_start = config.start_time;
    let cfg_end = config.end_time;
    // Берём Arc<StoreCache> до замыкания: State нельзя перемещать в spawn_blocking.
    let store_cache = Arc::clone(&state.store_cache);
    let result = tauri::async_runtime::spawn_blocking({
        // Предпочитаем полный стор из кэша графика (без повторного чтения диска).
        // Бэктесту нужен ПОЛНЫЙ стор символа (весь диапазон прогона), а не
        // только окно графика. store_cache держим полным: если его нет —
        // грузим весь стор с диска и кладём в кэш (защита от гонки внутри
        // StoreCache). ВАЖНО: get_candles НЕ наполняет store_cache (он грузит
        // только окно графика в range_cache), поэтому здесь сами наполняем.
        let symbol_for_load = config.symbol.clone();
        let from_ts = cfg_start;
        let to_ts = cfg_end;
        let symbol = config.symbol.clone();
        move || -> std::result::Result<BacktestResult, BacktesterError> {
            if from_ts > to_ts {
                return Err(BacktesterError::DataLoadError(format!(
                    "некорректный диапазон бэктеста: start_time ({from_ts}) > end_time ({to_ts})"
                )));
            }

            // Проверяем покрытие запрошенного диапазона локальными
            // данными. Если хвост не дотягивает до конца окна (например,
            // бэктест 16.08..17.08 при уже скачанном 16.08), докачиваем
            // недостающие бары, чтобы прогон не заканчивался раньше
            // end_time. Без этого бэктест тихо останавливается на 16.08,
            // а ошибка "нет свечей" не поднимается, т.к. в диапазоне есть
            // хотя бы одна (старая) свеча.
            emit_backtest_status(&app, "Checking data...");
            let data_dir = exchange.data_dir();
            let coverage = classify_symbol_coverage(&symbol, from_ts, to_ts, &data_dir);

            // 1) Недостающее начало истории: качаем ТОЛЬКО бары раньше
            // первого локального, а не весь диапазон заново. Делаем это лишь
            // если монета уже торговалась на бирже раньше выбранной даты;
            // дату листинга знает кэш загрузчика (пока кэша нет — одна
            // пробная докачка, после неё кэш появится).
            if let Some((first_ms, _)) =
                crate::api::data_coverage::symbol_time_bounds(&symbol, &data_dir)
            {
                if first_ms > from_ts + 60_000 {
                    let listed_ms = read_listing_ms(&symbol, &data_dir);
                    if listed_ms.map_or(true, |l| l < from_ts + 60_000) {
                        let head = download_bars_blocking(
                            exchange,
                            &app,
                            &symbol,
                            "add",
                            Some(&start_date_iso(from_ts)),
                            &end_date_iso(first_ms - 1),
                            &store_cache,
                        );
                        // Дата листинга оказалась позже окна (например, кэша
                        // ещё не было) — это не ошибка: качать нечего.
                        if let Err(e) = head {
                            let msg = e.to_string();
                            if msg.contains("no bars in the window") {
                                tracing::info!("БЭКТЕСТ {}: голова истории не нужна ({})", symbol, msg);
                            } else {
                                return Err(e);
                            }
                        }
                    }
                }
            }

            // 2) Остальное покрытие окна: хвост не дотягивает до конца
            // периода или данных нет вовсе. Дальше прогон пойдёт по
            // фактически доступным данным: DataFeed остановится на последнем
            // баре, поэтому неполный «сегодняшний» день — норма, а не повод
            // для ошибки.
            match coverage {
                CoverageClass::Partial | CoverageClass::ListingAfterStart => {
                    download_bars_blocking(
                        exchange,
                        &app,
                        &symbol,
                        "update",
                        None,
                        &end_date_iso(to_ts),
                        &store_cache,
                    )?;
                }
                CoverageClass::Missing => {
                    download_bars_blocking(
                        exchange,
                        &app,
                        &symbol,
                        "add",
                        Some(&start_date_iso(from_ts)),
                        &end_date_iso(to_ts),
                        &store_cache,
                    )?;
                }
                CoverageClass::Covers => {}
            }

            // Дыры внутри истории (пропуск свечей посреди периода): хвостовая
            // докачка выше их не видит. Докачиваем недостающие свечи с биржи.
            let mut label = String::new();
            let healed = heal_holes(exchange, &symbol, from_ts, to_ts, None, |line| {
                tracing::info!("БЭКТЕСТ repair[{}]: {}", symbol, line);
                if let Some(text) = download_status_line(&mut label, line) {
                    emit_backtest_status(&app, &text);
                }
            })
            .map_err(BacktesterError::DataLoadError)?;
            if healed {
                store_cache.clear();
            }

            emit_backtest_status(&app, "Loading candles...");

            let count_in_range = |store: &ArrowStore| -> usize {
                store
                    .candles()
                    .iter()
                    .filter(|c| c.open_time >= from_ts && c.open_time <= to_ts)
                    .count()
            };

            // Полный стор из кэша (или грузим весь с диска и кэшируем).
            let (full_store, from_cache) = store_cache.get_or_load(
                &exchange.cache_key(&symbol_for_load),
                || match load_store_full(exchange, &symbol_for_load) {
                    Ok(s) => Arc::new(s),
                    Err(e) => {
                        tracing::error!("Ошибка загрузки полного стора {}: {}", symbol_for_load, e);
                        Arc::new(ArrowStore::new(symbol_for_load.clone(), Vec::new()))
                    }
                },
            );
            let source = if from_cache { "memory" } else { "disk" };

            // Если в полном сторе нет свечей в диапазоне бэктеста — грузим
            // именно диапазон (например, символ появился позже start_time).
            let (store, source) = if count_in_range(&full_store) > 0 {
                (full_store, source)
            } else {
                tracing::warn!(
                    "БЭКТЕСТ {}: полный стор есть ({} свечей), но в диапазоне {}..{} — 0; грузим диапазон",
                    symbol,
                    full_store.len(),
                    from_ts,
                    to_ts
                );
                (
                    Arc::new(
                        load_store_for_run(exchange, &symbol, from_ts, to_ts)
                            .map_err(|e| BacktesterError::DataLoadError(e))?,
                    ),
                    "disk",
                )
            };
            let total_in_store = store.len();
            let in_range = count_in_range(&store);
            tracing::info!(
                "БЭКТЕСТ {}: источник={}, стор={} свечей, диапазон => {} свечей к счёту",
                symbol, source, total_in_store, in_range
            );
            if in_range == 0 {
                return Err(BacktesterError::DataLoadError(format!(
                    "нет свечей для {symbol} в диапазоне {from_ts}..{to_ts} \
                     (в сторе {total_in_store} свечей, источник={source}). \
                     Проверьте даты бэктеста и наличие parquet-файлов."
                )));
            }

            let result = BacktestRunner::with_shared_store(store).run(&config)?;
            Ok(BacktestResult {
                debug_data_source: source.to_string(),
                debug_store_candles: total_in_store,
                debug_range_candles: in_range,
                ..result
            })
        }
    })
    .await
    .map_err(|e| format!("ошибка задачи бэктеста: {e}"))?
    .map_err(|e| e.to_string())?;

    tracing::info!(
        "[RESULT DEBUG] fills={} trade_markers={} equity={} trades_metrics={:?}",
        result.fills.len(),
        result.trade_markers.len(),
        result.equity_curve.len(),
        result.metrics.total_trades,
    );

    tracing::info!(
        "[EQUITY DEBUG] до сжатия: len={} first_ts={:?} last_ts={:?} | cfg.start={} cfg.end={}",
        result.equity_curve.len(),
        result.equity_curve.first().map(|p| p.timestamp),
        result.equity_curve.last().map(|p| p.timestamp),
        cfg_start,
        cfg_end,
    );

    Ok(prepare_ui_result(result))
}

/// Скачать/докачать бары с прогрессом под кнопкой Run и сбросить кэши свечей.
///
/// `to_date` ограничивает окно загрузки: для головы истории передаётся день
/// перед первым локальным баром, чтобы не перекачивать уже скачанное.
fn download_bars_blocking(
    exchange: Exchange,
    app: &tauri::AppHandle,
    symbol: &str,
    cmd: &str,
    from_date: Option<&str>,
    to_date: &str,
    store_cache: &crate::api::state::StoreCache,
) -> Result<(), BacktesterError> {
    tracing::info!(
        "БЭКТЕСТ {}: докачиваем бары (команда {}, {} .. {})",
        symbol,
        cmd,
        from_date.unwrap_or("-"),
        to_date
    );
    let mut label = format!("Downloading new {symbol} bars");
    emit_backtest_status(app, &label);
    run_download_data_sync(exchange, symbol, cmd, from_date, Some(to_date), |line| {
        tracing::info!("БЭКТЕСТ download[{}]: {}", symbol, line);
        if let Some(text) = download_status_line(&mut label, line) {
            emit_backtest_status(app, &text);
        }
    })
    .map_err(|e| {
        BacktesterError::DataLoadError(format!(
            "не удалось докачать бары для {symbol} (команда {cmd}): {e}"
        ))
    })?;
    // Кэши сбрасываем, чтобы загрузка полного стора ниже увидела
    // только что скачанные бары.
    store_cache.clear();
    Ok(())
}

/// Диапазоны параметров оптимизатора: [from, to, step]
#[derive(Debug, Deserialize)]
pub struct OptimizerParamGrid {
    pub take_profit_pct: [f64; 3],
    pub so_step_pct: [f64; 3],
    pub so_volume_scale: [f64; 3],
    pub so_step_scale: [f64; 3],
    pub max_so: [f64; 3],
    pub base_order_pct: [f64; 3],
}

fn default_leverage_opt() -> f64 {
    10.0
}

/// Конфигурация запуска оптимизатора (IPC)
#[derive(Debug, Deserialize)]
pub struct OptimizerConfig {
    #[serde(default)]
    pub exchange: Exchange,
    pub symbol: String,
    pub initial_balance: f64,
    pub commission_pct: f64,
    /// Кредитное плечо (как в бэктесте UI).
    #[serde(default = "default_leverage_opt")]
    pub leverage: f64,
    pub start_time: i64,
    pub end_time: i64,
    pub target: String,
    pub param_grid: OptimizerParamGrid,
    /// Порог Max DD (%): прогоны с большей просадкой прерываются и исключаются.
    #[serde(default)]
    pub max_dd_limit: Option<f64>,
    /// Сколько лучших прогонов сохранить в кэш с полным BacktestResult.
    #[serde(default)]
    pub top_k_cache: Option<usize>,
    /// Тип стратегии: original / with_filters
    #[serde(default)]
    pub strategy_type: StrategyType,
    /// Фильтры RSI/SMA/Pump (используются при strategy_type = with_filters)
    #[serde(default)]
    pub rsi_filter: RsiFilterConfig,
    #[serde(default)]
    pub sma_filter: SmaFilterConfig,
    #[serde(default)]
    pub pump_filter: PumpFilterConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OptimizationPointConfig {
    pub take_profit_pct: f64,
    pub so_step_pct: f64,
    pub so_volume_scale: f64,
    pub so_step_scale: f64,
    pub max_so: usize,
    pub base_order_pct: f64,
    pub leverage: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct OptimizationPointResponse {
    pub config: OptimizationPointConfig,
    pub metrics: BacktestMetrics,
    pub score: f64,
    pub rank: usize,
    /// Quality Score (0..100), нормализован по набору текущего прогона
    pub quality_score: f64,
}

#[derive(Debug, Serialize, Clone)]
pub struct OptimizerProgressPayload {
    pub completed: usize,
    pub total: usize,
}

#[derive(Debug, Serialize)]
pub struct OptimizationResultResponse {
    pub points: Vec<OptimizationPointResponse>,
    pub best: OptimizationPointResponse,
    pub total_runs: usize,
    pub elapsed_ms: u64,
    pub cancelled: bool,
}

#[derive(Debug, Serialize)]
pub struct OptimizationHistoryDto {
    pub id: String,
    pub run_at: i64,
    pub symbol: String,
    pub start_time: i64,
    pub end_time: i64,
    pub total_combinations: usize,
    pub table_count: usize,
    pub total_runs: usize,
    pub elapsed_ms: u64,
    pub cancelled: bool,
    pub saved_full_result: bool,
    pub config: Value,
    pub result: Value,
}

#[derive(Debug, Deserialize)]
pub struct SaveOptimizationHistoryRequest {
    pub id: String,
    pub run_at: i64,
    pub symbol: String,
    pub start_time: i64,
    pub end_time: i64,
    pub total_combinations: usize,
    pub table_count: usize,
    pub total_runs: usize,
    pub elapsed_ms: u64,
    pub cancelled: bool,
    pub saved_full_result: bool,
    pub config: Value,
    pub result: Value,
}

/// Прервать текущую оптимизацию (частичные результаты сохраняются).
#[tauri::command]
pub fn stop_optimizer(state: State<'_, AppBridgeState>) {
    state.request_optimizer_stop();
    tracing::info!("Оптимизатор: запрошена остановка");
}

/// Получить историю оптимизаций из SQLite.
#[tauri::command]
pub async fn list_optimization_history() -> Result<Vec<OptimizationHistoryDto>, String> {
    tokio::task::spawn_blocking(move || {
        let conn = optimizer_history_db::open().map_err(|e| e.to_string())?;
        let records = optimizer_history_db::list(&conn).map_err(|e| e.to_string())?;
        records
            .into_iter()
            .map(|r| {
                let config = serde_json::from_str(&r.config_json).map_err(|e| e.to_string())?;
                let result = serde_json::from_str(&r.result_json).map_err(|e| e.to_string())?;
                Ok(OptimizationHistoryDto {
                    id: r.id,
                    run_at: r.run_at,
                    symbol: r.symbol,
                    start_time: r.start_time,
                    end_time: r.end_time,
                    total_combinations: r.total_combinations,
                    table_count: r.table_count,
                    total_runs: r.total_runs,
                    elapsed_ms: r.elapsed_ms,
                    cancelled: r.cancelled,
                    saved_full_result: r.saved_full_result,
                    config,
                    result,
                })
            })
            .collect::<std::result::Result<Vec<_>, String>>()
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Сохранить запись истории оптимизации в SQLite.
#[tauri::command]
pub async fn save_optimization_history(request: SaveOptimizationHistoryRequest) -> Result<(), String> {
    tokio::task::spawn_blocking(move || {
        let conn = optimizer_history_db::open().map_err(|e| e.to_string())?;
        let input = SaveOptimizerHistoryInput {
            id: request.id,
            run_at: request.run_at,
            symbol: request.symbol,
            start_time: request.start_time,
            end_time: request.end_time,
            total_combinations: request.total_combinations,
            table_count: request.table_count,
            total_runs: request.total_runs,
            elapsed_ms: request.elapsed_ms,
            cancelled: request.cancelled,
            saved_full_result: request.saved_full_result,
            config_json: serde_json::to_string(&request.config).map_err(|e| e.to_string())?,
            result_json: serde_json::to_string(&request.result).map_err(|e| e.to_string())?,
        };
        optimizer_history_db::save(&conn, &input).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Удалить запись истории оптимизации из SQLite.
#[tauri::command]
pub async fn delete_optimization_history(id: String) -> Result<(), String> {
    tokio::task::spawn_blocking(move || {
        let conn = optimizer_history_db::open().map_err(|e| e.to_string())?;
        optimizer_history_db::delete(&conn, &id).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Запустить перебор параметров GridBot и вернуть таблицу результатов.
#[tauri::command]
pub async fn run_optimizer(
    app: tauri::AppHandle,
    config: OptimizerConfig,
    state: State<'_, AppBridgeState>,
) -> Result<OptimizationResultResponse, String> {
    let cancel = state.try_begin_optimizer_run()?;
    let cache = Arc::clone(&state.backtest_cache);
    let leverage = config.leverage;
    let started = Instant::now();
    let response_result = tauri::async_runtime::spawn_blocking(move || {
        opt_pool().install(|| run_optimizer_blocking(app, config, cache, cancel))
    })
    .await
    .map_err(|e| format!("ошибка задачи оптимизатора: {e}"))
    .and_then(|inner| inner);

    state.end_optimizer_run();
    let response = response_result?;
    let elapsed_ms = started.elapsed().as_millis() as u64;
    Ok(table_to_response(response.table, response.attempted, elapsed_ms, response.cancelled, leverage))
}

pub(crate) fn run_optimizer_blocking(
    app: tauri::AppHandle,
    config: OptimizerConfig,
    cache: Arc<crate::optimizer::BacktestCache>,
    cancel: Arc<std::sync::atomic::AtomicBool>,
) -> Result<OptimizerOutput, String> {
    // Одиночный оптимизатор раньше не проверял данные вообще: дыра в истории
    // молча заполнялась плоскими свечами. Закрываем дыры до загрузки.
    if heal_holes(
        config.exchange,
        &config.symbol,
        config.start_time,
        config.end_time,
        Some(Arc::clone(&cancel)),
        |line| {
            tracing::info!("ОПТИМИЗАТОР repair[{}]: {}", config.symbol, line);
        },
    )? {
        // Результаты, посчитанные на старых данных, больше не верны.
        cache.clear();
    }
    let store = load_store_for_run(config.exchange, &config.symbol, config.start_time, config.end_time)?;

        let grid = build_parameter_grid(&config.param_grid);
        let target = parse_optimization_target(&config.target);
        let strategy_type = config.strategy_type;

        let base_config = BacktestConfig {
            exchange: config.exchange,
            symbol: config.symbol.clone(),
            initial_balance: config.initial_balance,
            commission_pct: config.commission_pct,
            leverage: config.leverage.max(1.0),
            start_time: config.start_time,
            end_time: config.end_time,
            strategy: StrategyConfig::GridBot(GridBotConfig {
                direction: GridDirection::Long,
                base_order_pct: 2.0,
                take_profit_pct: 1.0,
                max_so: 10,
                so_step_pct: 1.0,
                so_volume_scale: 1.3,
                so_step_scale: 1.1,
            }),
            strategy_type,
            rsi_filter: if matches!(strategy_type, StrategyType::GridBotWithFilters) {
                config.rsi_filter.clone()
            } else {
                RsiFilterConfig::default()
            },
            sma_filter: if matches!(strategy_type, StrategyType::GridBotWithFilters) {
                config.sma_filter.clone()
            } else {
                SmaFilterConfig::default()
            },
            pump_filter: if matches!(strategy_type, StrategyType::GridBotWithFilters) {
                config.pump_filter.clone()
            } else {
                PumpFilterConfig::default()
            },
            grid_timeframe_ms: None,
        };

        let optimizer = OptimizerRunner::new(std::sync::Arc::new(store), base_config, target);

        let app_handle = app.clone();
        // Раньше emit вызывался на КАЖДОЙ итерации, из каждого потока rayon —
        // при тысячах комбинаций это тысячи кросс-процессных IPC-вызовов в
        // WebView. Tauri::emit имеет внутреннюю синхронизацию очереди
        // сообщений, и когда несколько потоков завершают итерацию почти
        // одновременно (что на 12 потоках происходит постоянно), они все
        // упираются в этот барьер разом — отсюда синхронные "волны" на
        // графике загрузки CPU вместо независимого work-stealing.
        //
        // Батчим: шлём событие не чаще раза в ~150мс И не чаще, чем на
        // каждые 0.5% прогресса (что наступит раньше) — UI не заметит
        // разницы в плавности прогресс-бара, а потоки перестанут
        // синхронизироваться между собой на каждом тике.
        let last_emit = Arc::new(std::sync::Mutex::new(std::time::Instant::now()));
        // emit_step считаем лениво на первом вызове колбэка, т.к. total
        // (число комбинаций в сетке) известно только внутри run_with_config,
        // а не здесь до его вызова.
        let emit_step = Arc::new(std::sync::Mutex::new(0usize));
        let on_progress: ProgressCallback = Box::new(move |completed, total| {
            let is_last = completed >= total;
            let step = {
                let mut s = match emit_step.lock() {
                    Ok(g) => g,
                    Err(_) => return,
                };
                if *s == 0 {
                    *s = (total / 200).max(1);
                }
                *s
            };
            let should_emit_by_count = completed % step == 0;
            let should_emit_by_time = {
                let mut guard = match last_emit.lock() {
                    Ok(g) => g,
                    Err(_) => return,
                };
                if guard.elapsed() >= std::time::Duration::from_millis(150) {
                    *guard = std::time::Instant::now();
                    true
                } else {
                    false
                }
            };

            if is_last || should_emit_by_count || should_emit_by_time {
                let _ = app_handle.emit(
                    "optimizer-progress",
                    OptimizerProgressPayload { completed, total },
                );
            }
        });

        let run_cfg = OptimizerRunConfig {
            max_drawdown_limit: config.max_dd_limit,
            top_k_cache: config.top_k_cache.unwrap_or(DEFAULT_TOP_K_CACHE),
            cancel,
        };

        optimizer
            .run_with_config(
                &grid,
                run_cfg,
                Some(on_progress),
                Some(cache.as_ref()),
            )
            .map_err(|e| e.to_string())
}

pub(crate) fn build_parameter_grid(pg: &OptimizerParamGrid) -> ParameterGrid {
    ParameterGrid {
        take_profit_pct: ParameterRange::linear(
            "take_profit_pct",
            pg.take_profit_pct[0],
            pg.take_profit_pct[1],
            pg.take_profit_pct[2],
        ),
        base_order_pct: ParameterRange::linear(
            "base_order_pct",
            pg.base_order_pct[0],
            pg.base_order_pct[1],
            pg.base_order_pct[2],
        ),
        max_so: ParameterRange::integers(
            "max_so",
            pg.max_so[0] as i64,
            pg.max_so[1] as i64,
            pg.max_so[2] as i64,
        ),
        so_step_pct: ParameterRange::linear(
            "so_step_pct",
            pg.so_step_pct[0],
            pg.so_step_pct[1],
            pg.so_step_pct[2],
        ),
        so_volume_scale: ParameterRange::linear(
            "so_volume_scale",
            pg.so_volume_scale[0],
            pg.so_volume_scale[1],
            pg.so_volume_scale[2],
        ),
        so_step_scale: ParameterRange::linear(
            "so_step_scale",
            pg.so_step_scale[0],
            pg.so_step_scale[1],
            pg.so_step_scale[2],
        ),
    }
}

pub(crate) fn parse_optimization_target(s: &str) -> OptimizationTarget {
    match s {
        "MaxSharpe" => OptimizationTarget::MaxSharpe,
        "MaxReturn" => OptimizationTarget::MaxReturn,
        "MinDrawdown" => OptimizationTarget::MinDrawdown,
        _ => OptimizationTarget::Balanced,
    }
}

pub(crate) fn table_to_response(
    table: OptimizationTable,
    attempted: usize,
    elapsed_ms: u64,
    cancelled: bool,
    leverage: f64,
) -> OptimizationResultResponse {
    let points: Vec<OptimizationPointResponse> = table
        .results
        .iter()
        .enumerate()
        .map(|(rank, r)| {
            let mut metrics = r.metrics.clone();
            sanitize_metrics(&mut metrics);
            OptimizationPointResponse {
                config: {
                    let OptimizedConfig::GridBot(gb) = &r.config;
                    OptimizationPointConfig {
                        take_profit_pct: gb.take_profit_pct,
                        so_step_pct: gb.so_step_pct,
                        so_volume_scale: gb.so_volume_scale,
                        so_step_scale: gb.so_step_scale,
                        max_so: gb.max_so,
                        base_order_pct: gb.base_order_pct,
                        leverage,
                    }
                },
                metrics,
                score: r.score,
                rank: rank + 1,
                quality_score: r.quality_score,
            }
        })
        .collect();

    let best = points
        .first()
        .cloned()
        .unwrap_or_else(|| OptimizationPointResponse {
            config: OptimizationPointConfig {
                take_profit_pct: 1.0,
                so_step_pct: 1.0,
                so_volume_scale: 1.3,
                so_step_scale: 1.1,
                max_so: 10,
                base_order_pct: 2.0,
                leverage: 10.0,
            },
            metrics: BacktestMetrics {
                total_return_pct: 0.0,
                total_realized_pnl: 0.0,
                total_commission: 0.0,
                total_funding: 0.0,
                max_drawdown_pct: 0.0,
                max_dd_duration_ms: 0,
                sharpe_ratio: 0.0,
                sortino_ratio: 0.0,
                total_trades: 0,
                winning_trades: 0,
                losing_trades: 0,
                win_rate_pct: 0.0,
                profit_factor: 0.0,
                avg_win_usdt: 0.0,
                avg_loss_usdt: 0.0,
                avg_trade_duration_min: 0.0,
                max_trade_duration_min: 0.0,
                start_time: 0,
                end_time: 0,
                initial_balance: 0.0,
                final_equity: 0.0,
            },
            score: 0.0,
            rank: 0,
            quality_score: 0.0,
        });

    OptimizationResultResponse {
        total_runs: attempted,
        best: best.clone(),
        points,
        elapsed_ms,
        cancelled,
    }
}

/// Запрос экспорта исполнений в CSV
#[derive(Debug, Deserialize)]
pub struct ExportFillsRequest {
    pub symbol: String,
    pub fills: Vec<Fill>,
}

/// Экспортировать fills в CSV в папку `exports/` корня проекта
#[tauri::command]
pub async fn export_fills_csv(request: ExportFillsRequest) -> Result<String, String> {
    let dir = project_exports_dir()?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;

    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_secs();
    let path = dir.join(format!("{}_{}.csv", request.symbol, ts));

    let mut csv = String::from("index,time_ms,label,side,price,quantity,commission\n");
    for (i, fill) in request.fills.iter().enumerate() {
        let label = fill.label.as_deref().unwrap_or("");
        csv.push_str(&format!(
            "{},{},{},{},{:.8},{:.8},{:.8}\n",
            i + 1,
            fill.filled_at,
            csv_escape(label),
            side_to_str(fill.side),
            fill.fill_price,
            fill.quantity,
            fill.commission,
        ));
    }

    std::fs::write(&path, csv).map_err(|e| e.to_string())?;
    Ok(path.to_string_lossy().into_owned())
}

/// Запрос на экспорт одной точки оптимизации в config_export.yaml
/// (формат, совместимый с LiveBot: strategies[] -> per_symbol[] -> плоские параметры).
#[derive(Debug, Deserialize)]
pub struct ExportLiveConfigRequest {
    pub strategy: String, // "grid"
    pub symbol: String,
    pub leverage: f64,
    pub take_profit_pct: f64,
    pub so_step_pct: f64,
    pub so_volume_scale: f64,
    pub so_step_scale: f64,
    pub max_so: usize,
    pub base_order_pct: f64,
}

#[derive(Debug, Serialize, Deserialize)]
struct LiveSymbolConfig {
    leverage: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    take_profit_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    so_step_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    so_volume_scale: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    so_step_scale: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    max_so: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    base_order_pct: Option<f64>,
}

#[derive(Debug, Serialize, Deserialize)]
struct LiveStrategyBlock {
    strategy: String,
    #[serde(default)]
    per_symbol: std::collections::BTreeMap<String, LiveSymbolConfig>,
}

#[derive(Debug, Serialize, Deserialize, Default)]
struct LiveConfigFile {
    #[serde(default)]
    strategies: Vec<LiveStrategyBlock>,
}

#[tauri::command]
pub async fn export_live_config(req: ExportLiveConfigRequest) -> Result<String, String> {
    use std::collections::BTreeMap;

    let symbol = req.symbol.trim().to_uppercase();
    if symbol.is_empty() {
        return Err("пустой symbol".into());
    }
    let strategy = req.strategy.trim().to_lowercase();
    if strategy != "grid" {
        return Err(format!("неизвестная стратегия: {strategy}"));
    }

    let symbol_cfg = LiveSymbolConfig {
        leverage: req.leverage.max(1.0) as i64,
        take_profit_pct: Some(req.take_profit_pct),
        so_step_pct: Some(req.so_step_pct),
        so_volume_scale: Some(req.so_volume_scale),
        so_step_scale: Some(req.so_step_scale),
        max_so: Some(req.max_so),
        base_order_pct: Some(req.base_order_pct),
    };

    let dir = project_exports_dir()?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join("config_export.yaml");

    let mut file: LiveConfigFile = if path.exists() {
        let content = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
        match serde_yaml::from_str(&content) {
            Ok(f) => f,
            Err(e) => {
                // Парсинг старого файла упал — сохраняем бэкап, чтобы не потерять
                // данные, и начинаем с пустого конфига (новый тикер всё равно
                // добавится/заменится).
                tracing::warn!("config_export.yaml не распознан ({}), делаю бэкап", e);
                let backup = dir.join("config_export.yaml.bak");
                let _ = std::fs::copy(&path, &backup);
                LiveConfigFile::default()
            }
        }
    } else {
        LiveConfigFile::default()
    };

    // Найти блок нужной стратегии. Если их несколько (дубли по стратегии),
    // объединяем их в первый, чтобы не плодить одинаковые блоки.
    if file.strategies.iter().filter(|b| b.strategy == strategy).count() > 1 {
        let mut merged: BTreeMap<String, LiveSymbolConfig> = BTreeMap::new();
        let mut keep_idx: Option<usize> = None;
        for (i, b) in file.strategies.iter_mut().enumerate() {
            if b.strategy == strategy {
                if keep_idx.is_none() {
                    keep_idx = Some(i);
                }
                for (k, v) in std::mem::take(&mut b.per_symbol) {
                    merged.insert(k, v);
                }
            }
        }
        if let Some(idx) = keep_idx {
            file.strategies[idx].per_symbol = merged;
        }
        file.strategies.retain(|b| !(b.strategy == strategy && b.per_symbol.is_empty()));
    }

    let block = if let Some(b) = file
        .strategies
        .iter_mut()
        .find(|b| b.strategy == strategy)
    {
        b
    } else {
        file.strategies.push(LiveStrategyBlock {
            strategy: strategy.clone(),
            per_symbol: BTreeMap::new(),
        });
        file.strategies.last_mut().unwrap()
    };

    // BTreeMap::insert заменяет существующий тикер — повторный экспорт
    // одного и того же символа обновляет его настройки, а не дублирует.
    block.per_symbol.insert(symbol.clone(), symbol_cfg);

    let yaml = serde_yaml::to_string(&file).map_err(|e| e.to_string())?;
    std::fs::write(&path, yaml).map_err(|e| e.to_string())?;

    Ok(format!(
        "{symbol} экспортирован в {path}",
        path = path.to_string_lossy()
    ))
}

fn project_exports_dir() -> Result<PathBuf, String> {
    Ok(crate::paths::exports_dir())
}

fn side_to_str(side: crate::types::Side) -> &'static str {
    match side {
        crate::types::Side::Buy => "Buy",
        crate::types::Side::Sell => "Sell",
    }
}

fn csv_escape(value: &str) -> String {
    if value.contains(',') || value.contains('"') || value.contains('\n') {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value.to_string()
    }
}

/// JSON не поддерживает Infinity/NaN — заменяем на конечные значения для IPC
fn finite_metric(v: f64) -> f64 {
    if v.is_finite() {
        v
    } else if v.is_sign_positive() {
        99.0
    } else {
        0.0
    }
}

fn sanitize_metrics(metrics: &mut BacktestMetrics) {
    metrics.profit_factor = finite_metric(metrics.profit_factor).min(99.0);
    metrics.sharpe_ratio = finite_metric(metrics.sharpe_ratio);
    metrics.sortino_ratio = finite_metric(metrics.sortino_ratio);
    metrics.total_return_pct = finite_metric(metrics.total_return_pct);
    metrics.max_drawdown_pct = finite_metric(metrics.max_drawdown_pct);
    metrics.win_rate_pct = finite_metric(metrics.win_rate_pct);
}

/// Сколько истории до даты старта подгружать для прогонов: индикаторам
/// стратегии (RSI/SMA-фильтры) нужны свечи до начала периода, как в TradingView.
pub(crate) const WARMUP_HISTORY_MS: i64 = 30 * 86_400_000;

/// Свечи для прогона бэктеста/оптимизатора: период плюс история для прогрева.
/// Сделки всё равно идут только внутри периода (DataFeed режет по start_time).
pub(crate) fn load_store_for_run(exchange: Exchange, symbol: &str, from_ts: i64, to_ts: i64) -> Result<ArrowStore, String> {
    load_store(exchange, symbol, from_ts.saturating_sub(WARMUP_HISTORY_MS).max(0), to_ts)
}

/// Строка состояния бэктеста под кнопкой Run (событие `backtest_status`).
fn emit_backtest_status(app: &tauri::AppHandle, text: &str) {
    use tauri::Emitter;
    let _ = app.emit("backtest_status", text.to_string());
}

/// Превратить строку вывода download_data.py в состояние для пользователя.
fn download_status_line(label: &mut String, line: &str) -> Option<String> {
    if let Some(msg) = line.strip_prefix("LOG ") {
        *label = msg.to_string();
        return Some(label.clone());
    }
    let pct = line.strip_prefix("PROGRESS ")?.trim().parse::<u32>().ok()?;
    Some(format!("{label} - {pct}%"))
}

/// Закрыть дыры внутри истории символа для прогона окна `[from_ts, to_ts]`
/// (вместе с прогревом индикаторов). Если дыры есть — докачивает их с биржи
/// командой `repair`; дыры, которых нет у самой биржи, повторно не качаются.
///
/// Возвращает `true`, если проверка нашла дыры и докачка была запущена
/// (вызывающий должен сбросить кэши свечей и результатов).
pub(crate) fn heal_holes<F>(
    exchange: Exchange,
    symbol: &str,
    from_ts: i64,
    to_ts: i64,
    cancel: Option<Arc<std::sync::atomic::AtomicBool>>,
    mut on_line: F,
) -> Result<bool, String>
where
    F: FnMut(&str),
{
    let start = from_ts.saturating_sub(WARMUP_HISTORY_MS).max(0);
    let data_dir = exchange.data_dir();
    let holes = crate::api::data_coverage::find_holes(symbol, start, to_ts, &data_dir);
    if holes.is_empty() {
        return Ok(false);
    }
    let missing: i64 = holes.iter().map(|(a, b)| (b - a) / 60_000 - 1).sum();
    tracing::info!(
        "{}: найдено дыр в истории: {} (не хватает {} минутных свечей), докачиваем",
        symbol,
        holes.len(),
        missing
    );
    on_line(&format!(
        "LOG Found {} missing candles ({:.1} days) in {} history - downloading",
        missing,
        missing as f64 / 1440.0,
        symbol
    ));
    run_download_data_sync_cancel(
        exchange,
        symbol,
        "repair",
        Some(&start_date_iso(start)),
        Some(&end_date_iso(to_ts)),
        cancel,
        on_line,
    )
    .map_err(|e| format!("не удалось докачать пропуски свечей для {symbol}: {e}"))?;
    Ok(true)
}

pub(crate) fn load_store(exchange: Exchange, symbol: &str, from_ts: i64, to_ts: i64) -> Result<ArrowStore, String> {
    let loader = ParquetLoader::new(exchange.data_dir());
    loader
        .load(symbol, from_ts, to_ts)
        .map_err(|e| e.to_string())
}

/// Загрузить ВЕСЬ доступный диапазон свечей символа (без фильтра по датам).
/// Используется для наполнения `store_cache` — полный стор держим в памяти,
/// чтобы любой диапазон запроса вырезался из него без повторного чтения диска.
#[allow(dead_code)]
fn load_store_full(exchange: Exchange, symbol: &str) -> Result<ArrowStore, String> {
    let loader = ParquetLoader::new(exchange.data_dir());
    loader
        .load(symbol, 0, i64::MAX)
        .map_err(|e| e.to_string())
}

/// Статус одного тикера в data/ рядом с exe
#[derive(Debug, Serialize)]
pub struct TickerStatus {
    pub symbol: String,
    pub first_candle: String,
    pub last_candle: String,
    pub size_mb: f64,
    pub candle_count: u64,
    pub status: String,
}

/// Получить статус каждого тикера
#[tauri::command]
pub async fn get_ticker_statuses(exchange: Option<Exchange>) -> Result<Vec<TickerStatus>, String> {
    tokio::task::spawn_blocking(move || collect_ticker_statuses(exchange.unwrap_or_default()))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn get_symbol_status(symbol: String, exchange: Option<Exchange>) -> Result<Option<TickerStatus>, String> {
    if symbol.is_empty() || !symbol.chars().all(|c| c.is_alphanumeric() || c == '_') {
        return Err("Invalid symbol".into());
    }
    let dir = exchange.unwrap_or_default().data_dir().join(symbol);
    if !dir.is_dir() { return Ok(None); }
    tokio::task::spawn_blocking(move || scan_ticker_dir(&dir))
        .await.map_err(|e| e.to_string())?
}

/// Выполнить операцию с барами одного символа (stdout → событие download_progress).
///
/// command: "update" | "add" | "check"
/// from_date: "YYYY-MM-DD" — стартовая дата для команды "add" (опционально)
#[tauri::command]
pub async fn download_symbol(
    exchange: Option<Exchange>,
    symbol: String,
    command: String,
    from_date: Option<String>,
    to_date: Option<String>,
    window: Window,
    state: State<'_, AppBridgeState>,
) -> Result<(), String> {
    let sym = symbol.trim().to_uppercase();
    if sym.is_empty() {
        return Err("символ не указан".into());
    }
    let cmd = crate::data::downloader::DownloadCommand::parse(&command)?;

    let mut opts = crate::data::downloader::DownloadOptions::new(sym, cmd);
    opts.from_date = from_date.filter(|s| !s.trim().is_empty());
    opts.to_date = to_date.filter(|s| !s.trim().is_empty());
    opts.data_dir = exchange.unwrap_or_default().data_dir();

    let window = window.clone();
    let res = crate::data::downloader::run(opts, move |ev| {
        let _ = window.emit("download_progress", ev.to_line());
    })
    .await;

    // После успешного обновления/добавления/проверки баров на диске
    // сбрасываем кэши свечей в памяти. Иначе бэктест (run_backtest) и
    // график продолжают читать устаревший полный стор из памяти
    // (store_cache) и не видят только что скачанные бары.
    if res.is_ok() {
        state.store_cache.clear();
        state.range_cache.clear();
        state.candle_cache.clear();
        tracing::info!("Кэш свечей сброшен после download_symbol");
    }

    res
}

/// Общий бюджет одновременных запросов свечей к бирже на всё приложение.
/// Проверено на практике: 8 одновременных запросов лимит Bybit не превышают.
pub(crate) const KLINE_REQUEST_BUDGET: usize = 8;

/// Сколько скриптов загрузки работает прямо сейчас (во всех режимах).
static ACTIVE_DOWNLOADS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Отмечает запущенную загрузку; при выходе из области видимости снимает отметку.
struct ActiveDownload;

impl ActiveDownload {
    /// Возвращает отметку и число одновременно работающих загрузок (с этой).
    fn begin() -> (Self, usize) {
        let n = ACTIVE_DOWNLOADS.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
        (ActiveDownload, n)
    }
}

impl Drop for ActiveDownload {
    fn drop(&mut self) {
        ACTIVE_DOWNLOADS.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    }
}

/// Сколько потоков запросов отдать одной загрузке при `active` параллельных:
/// бюджет делится поровну, но не меньше одного потока.
pub(crate) fn threads_for(active: usize) -> usize {
    (KLINE_REQUEST_BUDGET / active.max(1)).max(1)
}

/// Синхронный запуск загрузчика баров с колбэком на каждую строку протокола.
pub(crate) fn run_download_data_sync<F>(
    exchange: Exchange,
    symbol: &str,
    command: &str,
    from_date: Option<&str>,
    to_date: Option<&str>,
    on_line: F,
) -> Result<(), String>
where
    F: FnMut(&str),
{
    run_download_data_sync_cancel(exchange, symbol, command, from_date, to_date, None, on_line)
}

/// То же, но с флагом отмены: кнопка Stop прерывает скачивание между батчами.
pub(crate) fn run_download_data_sync_cancel<F>(
    exchange: Exchange,
    symbol: &str,
    command: &str,
    from_date: Option<&str>,
    to_date: Option<&str>,
    cancel: Option<Arc<std::sync::atomic::AtomicBool>>,
    mut on_line: F,
) -> Result<(), String>
where
    F: FnMut(&str),
{
    let sym = symbol.trim().to_uppercase();
    if sym.is_empty() {
        return Err("символ не указан".into());
    }
    let cmd = crate::data::downloader::DownloadCommand::parse(command)?;

    // Одна монета качается во много потоков, несколько монет — делят бюджет:
    // суммарно ~KLINE_REQUEST_BUDGET одновременных запросов.
    let (_active, active_now) = ActiveDownload::begin();

    let mut opts = crate::data::downloader::DownloadOptions::new(sym, cmd);
    opts.from_date = from_date.map(str::to_string).filter(|s| !s.trim().is_empty());
    opts.to_date = to_date.map(str::to_string).filter(|s| !s.trim().is_empty());
    opts.workers = threads_for(active_now);
    opts.data_dir = exchange.data_dir();
    opts.cancel = cancel;

    // Синхронные вызовы идут из обычных потоков (воркер вселенной, бэктест),
    // поэтому поднимаем собственный current-thread рантайм.
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;

    // Скрипт сообщает «в окне баров быть не может» строкой `SKIP ...` и
    // завершается кодом 0 — это не успех, а причина пропустить тикер.
    let mut skip_reason: Option<String> = None;
    let res = rt.block_on(crate::data::downloader::run(opts, |ev| {
        if let crate::data::downloader::DownloadEvent::Skip(reason) = &ev {
            skip_reason = Some(reason.clone());
        }
        on_line(&ev.to_line());
    }));

    if let Some(reason) = skip_reason {
        return Err(reason);
    }
    res
}

pub(crate) fn end_date_iso(end_ms: i64) -> String {
    DateTime::<Utc>::from_timestamp_millis(end_ms)
        .map(|dt| dt.date_naive().format("%Y-%m-%d").to_string())
        .unwrap_or_else(|| "2100-01-01".to_string())
}

fn start_date_iso(start_ms: i64) -> String {
    DateTime::<Utc>::from_timestamp_millis(start_ms)
        .map(|dt| dt.date_naive().format("%Y-%m-%d").to_string())
        .unwrap_or_else(|| "2024-01-01".to_string())
}

/// Дата листинга тикера из кэша загрузчика (`data/listing_cache.json`), мс.
/// `None` — кэша ещё нет (тогда докачка головы делается один раз пробно).
fn read_listing_ms(symbol: &str, data_dir: &std::path::Path) -> Option<i64> {
    let text = std::fs::read_to_string(data_dir.join("listing_cache.json")).ok()?;
    let json: serde_json::Value = serde_json::from_str(&text).ok()?;
    json.get(symbol)?.as_i64()
}

fn collect_ticker_statuses(exchange: Exchange) -> Result<Vec<TickerStatus>, String> {
    let data_dir = exchange.data_dir();
    if !data_dir.exists() {
        return Ok(Vec::new());
    }

    let mut tickers: Vec<TickerStatus> = Vec::new();
    for entry in std::fs::read_dir(&data_dir).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        if !entry.path().is_dir() {
            continue;
        }
        if let Some(status) = scan_ticker_dir(&entry.path())? {
            tickers.push(status);
        }
    }

    tickers.sort_by(|a, b| a.symbol.cmp(&b.symbol));
    Ok(tickers)
}

fn scan_ticker_dir(dir: &Path) -> Result<Option<TickerStatus>, String> {
    let symbol = dir
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_string();
    if symbol.is_empty() {
        return Ok(None);
    }

    let mut parquet_files: Vec<PathBuf> = std::fs::read_dir(dir)
        .map_err(|e| e.to_string())?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("parquet"))
        .collect();

    if parquet_files.is_empty() {
        return Ok(Some(TickerStatus {
            symbol,
            first_candle: String::new(),
            last_candle: String::new(),
            size_mb: 0.0,
            candle_count: 0,
            status: "missing".into(),
        }));
    }

    parquet_files.sort();
    let mut total_bytes: u64 = 0;
    let mut candle_count: u64 = 0;
    for path in &parquet_files {
        total_bytes += std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
        candle_count += parquet_row_count(path)?;
    }

    let first_ts = read_first_open_time(parquet_files.first().unwrap())?;
    let last_ts  = read_last_open_time(parquet_files.last().unwrap())?;
    let (status, last_candle) = status_from_last_ts(last_ts);
    let first_candle = first_ts.map(ts_ms_to_iso_date).unwrap_or_default();

    Ok(Some(TickerStatus {
        symbol,
        first_candle,
        last_candle,
        size_mb: total_bytes as f64 / 1024.0 / 1024.0,
        candle_count,
        status: status.to_string(),
    }))
}

fn parquet_row_count(path: &Path) -> Result<u64, String> {
    use parquet::file::reader::{FileReader, SerializedFileReader};
    let file = File::open(path).map_err(|e| e.to_string())?;
    let reader = SerializedFileReader::new(file).map_err(|e| e.to_string())?;
    Ok(reader.metadata().file_metadata().num_rows() as u64)
}

/// Читает максимальное значение open_time из метаданных parquet (O(1), без чтения строк).
/// Pyarrow по умолчанию записывает min/max статистику для каждого row group.
fn read_last_open_time(path: &Path) -> Result<Option<i64>, String> {
    use parquet::file::reader::{FileReader, SerializedFileReader};
    use parquet::file::statistics::Statistics;

    let file = File::open(path).map_err(|e| e.to_string())?;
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

/// Читает минимальное значение open_time из метаданных parquet (O(1), без чтения строк).
fn read_first_open_time(path: &Path) -> Result<Option<i64>, String> {
    use parquet::file::reader::{FileReader, SerializedFileReader};
    use parquet::file::statistics::Statistics;

    let file = File::open(path).map_err(|e| e.to_string())?;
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

fn status_from_last_ts(last_ts_ms: Option<i64>) -> (&'static str, String) {
    let Some(ts) = last_ts_ms else {
        return ("missing", String::new());
    };
    let iso = ts_ms_to_iso_date(ts);
    let now = Utc::now().date_naive();
    let candle_date = ts_ms_to_naive_date(ts);
    let diff_days = (now - candle_date).num_days();
    let status = if diff_days > 2 { "stale" } else { "ok" };
    (status, iso)
}

fn ts_ms_to_iso_date(ts_ms: i64) -> String {
    ts_ms_to_naive_date(ts_ms).format("%Y-%m-%d").to_string()
}

fn ts_ms_to_naive_date(ts_ms: i64) -> NaiveDate {
    DateTime::<Utc>::from_timestamp_millis(ts_ms)
        .unwrap_or_else(Utc::now)
        .date_naive()
}

/// Прочитать процент Low-first PricePath из config.json.
#[tauri::command]
pub async fn get_price_path_pct() -> Result<f64, String> {
    Ok(read_price_path_pct_from_config())
}

/// Сохранить процент Low-first PricePath в config.json.
#[tauri::command]
pub async fn save_price_path_pct(pct: f64) -> Result<(), String> {
    tokio::task::spawn_blocking(move || write_price_path_pct(pct))
        .await
        .map_err(|e| e.to_string())?
}

/// Прочитать блеклист тикеров из config.json.
#[tauri::command]
pub async fn get_ticker_blacklist() -> Result<Vec<String>, String> {
    Ok(read_ticker_blacklist_from_config())
}

/// Добавить тикер в блеклист (верхний регистр, без дубликатов).
#[tauri::command]
pub async fn add_ticker_blacklist(symbol: String) -> Result<Vec<String>, String> {
    tokio::task::spawn_blocking(move || add_ticker_to_blacklist(&symbol))
        .await
        .map_err(|e| e.to_string())?
}

/// Удалить тикер из блеклиста.
#[tauri::command]
pub async fn remove_ticker_blacklist(symbol: String) -> Result<Vec<String>, String> {
    tokio::task::spawn_blocking(move || remove_ticker_from_blacklist(&symbol))
        .await
        .map_err(|e| e.to_string())?
}

/// Файл настроек приложения: `data/config.json` рядом с exe.
fn config_json_path() -> PathBuf {
    crate::paths::config_path()
}

/// Прочитать блеклист тикеров (для фильтра вселенной).
pub(crate) fn read_ticker_blacklist_from_config() -> Vec<String> {
    let path = config_json_path();
    if !path.exists() {
        return Vec::new();
    }
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    let json: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
    json.get("ticker_blacklist")
        .and_then(|v| v.as_array())
        .map(|items| {
            items
                .iter()
                .filter_map(|v| v.as_str())
                .map(|s| s.trim().to_uppercase())
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

fn write_ticker_blacklist(symbols: &[String]) -> Result<(), String> {
    let path = config_json_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let mut json: serde_json::Value = if path.exists() {
        let text = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
        serde_json::from_str(&text).unwrap_or_else(|_| serde_json::json!({}))
    } else {
        serde_json::json!({})
    };
    let obj = json.as_object_mut().ok_or_else(|| "invalid config".to_string())?;
    let normalized: Vec<String> = symbols
        .iter()
        .map(|s| s.trim().to_uppercase())
        .filter(|s| !s.is_empty())
        .collect();
    obj.insert(
        "ticker_blacklist".to_string(),
        serde_json::json!(normalized),
    );
    let out = serde_json::to_string_pretty(&json).map_err(|e| e.to_string())?;
    std::fs::write(&path, out).map_err(|e| e.to_string())?;
    Ok(())
}

fn add_ticker_to_blacklist(symbol: &str) -> Result<Vec<String>, String> {
    let sym = symbol.trim().to_uppercase();
    if sym.is_empty() {
        return Err("укажите тикер".into());
    }
    let mut list = read_ticker_blacklist_from_config();
    if !list.iter().any(|s| s == &sym) {
        list.push(sym);
        list.sort();
    }
    write_ticker_blacklist(&list)?;
    Ok(list)
}

fn remove_ticker_from_blacklist(symbol: &str) -> Result<Vec<String>, String> {
    let sym = symbol.trim().to_uppercase();
    let mut list = read_ticker_blacklist_from_config();
    list.retain(|s| s != &sym);
    write_ticker_blacklist(&list)?;
    Ok(list)
}

fn read_price_path_pct_from_config() -> f64 {
    let path = config_json_path();
    if !path.exists() {
        return 85.0;
    }
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    let json: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
    json.get("price_path_bull_low_first_pct")
        .and_then(|v| v.as_f64())
        .filter(|&p| p > 0.0 && p < 100.0)
        .unwrap_or(85.0)
}

fn write_price_path_pct(pct: f64) -> Result<(), String> {
    let path = config_json_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let mut json: serde_json::Value = if path.exists() {
        let text = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
        serde_json::from_str(&text).unwrap_or_else(|_| serde_json::json!({}))
    } else {
        serde_json::json!({})
    };
    let obj = json.as_object_mut().ok_or_else(|| "invalid config".to_string())?;
    obj.insert(
        "price_path_bull_low_first_pct".to_string(),
        serde_json::json!(pct),
    );
    let out = serde_json::to_string_pretty(&json).map_err(|e| e.to_string())?;
    std::fs::write(&path, out).map_err(|e| e.to_string())?;
    Ok(())
}

/// Шаг сжатия equity-кривой для UI (в свечах). 30 => ~12.8k точек на
/// 385k свечей вместо 385k. Сжимаем только визуальную кривую — метрики
/// считаются в Rust на полных данных и не меняются.

/// Уменьшить equity_curve для UI — иначе 200k+ точек тормозят IPC и графики.
/// Цель ~3000 точек: достаточно для плавного графика и быстрой передачи.
const EQUITY_UI_MAX_POINTS: usize = 3_000;

fn prepare_ui_result(mut result: BacktestResult) -> BacktestResult {
    sanitize_metrics(&mut result.metrics);
    // Помесячная доходность считается по ПОЛНОЙ кривой (до сжатия), иначе
    // сжатая кривая теряет границы месяцев и таблица показывает нули/пусто.
    // Если уже заполнено (например, результат взят из кэша), не пересчитываем
    // по уже сжатой кривой.
    if result.monthly_returns.is_empty() {
        result.monthly_returns = crate::portfolio::pnl::compute_monthly_returns(&result.equity_curve);
    }
    if result.equity_curve.len() > EQUITY_UI_MAX_POINTS {
        // step подбираем так, чтобы результат был ≈ EQUITY_UI_MAX_POINTS.
        let step = (result.equity_curve.len() + EQUITY_UI_MAX_POINTS - 1) / EQUITY_UI_MAX_POINTS;
        result.equity_curve = downsample_equity(&result.equity_curve, step);
    }
    tracing::info!(
        "[EQUITY DEBUG] после сжатия: len={} first_ts={:?} last_ts={:?}",
        result.equity_curve.len(),
        result.equity_curve.first().map(|p| p.timestamp),
        result.equity_curve.last().map(|p| p.timestamp),
    );
    result
}

/// Сжать кривую эквити окнами фиксированного размера `step`.
/// Из каждого окна берём точку с МИНИМАЛЬНЫМ equity — это сохраняет просадки
/// (линия проваливается до реального минимума equity в окне, а не прыгает к
/// точке с максимальной просадкой, где equity может быть случайным). Так
/// график показывает настоящие провалы от сделок, оставаясь плавным.
fn downsample_equity(curve: &[EquityPoint], step: usize) -> Vec<EquityPoint> {
    if curve.len() <= step {
        return curve.to_vec();
    }
    let step = step.max(1);
    let mut result: Vec<EquityPoint> = Vec::with_capacity(curve.len() / step + 1);
    let mut i = 0;
    while i < curve.len() {
        let end = (i + step).min(curve.len());
        let bucket = &curve[i..end];
        // Точка с минимальным equity в окне (сохраняет просадки, линия по
        // реальным значениям).
        let worst = bucket
            .iter()
            .min_by(|a, b| {
                a.equity
                    .partial_cmp(&b.equity)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .unwrap_or(&bucket[0]);
        result.push(EquityPoint {
            timestamp: worst.timestamp,
            equity: worst.equity,
            drawdown_pct: worst.drawdown_pct,
            exposure_pct: worst.exposure_pct,
        });
        i = end;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{BacktestMetrics, Side, TradeMarker};

    #[test]
    fn metrics_with_infinity_serializes_to_json() {
        let mut metrics = BacktestMetrics {
            total_return_pct: 5.0,
            total_realized_pnl: 10.0,
            total_commission: 1.0,
            total_funding: 0.0,
            max_drawdown_pct: 2.0,
            max_dd_duration_ms: 0,
            sharpe_ratio: 1.5,
            sortino_ratio: f64::INFINITY,
            total_trades: 3,
            winning_trades: 2,
            losing_trades: 1,
            win_rate_pct: 66.0,
            profit_factor: f64::INFINITY,
            avg_win_usdt: 5.0,
            avg_loss_usdt: 2.0,
            avg_trade_duration_min: 0.0,
            max_trade_duration_min: 0.0,
            start_time: 0,
            end_time: 1,
            initial_balance: 1000.0,
            final_equity: 1050.0,
        };
        sanitize_metrics(&mut metrics);
        serde_json::to_string(&metrics).expect("metrics must serialize to JSON");
    }

    #[test]
    fn backtest_result_serializes_to_json() {
        let mut result = BacktestResult {
            metrics: BacktestMetrics {
                total_return_pct: 1.0,
                total_realized_pnl: 0.0,
                total_commission: 0.1,
                total_funding: 0.0,
                max_drawdown_pct: 0.5,
                max_dd_duration_ms: 0,
                sharpe_ratio: 0.0,
                sortino_ratio: f64::INFINITY,
                total_trades: 1,
                winning_trades: 1,
                losing_trades: 0,
                win_rate_pct: 100.0,
                profit_factor: f64::INFINITY,
                avg_win_usdt: 1.0,
                avg_loss_usdt: 0.0,
                avg_trade_duration_min: 0.0,
                max_trade_duration_min: 0.0,
                start_time: 0,
                end_time: 60_000,
                initial_balance: 1000.0,
                final_equity: 1010.0,
            },
            equity_curve: vec![EquityPoint {
                timestamp: 0,
                equity: 1000.0,
                drawdown_pct: 0.0,
                exposure_pct: 0.0,
            }],
            trade_markers: vec![TradeMarker {
                timestamp: 0,
                price: 100.0,
                side: Side::Buy,
                quantity: 1.0,
                label: Some("BO".into()),
            }],
            fills: vec![],
            aborted_by_drawdown: false,
            liquidated: false,
            debug_data_source: String::new(),
            debug_store_candles: 0,
            debug_range_candles: 0,
            monthly_returns: Vec::new(),
        };
        result = prepare_ui_result(result);
        serde_json::to_string(&result).expect("BacktestResult must serialize to JSON");
    }

    #[test]
    fn downsample_keeps_lowest_equity_in_bucket() {
        // В окне из 5 точек глубокая просадка (equity=500) посередине (i==2),
        // а остальные точки equity=1000. Сжатие должно сохранить минимум equity
        // (реальный провал), а не брать последнюю/первую точку окна.
        let curve: Vec<EquityPoint> = (0..10)
            .map(|i| EquityPoint {
                timestamp: i * 1000,
                equity: if i == 2 { 500.0 } else { 1000.0 },
                drawdown_pct: if i == 2 { 50.0 } else { 5.0 },
                exposure_pct: if i == 2 { 500.0 } else { 100.0 },
            })
            .collect();
        let down = downsample_equity(&curve, 5);
        // step=5 => окна [0..5) и [5..10). В первом окне минимум equity = 500.
        assert_eq!(down.len(), 2);
        assert!((down[0].equity - 500.0).abs() < 1e-10, "минимум equity должен сохраниться");
        assert!((down[0].drawdown_pct - 50.0).abs() < 1e-10);
        assert!((down[1].equity - 1000.0).abs() < 1e-10);
    }

    #[test]
    fn downsample_short_shock_survives() {
        // Шок (equity=200, просадка 80%) ровно на одной свече (i==3) внутри
        // окна — должен уцелеть как минимум equity.
        let curve: Vec<EquityPoint> = (0..30)
            .map(|i| EquityPoint {
                timestamp: i * 1000,
                equity: if i == 3 { 200.0 } else { 1000.0 },
                drawdown_pct: if i == 3 { 80.0 } else { 2.0 },
                exposure_pct: 100.0,
            })
            .collect();
        let down = downsample_equity(&curve, 30);
        assert!(down.iter().any(|p| (p.equity - 200.0).abs() < 1e-10));
        assert!(down.iter().any(|p| (p.drawdown_pct - 80.0).abs() < 1e-10));
    }
}

#[cfg(test)]
mod download_budget_tests {
    use super::*;

    #[test]
    fn budget_is_shared_between_parallel_downloads() {
        assert_eq!(threads_for(1), 8);
        assert_eq!(threads_for(2), 4);
        assert_eq!(threads_for(8), 1);
        assert_eq!(threads_for(20), 1);
        assert_eq!(threads_for(0), 8);
    }
}
