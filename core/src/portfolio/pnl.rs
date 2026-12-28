//! # pnl.rs — расчёт итоговых метрик бэктеста
//!
//! Принимает кривую эквити и список сделок,
//! возвращает BacktestMetrics.
//!
//! ## Метрики MVP
//! Sharpe, Sortino, Max Drawdown, Win Rate, Profit Factor,
//! Avg Win/Loss, Total Return %

use crate::types::{BacktestMetrics, EquityPoint, Fill, MonthlyReturnYear, Side};

/// Рассчитать все метрики по итогам прогона
pub fn calculate_metrics(
    equity_curve: &[EquityPoint],
    fills: &[Fill],
    initial_balance: f64,
    start_time: i64,
    end_time: i64,
    total_funding: f64,
) -> BacktestMetrics {
    let final_equity = equity_curve.last().map(|p| p.equity).unwrap_or(initial_balance);
    let total_return_pct = (final_equity - initial_balance) / initial_balance * 100.0;
    let max_drawdown_pct = equity_curve.iter().map(|p| p.drawdown_pct).fold(0.0_f64, f64::max);
    let max_dd_duration_ms = max_dd_duration_ms(&equity_curve, initial_balance);

    // Разбить сделки на завершённые (пары buy+sell)
    let (wins, losses) = extract_trades(fills);

    let total_trades = wins.len() + losses.len();
    let win_rate_pct = if total_trades > 0 {
        wins.len() as f64 / total_trades as f64 * 100.0
    } else {
        0.0
    };

    let gross_profit: f64 = wins.iter().sum();
    let gross_loss: f64 = losses.iter().map(|x: &f64| x.abs()).sum();

    let profit_factor = if gross_loss > 0.0 {
        gross_profit / gross_loss
    } else if gross_profit > 0.0 {
        f64::INFINITY
    } else {
        0.0
    };

    let avg_win_usdt = if !wins.is_empty() {
        gross_profit / wins.len() as f64
    } else {
        0.0
    };

    let avg_loss_usdt = if !losses.is_empty() {
        gross_loss / losses.len() as f64
    } else {
        0.0
    };

    let total_commission: f64 = fills.iter().map(|f| f.commission).sum();
    let total_realized_pnl: f64 = wins.iter().chain(losses.iter()).sum();

    let (sharpe, sortino) = calculate_ratios(equity_curve);
    let (avg_trade_duration_min, max_trade_duration_min) = trade_duration_stats(fills);

    BacktestMetrics {
        total_return_pct,
        total_realized_pnl,
        total_commission,
        total_funding,
        max_drawdown_pct,
        max_dd_duration_ms,
        sharpe_ratio: sharpe,
        sortino_ratio: sortino,
        total_trades,
        winning_trades: wins.len(),
        losing_trades: losses.len(),
        win_rate_pct,
        profit_factor,
        avg_win_usdt,
        avg_loss_usdt,
        avg_trade_duration_min,
        max_trade_duration_min,
        start_time,
        end_time,
        initial_balance,
        final_equity,
    }
}

/// Максимальная длительность просадки (peak-to-recovery), мс.
///
/// Отсчёт начинается с первого бара, где эквити опустилось ниже
/// предыдущего пика, и заканчивается баром, где эквити вернулось
/// на уровень пика. Просадка, не восстановившаяся к концу прогона,
/// считается до последнего бара (иначе метрика противоречит графику).
/// Нет просадок -> 0.
fn max_dd_duration_ms(curve: &[EquityPoint], initial_balance: f64) -> i64 {
    let mut peak = initial_balance;
    let mut dd_start_ms: i64 = 0;
    let mut max_dur_ms: i64 = 0;
    for p in curve {
        if p.equity >= peak {
            if dd_start_ms != 0 {
                let dur = p.timestamp - dd_start_ms;
                if dur > max_dur_ms {
                    max_dur_ms = dur;
                }
            }
            peak = p.equity;
            dd_start_ms = 0;
        } else if dd_start_ms == 0 {
            dd_start_ms = p.timestamp;
        }
    }
    if dd_start_ms != 0 {
        if let Some(last) = curve.last() {
            max_dur_ms = max_dur_ms.max(last.timestamp - dd_start_ms);
        }
    }
    max_dur_ms
}

/// Рассчитать Sharpe и Sortino из кривой эквити.
/// Период: дневные доходности (агрегируем из поминутной кривой).
fn calculate_ratios(equity_curve: &[EquityPoint]) -> (f64, f64) {
    if equity_curve.len() < 2 {
        return (0.0, 0.0);
    }

    // Дневные доходности (1440 минут в дне)
    let daily_returns: Vec<f64> = equity_curve
        .chunks(1440)
        .filter_map(|chunk| {
            let first = chunk.first()?.equity;
            let last = chunk.last()?.equity;
            if first > 0.0 {
                Some((last - first) / first)
            } else {
                None
            }
        })
        .collect();

    if daily_returns.len() < 2 {
        return (0.0, 0.0);
    }

    let n = daily_returns.len() as f64;
    let mean = daily_returns.iter().sum::<f64>() / n;
    let variance = daily_returns.iter().map(|r| (r - mean).powi(2)).sum::<f64>() / (n - 1.0);
    let std_dev = variance.sqrt();

    // Annualized Sharpe (365 торговых дней для крипто, risk-free = 0)
    let sharpe = if std_dev > 0.0 {
        (mean / std_dev) * (365.0_f64).sqrt()
    } else {
        0.0
    };

    // Sortino: только отрицательная волатильность
    let downside_variance = daily_returns
        .iter()
        .filter(|&&r| r < 0.0)
        .map(|r| r.powi(2))
        .sum::<f64>()
        / n;
    let downside_dev = downside_variance.sqrt();

    let sortino = if downside_dev > 0.0 {
        (mean / downside_dev) * (365.0_f64).sqrt()
    } else if mean > 0.0 {
        f64::INFINITY
    } else {
        0.0
    };

    (sharpe, sortino)
}

/// Sharpe и Sortino по уже агрегированным дневным доходностям.
pub fn ratios_from_daily_returns(daily_returns: &[f64]) -> (f64, f64) {
    if daily_returns.len() < 2 {
        return (0.0, 0.0);
    }

    let n = daily_returns.len() as f64;
    let mean = daily_returns.iter().sum::<f64>() / n;
    let variance = daily_returns.iter().map(|r| (r - mean).powi(2)).sum::<f64>() / (n - 1.0);
    let std_dev = variance.sqrt();

    let sharpe = if std_dev > 0.0 {
        (mean / std_dev) * (365.0_f64).sqrt()
    } else {
        0.0
    };

    let downside_variance = daily_returns
        .iter()
        .filter(|&&r| r < 0.0)
        .map(|r| r.powi(2))
        .sum::<f64>()
        / n;
    let downside_dev = downside_variance.sqrt();

    let sortino = if downside_dev > 0.0 {
        (mean / downside_dev) * (365.0_f64).sqrt()
    } else if mean > 0.0 {
        f64::INFINITY
    } else {
        0.0
    };

    (sharpe, sortino)
}

/// Метрики без полной кривой equity (режим оптимизатора).
pub fn calculate_metrics_light(
    fills: &[Fill],
    initial_balance: f64,
    final_equity: f64,
    max_drawdown_pct: f64,
    max_dd_duration_ms: i64,
    daily_returns: &[f64],
    start_time: i64,
    end_time: i64,
    total_funding: f64,
) -> BacktestMetrics {
    let total_return_pct = (final_equity - initial_balance) / initial_balance * 100.0;
    let (wins, losses) = extract_trades(fills);

    let total_trades = wins.len() + losses.len();
    let win_rate_pct = if total_trades > 0 {
        wins.len() as f64 / total_trades as f64 * 100.0
    } else {
        0.0
    };

    let gross_profit: f64 = wins.iter().sum();
    let gross_loss: f64 = losses.iter().map(|x: &f64| x.abs()).sum();

    let profit_factor = if gross_loss > 0.0 {
        gross_profit / gross_loss
    } else if gross_profit > 0.0 {
        f64::INFINITY
    } else {
        0.0
    };

    let avg_win_usdt = if !wins.is_empty() {
        gross_profit / wins.len() as f64
    } else {
        0.0
    };

    let avg_loss_usdt = if !losses.is_empty() {
        gross_loss / losses.len() as f64
    } else {
        0.0
    };

    let total_commission: f64 = fills.iter().map(|f| f.commission).sum();
    let total_realized_pnl: f64 = wins.iter().chain(losses.iter()).sum();
    let (sharpe, sortino) = ratios_from_daily_returns(daily_returns);
    let (avg_trade_duration_min, max_trade_duration_min) = trade_duration_stats(fills);

    BacktestMetrics {
        total_return_pct,
        total_realized_pnl,
        total_commission,
        total_funding,
        max_drawdown_pct,
        max_dd_duration_ms,
        sharpe_ratio: sharpe,
        sortino_ratio: sortino,
        total_trades,
        winning_trades: wins.len(),
        losing_trades: losses.len(),
        win_rate_pct,
        profit_factor,
        avg_win_usdt,
        avg_loss_usdt,
        avg_trade_duration_min,
        max_trade_duration_min,
        start_time,
        end_time,
        initial_balance,
        final_equity,
    }
}

/// Длительность закрытых циклов GridBot: от BO до TP, в минутах.
fn trade_duration_stats(fills: &[Fill]) -> (f64, f64) {
    let durations = extract_trade_durations(fills);
    if durations.is_empty() {
        return (0.0, 0.0);
    }
    let sum: f64 = durations.iter().sum();
    let avg = sum / durations.len() as f64;
    let max = durations.iter().copied().fold(0.0_f64, f64::max);
    (avg, max)
}

/// Время каждого закрытого цикла (BO → TP) в минутах.
fn extract_trade_durations(fills: &[Fill]) -> Vec<f64> {
    let mut out = Vec::new();
    let mut cycle_open_ms: Option<i64> = None;

    for fill in fills {
        let label = fill.label.as_deref().unwrap_or("");
        if label == "BO" || label == "L0" {
            cycle_open_ms = Some(fill.filled_at);
        } else if label.starts_with("TP") {
            if let Some(start_ms) = cycle_open_ms {
                let delta_ms = fill.filled_at.saturating_sub(start_ms);
                out.push(delta_ms as f64 / 60_000.0);
            }
            cycle_open_ms = None;
        }
    }

    out
}

/// Извлечь реализованные прибыли и убытки из списка сделок.
///
/// Алгоритм FIFO для GridBot:
/// - Входы: Fill с label "BO" или "SO1".."SON" (Side::Buy для Long)
/// - Выходы: Fill с label начинающимся на "TP" (Side::Sell для Long)
/// - Каждый TP-fill закрывает накопленную позицию целиком
/// - PnL цикла = сумма (tp_price - entry_price) * qty по всем лотам FIFO
fn extract_trades(fills: &[Fill]) -> (Vec<f64>, Vec<f64>) {
    let mut wins = Vec::new();
    let mut losses = Vec::new();

    // Очередь открытых лотов: (цена_входа, количество)
    let mut open_lots: std::collections::VecDeque<(f64, f64)> = std::collections::VecDeque::new();

    for fill in fills {
        let label = fill.label.as_deref().unwrap_or("");
        let is_entry = label == "BO"
            || label == "L0"
            || label.starts_with("SO")
            || label.starts_with("LSO");
        let is_exit  = label.starts_with("TP");

        if is_entry {
            // Добавляем лот в очередь
            open_lots.push_back((fill.fill_price, fill.quantity));

        } else if is_exit {
            // Закрываем лоты FIFO, считаем PnL цикла
            let mut remaining_qty = fill.quantity;
            let mut cycle_pnl = 0.0;

            while remaining_qty > 1e-10 {
                let lot = match open_lots.front_mut() {
                    Some(l) => l,
                    None => break,
                };

                let close_qty = remaining_qty.min(lot.1);
                let lot_pnl = match fill.side {
                    Side::Sell => (fill.fill_price - lot.0) * close_qty, // Long закрытие
                    Side::Buy  => (lot.0 - fill.fill_price) * close_qty, // Short закрытие
                };

                cycle_pnl   += lot_pnl;
                lot.1       -= close_qty;
                remaining_qty -= close_qty;

                if lot.1 < 1e-10 {
                    open_lots.pop_front();
                }
            }

            // Вычитаем комиссию выхода из PnL цикла
            let net_pnl = cycle_pnl - fill.commission;

            if net_pnl >= 0.0 {
                wins.push(net_pnl);
            } else {
                losses.push(net_pnl);
            }
        }
    }

    (wins, losses)
}

/// Помесячная доходность (в %) по ПОЛНОЙ кривой эквити.
///
/// Для каждого месяца берём первую и последнюю точку эквити, попавшие в этот
/// месяц: return% = (last - first) / first * 100 (округление до целого).
/// Месяцы без точек — `None`. Итог года считается от первой точки года к
/// последней точке года (совпадает с логикой фронтенда).
///
/// Важно: функция принимает ПОЛНУЮ кривую. Сжатая для UI кривая непригодна —
/// теряет границы месяцев, из-за чего помесячная таблица показывает нули/пусто
/// при наличии сделок в месяце.
pub fn compute_monthly_returns(curve: &[EquityPoint]) -> Vec<MonthlyReturnYear> {
    use chrono::{Datelike, DateTime, Utc};
    use std::collections::BTreeMap;

    if curve.is_empty() {
        return Vec::new();
    }

    // year -> для каждого из 12 месяцев: (первый equity, последний equity)
    let mut map: BTreeMap<i32, [Option<(f64, f64)>; 12]> = BTreeMap::new();

    for pt in curve {
        let dt = match DateTime::<Utc>::from_timestamp_millis(pt.timestamp) {
            Some(d) => d,
            None => continue,
        };
        let year = dt.year();
        let month = dt.month0() as usize; // 0..11
        let entry = map.entry(year).or_insert_with(|| [None; 12]);
        match &mut entry[month] {
            Some((_first, last)) => *last = pt.equity,
            slot @ None => *slot = Some((pt.equity, pt.equity)),
        }
    }

    let mut rows = Vec::new();
    for (year, arr) in map {
        let mut months: Vec<Option<f64>> = Vec::with_capacity(12);
        let mut year_start: Option<f64> = None;
        let mut year_end: Option<f64> = None;
        for cell in arr.iter() {
            match cell {
                Some((first, last)) if *first > 0.0 => {
                    let pct = ((*last - *first) / *first) * 100.0;
                    // 1 знак после запятой: маленькие движения (-0.4%) не теряются
                    // при округлении до целого (иначе «0» выглядит как баг/нет данных).
                    months.push(Some((pct * 10.0).round() / 10.0));
                    if year_start.is_none() {
                        year_start = Some(*first);
                    }
                    year_end = Some(*last);
                }
                _ => months.push(None),
            }
        }
        let year_total = match (year_start, year_end) {
            (Some(s), Some(e)) if s > 0.0 => {
                Some(((e - s) / s * 100.0 * 10.0).round() / 10.0)
            }
            _ => None,
        };
        rows.push(MonthlyReturnYear {
            year,
            months,
            year_total,
        });
    }
    rows
}

#[cfg(test)]
mod extract_tests {
    use super::*;
    use crate::types::{Fill, Side};
    use uuid::Uuid;

    fn make_fill(side: Side, price: f64, qty: f64, label: &str) -> Fill {
        Fill {
            order_id: Uuid::new_v4(),
            symbol: "BTCUSDT".into(),
            side,
            fill_price: price,
            quantity: qty,
            commission: 0.0,
            filled_at: 0,
            label: Some(label.to_string()),
        }
    }

    #[test]
    fn test_single_cycle_win() {
        let fills = vec![
            make_fill(Side::Buy,  50_000.0, 0.1, "BO"),
            make_fill(Side::Sell, 50_500.0, 0.1, "TP +1.0%"),
        ];
        let (wins, losses) = extract_trades(&fills);
        assert_eq!(wins.len(), 1);
        assert!(losses.is_empty());
        // PnL = (50500 - 50000) * 0.1 = 50.0
        assert!((wins[0] - 50.0).abs() < 0.01);
    }

    #[test]
    fn test_cycle_with_so() {
        // BO @ 50000 + SO1 @ 49000, TP @ 50500
        // avg = (50000*0.1 + 49000*0.1) / 0.2 = 49500
        // PnL = (50500-50000)*0.1 + (50500-49000)*0.1 = 50 + 150 = 200
        let fills = vec![
            make_fill(Side::Buy,  50_000.0, 0.1, "BO"),
            make_fill(Side::Buy,  49_000.0, 0.1, "SO1"),
            make_fill(Side::Sell, 50_500.0, 0.2, "TP +1.0%"),
        ];
        let (wins, losses) = extract_trades(&fills);
        assert_eq!(wins.len(), 1);
        assert!((wins[0] - 200.0).abs() < 0.01);
    }

    #[test]
    fn test_trade_durations() {
        let fills = vec![
            make_fill(Side::Buy, 50_000.0, 0.1, "BO"),
            make_fill(Side::Sell, 50_500.0, 0.1, "TP +1.0%"),
            make_fill(Side::Buy, 51_000.0, 0.1, "BO"),
            make_fill(Side::Sell, 51_510.0, 0.1, "TP +1.0%"),
        ];
        let mut fills = fills;
        fills[0].filled_at = 0;
        fills[1].filled_at = 120_000; // 2 min
        fills[2].filled_at = 300_000;
        fills[3].filled_at = 900_000; // 10 min

        let (avg, max) = trade_duration_stats(&fills);
        assert!((avg - 6.0).abs() < 0.01);
        assert!((max - 10.0).abs() < 0.01);
    }

    #[test]
    fn test_two_cycles() {
        let fills = vec![
            make_fill(Side::Buy,  50_000.0, 0.1, "BO"),
            make_fill(Side::Sell, 50_500.0, 0.1, "TP +1.0%"), // цикл 1: +50
            make_fill(Side::Buy,  51_000.0, 0.1, "BO"),
            make_fill(Side::Sell, 51_510.0, 0.1, "TP +1.0%"), // цикл 2: +51
        ];
        let (wins, losses) = extract_trades(&fills);
        assert_eq!(wins.len(), 2);
        assert!(losses.is_empty());
    }

    #[test]
    fn test_compute_monthly_returns_full_curve() {
        use crate::types::EquityPoint;

        // Кривая: 1000 -> 1100 в январе 2024, затем 1100 -> 990 в феврале 2024.
        // Границы месяцев должны браться строго по первой/последней точке месяца.
        let mk = |ms: i64, eq: f64| EquityPoint {
            timestamp: ms,
            equity: eq,
            drawdown_pct: 0.0,
            exposure_pct: 0.0,
        };
        // 2024-01-01 00:00 UTC = 1704067200000
        // 2024-02-01 00:00 UTC = 1706745600000
        let jan1 = 1_704_067_200_000;
        let jan_mid = jan1 + 10 * 86_400_000;
        let jan31 = 1_706_745_600_000 - 1; // последняя мс января
        let feb1 = 1_706_745_600_000;
        let feb_mid = feb1 + 10 * 86_400_000;
        let feb_end = feb1 + 27 * 86_400_000;

        let curve = vec![
            mk(jan1, 1000.0),
            mk(jan_mid, 1200.0), // промежуточный пик (не должен влиять на итог месяца)
            mk(jan31, 1100.0),
            mk(feb1, 1100.0),
            mk(feb_mid, 800.0), // промежуточный провал
            mk(feb_end, 990.0),
        ];

        let rows = compute_monthly_returns(&curve);
        assert_eq!(rows.len(), 1);
        let r = &rows[0];
        assert_eq!(r.year, 2024);
        // Январь: (1100 - 1000)/1000 = +10%
        assert_eq!(r.months[0], Some(10.0));
        // Февраль: (990 - 1100)/1100 = -10%
        assert_eq!(r.months[1], Some(-10.0));
        // Остальные месяцы — None
        assert_eq!(r.months[2], None);
        // Итог года: (990 - 1000)/1000 = -1%
        assert_eq!(r.year_total, Some(-1.0));
    }

    #[test]
    fn test_compute_monthly_returns_missing_month_is_none() {
        use crate::types::EquityPoint;
        let mk = |ms: i64, eq: f64| EquityPoint {
            timestamp: ms,
            equity: eq,
            drawdown_pct: 0.0,
            exposure_pct: 0.0,
        };
        // Только март 2024 — остальные месяцы пусты, но не должны ломать расчёт.
        // 2024-03-01 00:00 UTC (янв 31 + фев 29 = 60 дней после 2024-01-01).
        let mar1 = 1_709_251_200_000;
        let mar_end = mar1 + 27 * 86_400_000;
        let curve = vec![mk(mar1, 1000.0), mk(mar_end, 1050.0)];
        let rows = compute_monthly_returns(&curve);
        assert_eq!(rows.len(), 1);
        let r = &rows[0];
        assert_eq!(r.months[0], None);
        assert_eq!(r.months[1], None);
        assert_eq!(r.months[2], Some(5.0));
        assert_eq!(r.year_total, Some(5.0));
    }

    #[test]
    fn test_compute_monthly_returns_long_curve_all_active_months_nonzero() {
        use crate::types::EquityPoint;
        // Эмуляция длинного бэктеста (окт 2025 → авг 2026, 15m) с ежедневными
        // сделками: эквити растёт/падает каждый день. Ни один месяц с точками
        // не должен давать 0 (воспроизводит баг «нули в активных месяцах» при
        // расчёте по сжатой кривой).
        let mk = |ms: i64, eq: f64| EquityPoint {
            timestamp: ms,
            equity: eq,
            drawdown_pct: 0.0,
            exposure_pct: 0.0,
        };
        // 2025-10-01 00:00 UTC
        let mut t = 1_756_729_600_000;
        let day_ms = 86_400_000;
        let mut eq = 1000.0_f64;
        let mut curve = Vec::new();
        // 11 месяцев по ~30 дней, 1 точка в день (слегка меняем эквити)
        for _month in 0..11 {
            for _day in 0..30 {
                eq += if (eq as i64) % 2 == 0 { 5.0 } else { -3.0 };
                curve.push(mk(t, eq));
                t += day_ms;
            }
        }
        let rows = compute_monthly_returns(&curve);
        assert_eq!(rows.len(), 2); // 2025 (окт-дек) + 2026 (янв-авг)
        // Все месяцы, где есть точки, должны иметь ненулевую доходность.
        for r in &rows {
            for (i, m) in r.months.iter().enumerate() {
                if let Some(v) = m {
                    assert_ne!(*v, 0.0, "месяц {}-{} не должен быть 0 при ежедневных сделках", r.year, i + 1);
                }
            }
        }
    }
}
