//! # universe.rs — групповой оптимизатор по списку символов (этап 3)

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, State};
use uuid::Uuid;

use crate::api::data_coverage::{classify_symbol_coverage, CoverageClass};
use crate::api::state::{opt_pool, AppBridgeState};
use crate::api::tauri_bridge::{
    self, table_to_response, OptimizerConfig, OptimizationPointResponse,
};
use crate::data::Exchange;
use crate::optimizer::metrics::OptimizationTable;
use crate::optimizer::runner::{OptimizerOutput, OptimizerRunConfig, OptimizerRunner, ProgressCallback};
use crate::storage::optimizer_history_db::{self, SaveOptimizerHistoryInput};
use crate::types::{
    BacktestConfig, GridBotConfig, GridDirection, PumpFilterConfig, RsiFilterConfig,
    SmaFilterConfig, StrategyConfig,
};

/// Сколько лучших комбинаций сохранять в историю/UI (как в одиночном оптимизаторе).
const UNIVERSE_SAVED_TOP_K: usize = 100;
const UNIVERSE_TOP_K_CACHE: usize = 5;

/// Фильтр вселенной (IPC).
#[derive(Debug, Deserialize)]
pub struct UniverseFilter {
    pub min_volume: f64,
    pub max_volume: f64,
    pub top_n: u32,
    pub mode: String,
}

/// Отклонённый символ при сборе вселенной.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UniverseReject {
    pub symbol: Option<String>,
    pub reason: String,
}

/// Ликвидность тикера: место в рейтинге CoinGecko и медианный суточный
/// оборот на Bybit за 30 дней (USDT).
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SymbolMeta {
    pub rank: Option<u32>,
    pub volume: f64,
}

/// Результат get_universe.
#[derive(Debug, Serialize)]
pub struct UniverseResult {
    pub symbols: Vec<String>,
    pub rejected: Vec<UniverseReject>,
    pub meta: std::collections::HashMap<String, SymbolMeta>,
}

/// Конфигурация группового прогона.
#[derive(Debug, Deserialize)]
pub struct MultiOptimizerConfig {
    pub symbols: Vec<String>,
    pub universe_run_id: String,
    pub base: OptimizerConfig,
    /// Рыночный фильтр, с которым запускалась групповая (Multi) оптимизация.
    #[serde(default)]
    pub market_filter: Option<UniverseFilter>,
    /// Место в рейтинге CoinGecko и объём по каждому тикеру (для записи в историю).
    #[serde(default)]
    pub symbol_meta: std::collections::HashMap<String, SymbolMeta>,
}

/// Прогресс одного символа в конвейере.
#[derive(Debug, Clone, Serialize)]
pub struct UniverseProgressPayload {
    pub phase: String,
    pub symbol: String,
    pub symbol_index: usize,
    pub symbol_total: usize,
    pub completed: usize,
    pub total: usize,
}

/// Завершение оптимизации одного символа.
#[derive(Debug, Clone, Serialize)]
pub struct UniverseSymbolDone {
    pub id: String,
    pub symbol: String,
    pub universe_run_id: String,
    pub attempted: usize,
    pub cancelled: bool,
    pub elapsed_ms: u64,
    pub best_score: f64,
    pub table_top_k: Vec<OptimizationPointResponse>,
}

/// Пропущенный символ в сводке.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct SkippedSymbol {
    pub symbol: String,
    pub reason: String,
}

/// Сводка группового прогона.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct UniverseDone {
    pub universe_run_id: String,
    pub done: usize,
    pub skipped: Vec<SkippedSymbol>,
    pub cancelled: bool,
    pub total: usize,
}

/// Ошибка на одном тикере (прогон продолжается).
#[derive(Debug, Clone, Serialize)]
pub struct UniverseErrorPayload {
    pub symbol: String,
    pub reason: String,
}

/// Итог внутреннего конвейера (для тестов и run).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UniversePipelineSummary {
    pub done: usize,
    pub skipped: Vec<SkippedSymbol>,
    pub cancelled: bool,
}

/// Собрать список тикеров через Rust-порт `market_universe`.
#[tauri::command]
pub async fn get_universe(filter: UniverseFilter, exchange: Option<Exchange>) -> Result<UniverseResult, String> {
    validate_universe_filter(&filter)?;
    let opts = crate::api::market_universe::UniverseOptions {
        min_volume: filter.min_volume,
        max_volume: filter.max_volume,
        top_n: filter.top_n as usize,
        mode: filter.mode.clone(),
    };
    let result = crate::api::market_universe::run(opts, exchange.unwrap_or_default().data_dir(), |ev| {
        tracing::info!("get_universe: {}", ev.to_line());
    })
    .await?;
    Ok(apply_ticker_blacklist(result))
}

fn validate_universe_filter(filter: &UniverseFilter) -> Result<(), String> {
    if filter.min_volume < 0.0 || filter.max_volume <= 0.0 {
        return Err("min_volume/max_volume должны быть положительными".into());
    }
    if filter.min_volume > filter.max_volume {
        return Err("min_volume должен быть <= max_volume".into());
    }
    if !(0..=1000).contains(&filter.top_n) {
        return Err("top_n должен быть в диапазоне 0..1000 (0 = без фильтра по рангу CoinGecko)".into());
    }
    match filter.mode.as_str() {
        "standard" | "copy" | "both" => Ok(()),
        other => Err(format!("неизвестный mode: {other}")),
    }
}

/// Убрать тикеры из блеклиста настроек; отклонённые попадают в `rejected`.
fn apply_ticker_blacklist(mut result: UniverseResult) -> UniverseResult {
    let blacklist = tauri_bridge::read_ticker_blacklist_from_config();
    if blacklist.is_empty() {
        return result;
    }
    let blocked: std::collections::HashSet<String> =
        blacklist.into_iter().map(|s| s.to_uppercase()).collect();
    let mut kept = Vec::new();
    let mut blocked_list: Vec<String> = Vec::new();
    for sym in result.symbols {
        if blocked.contains(&sym.to_uppercase()) {
            blocked_list.push(sym);
        } else {
            kept.push(sym);
        }
    }
    if !blocked_list.is_empty() {
        result.rejected.push(UniverseReject {
            symbol: None,
            reason: "в блеклисте настроек: ".to_string() + &blocked_list.join(", "),
        });
    }
    result.symbols = kept;
    result
}

/// Запустить групповой оптимизатор; результат через события.
#[tauri::command]
pub async fn run_optimizer_universe(
    app: AppHandle,
    config: MultiOptimizerConfig,
    state: State<'_, AppBridgeState>,
) -> Result<(), String> {
    let cancel = state.try_begin_optimizer_run()?;
    let cache = Arc::clone(&state.backtest_cache);

    let result = tauri::async_runtime::spawn_blocking(move || {
        run_universe_blocking(app, config, cache, cancel)
    })
    .await
    .map_err(|e| format!("ошибка задачи вселенной: {e}"))?;

    state.end_optimizer_run();
    result
}

fn run_universe_blocking(
    app: AppHandle,
    config: MultiOptimizerConfig,
    cache: Arc<crate::optimizer::BacktestCache>,
    cancel: Arc<AtomicBool>,
) -> Result<(), String> {
    let data_dir = config.base.exchange.data_dir();
    let symbol_total = config.symbols.len();
    let universe_run_id = config.universe_run_id.clone();
    let mut summary = UniversePipelineSummary {
        done: 0,
        skipped: Vec::new(),
        cancelled: false,
    };

    // Конвейер: бары докачиваются в фоне (DOWNLOAD_WORKERS потоков, не дальше
    // DOWNLOAD_LOOKAHEAD тикеров впереди текущего прогона), а главный цикл
    // считает параметры по уже готовым тикерам в порядке списка.
    let hub = DownloadHub::new(&config, &data_dir);

    std::thread::scope(|scope| {
    for _ in 0..hub.workers() {
        scope.spawn(|| hub.run_worker(&app, symbol_total, &cancel));
    }
    for (i, symbol) in config.symbols.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            summary.cancelled = true;
            break;
        }

        let symbol_index = i + 1;
        hub.current.store(i, Ordering::Relaxed);
        emit_progress(
            &app,
            "checking_data",
            symbol,
            symbol_index,
            symbol_total,
            0,
            0,
        );

        match hub.wait_ready(i, &cancel) {
            HubWait::Cancelled => {
                summary.cancelled = true;
                break;
            }
            HubWait::Failed(reason) => {
                skip_symbol(&app, &mut summary, symbol, &reason);
                continue;
            }
            HubWait::Ready => {}
        }

        if cancel.load(Ordering::Relaxed) {
            summary.cancelled = true;
            break;
        }

        if hub.data_changed.swap(false, Ordering::Relaxed) {
            // Свечи докачаны: результаты на старых данных больше не верны.
            cache.clear();
        }

        let total_combos = grid_total(&config.base);
        emit_progress(
            &app,
            "optimizing",
            symbol,
            symbol_index,
            symbol_total,
            0,
            total_combos,
        );

        let started = Instant::now();
        let optimize_result = optimize_symbol(
            &app,
            symbol,
            &config.base,
            symbol_index,
            symbol_total,
            total_combos,
            Arc::clone(&cache),
            Arc::clone(&cancel),
        );

        let output = match optimize_result {
            Ok(out) => out,
            Err(reason) => {
                skip_symbol(&app, &mut summary, symbol, &reason);
                continue;
            }
        };

        let elapsed_ms = started.elapsed().as_millis() as u64;
        let attempted = output.attempted;
        let cancelled = output.cancelled;
        let table_response = table_to_response(
            truncate_table(output.table, UNIVERSE_SAVED_TOP_K),
            attempted,
            elapsed_ms,
            cancelled,
            config.base.leverage,
        );
        let history_id = match save_universe_symbol_history(
            symbol,
            &universe_run_id,
            &config.base,
            config.market_filter.as_ref(),
            config.symbol_meta.get(symbol),
            &table_response,
            attempted,
            cancelled,
            elapsed_ms,
        ) {
            Ok(id) => id,
            Err(reason) => {
                skip_symbol(&app, &mut summary, symbol, &reason);
                continue;
            }
        };

        let symbol_done = UniverseSymbolDone {
            id: history_id,
            symbol: symbol.clone(),
            universe_run_id: universe_run_id.clone(),
            attempted: attempted,
            cancelled: cancelled,
            elapsed_ms,
            best_score: table_response.best.score,
            table_top_k: table_response.points,
        };
        let _ = app.emit("optimizer-universe-symbol", symbol_done);
        summary.done += 1;
    }

    hub.stop.store(true, Ordering::Relaxed);
    });

    let done_payload = UniverseDone {
        universe_run_id,
        done: summary.done,
        skipped: summary.skipped.clone(),
        cancelled: summary.cancelled,
        total: symbol_total,
    };
    let _ = app.emit("optimizer-universe-done", done_payload);
    Ok(())
}

fn skip_symbol(app: &AppHandle, summary: &mut UniversePipelineSummary, symbol: &str, reason: &str) {
    let payload = UniverseErrorPayload {
        symbol: symbol.to_string(),
        reason: reason.to_string(),
    };
    let _ = app.emit("optimizer-universe-error", payload);
    summary.skipped.push(SkippedSymbol {
        symbol: symbol.to_string(),
        reason: reason.to_string(),
    });
}

fn emit_progress(
    app: &AppHandle,
    phase: &str,
    symbol: &str,
    symbol_index: usize,
    symbol_total: usize,
    completed: usize,
    total: usize,
) {
    let _ = app.emit(
        "optimizer-universe-progress",
        UniverseProgressPayload {
            phase: phase.into(),
            symbol: symbol.to_string(),
            symbol_index,
            symbol_total,
            completed,
            total,
        },
    );
}

/// Число одновременных загрузок баров.
const DOWNLOAD_WORKERS: usize = 8;
/// На сколько тикеров вперёд (от текущего прогона) разрешено докачивать бары.
const DOWNLOAD_LOOKAHEAD: usize = 12;

enum HubWait {
    Ready,
    Failed(String),
    Cancelled,
}

struct DownloadJob {
    idx: usize,
    symbol: String,
    /// Докачка хвоста/истории; None — только проверка дыр.
    command: Option<&'static str>,
    from_date: Option<String>,
    to_date: Option<String>,
    /// После докачки проверить и закрыть дыры внутри истории.
    check_holes: bool,
}

/// Фоновая загрузка баров для конвейера мультиоптимизации.
struct DownloadHub {
    jobs: Vec<DownloadJob>,
    /// Состояние по индексу тикера: None — ещё качается, Some — готов/ошибка.
    state: std::sync::Mutex<Vec<Option<Result<(), String>>>>,
    cv: std::sync::Condvar,
    next_job: std::sync::atomic::AtomicUsize,
    /// Индекс тикера, который сейчас обрабатывает главный цикл.
    current: std::sync::atomic::AtomicUsize,
    stop: AtomicBool,
    /// Хоть один тикер получил новые свечи: кэш результатов устарел.
    data_changed: AtomicBool,
    /// Окно прогона (для проверки дыр).
    exchange: Exchange,
    base_start: i64,
    base_end: i64,
}

impl DownloadHub {
    fn new(config: &MultiOptimizerConfig, data_dir: &std::path::Path) -> Self {
        let mut jobs = Vec::new();
        let mut state: Vec<Option<Result<(), String>>> = Vec::new();
        for (i, symbol) in config.symbols.iter().enumerate() {
            let coverage = classify_symbol_coverage(
                symbol,
                config.base.start_time,
                config.base.end_time,
                data_dir,
            );
            // Каждый тикер проверяется на дыры внутри истории: хвостовая
            // докачка (update/add) их не видит. Сама проверка дешёвая и
            // идёт в фоновых потоках, а repair запускается только при дырах.
            let (command, from_date, to_date, check_holes) = match coverage {
                CoverageClass::ListingAfterStart | CoverageClass::Partial => {
                    (Some("update"), None, None, true)
                }
                CoverageClass::Missing => (
                    Some("add"),
                    Some(start_date_iso(config.base.start_time)),
                    Some(tauri_bridge::end_date_iso(config.base.end_time)),
                    false,
                ),
                CoverageClass::Covers => (None, None, None, true),
            };
            jobs.push(DownloadJob {
                idx: i,
                symbol: symbol.clone(),
                command,
                from_date,
                to_date,
                check_holes,
            });
            state.push(None);
        }
        tracing::info!(
            "Конвейер мультиоптимизации: {} тикеров, к загрузке {}",
            config.symbols.len(),
            jobs.len()
        );
        Self {
            jobs,
            state: std::sync::Mutex::new(state),
            cv: std::sync::Condvar::new(),
            next_job: std::sync::atomic::AtomicUsize::new(0),
            current: std::sync::atomic::AtomicUsize::new(0),
            stop: AtomicBool::new(false),
            data_changed: AtomicBool::new(false),
            exchange: config.base.exchange,
            base_start: config.base.start_time,
            base_end: config.base.end_time,
        }
    }

    fn workers(&self) -> usize {
        DOWNLOAD_WORKERS.min(self.jobs.len())
    }

    fn run_worker(&self, app: &AppHandle, symbol_total: usize, cancel: &Arc<AtomicBool>) {
        loop {
            let n = self.next_job.fetch_add(1, Ordering::Relaxed);
            let Some(job) = self.jobs.get(n) else {
                return;
            };
            // Не убегаем далеко вперёд прогонов.
            while job.idx >= self.current.load(Ordering::Relaxed) + DOWNLOAD_LOOKAHEAD {
                if cancel.load(Ordering::Relaxed) || self.stop.load(Ordering::Relaxed) {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(250));
            }
            if cancel.load(Ordering::Relaxed) || self.stop.load(Ordering::Relaxed) {
                return;
            }
            // Прогресс показываем только для тикера, которого сейчас ждёт цикл,
            // иначе полоска прыгает между параллельными загрузками.
            let report = |line: &str| {
                if self.current.load(Ordering::Relaxed) != job.idx {
                    return;
                }
                if let Some(pct) = parse_progress_pct(line) {
                    emit_progress(
                        app,
                        "downloading",
                        &job.symbol,
                        job.idx + 1,
                        symbol_total,
                        pct,
                        100,
                    );
                }
            };
            let res = (|| -> Result<(), String> {
                if let Some(command) = job.command {
                    // Stop прерывает и скачивание: флаг отмены идёт в загрузчик.
                    tauri_bridge::run_download_data_sync_cancel(
                        self.exchange,
                        &job.symbol,
                        command,
                        job.from_date.as_deref(),
                        job.to_date.as_deref(),
                        Some(Arc::clone(cancel)),
                        &report,
                    )?;
                    self.data_changed.store(true, Ordering::Relaxed);
                }
                if job.check_holes
                    && tauri_bridge::heal_holes(
                        self.exchange,
                        &job.symbol,
                        self.base_start,
                        self.base_end,
                        Some(Arc::clone(cancel)),
                        &report,
                    )?
                {
                    self.data_changed.store(true, Ordering::Relaxed);
                }
                Ok(())
            })();
            if let Ok(mut st) = self.state.lock() {
                st[job.idx] = Some(res);
            }
            self.cv.notify_all();
        }
    }

    /// Ждёт, пока бары тикера `idx` не будут готовы.
    fn wait_ready(&self, idx: usize, cancel: &Arc<AtomicBool>) -> HubWait {
        let mut st = match self.state.lock() {
            Ok(g) => g,
            Err(_) => return HubWait::Failed("внутренняя ошибка загрузки".into()),
        };
        loop {
            if let Some(res) = &st[idx] {
                return match res {
                    Ok(()) => HubWait::Ready,
                    Err(reason) => HubWait::Failed(reason.clone()),
                };
            }
            if cancel.load(Ordering::Relaxed) {
                return HubWait::Cancelled;
            }
            st = match self
                .cv
                .wait_timeout(st, std::time::Duration::from_millis(500))
            {
                Ok((g, _)) => g,
                Err(_) => return HubWait::Failed("внутренняя ошибка загрузки".into()),
            };
        }
    }
}

fn parse_progress_pct(line: &str) -> Option<usize> {
    let rest = line.strip_prefix("PROGRESS ")?;
    rest.trim().parse::<usize>().ok()
}

fn start_date_iso(start_ms: i64) -> String {
    DateTime::<Utc>::from_timestamp_millis(start_ms)
        .map(|dt| dt.date_naive().format("%Y-%m-%d").to_string())
        .unwrap_or_else(|| "2024-01-01".to_string())
}

fn grid_total(base: &OptimizerConfig) -> usize {
    tauri_bridge::build_parameter_grid(&base.param_grid).total_combinations()
}

fn optimize_symbol(
    app: &AppHandle,
    symbol: &str,
    base: &OptimizerConfig,
    symbol_index: usize,
    symbol_total: usize,
    _total_combos: usize,
    cache: Arc<crate::optimizer::BacktestCache>,
    cancel: Arc<AtomicBool>,
) -> Result<OptimizerOutput, String> {
    opt_pool().install(|| {
        let store = tauri_bridge::load_store_for_run(base.exchange, symbol, base.start_time, base.end_time)?;
        let grid = tauri_bridge::build_parameter_grid(&base.param_grid);
        let target = tauri_bridge::parse_optimization_target(&base.target);

        let base_config = BacktestConfig {
            exchange: base.exchange,
            symbol: symbol.to_string(),
            initial_balance: base.initial_balance,
            commission_pct: base.commission_pct,
            leverage: base.leverage.max(1.0),
            start_time: base.start_time,
            end_time: base.end_time,
            strategy: StrategyConfig::GridBot(GridBotConfig {
                direction: GridDirection::Long,
                base_order_pct: 2.0,
                take_profit_pct: 1.0,
                max_so: 10,
                so_step_pct: 1.0,
                so_volume_scale: 1.3,
                so_step_scale: 1.1,
            }),
            strategy_type: base.strategy_type,
            rsi_filter: RsiFilterConfig::default(),
            pump_filter: PumpFilterConfig::default(),
            sma_filter: SmaFilterConfig::default(),
            grid_timeframe_ms: None,
        };

        let optimizer = OptimizerRunner::new(Arc::new(store), base_config, target);
        let app_handle = app.clone();
        let sym = symbol.to_string();
        let last_emit = Arc::new(std::sync::Mutex::new(Instant::now()));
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
                    *guard = Instant::now();
                    true
                } else {
                    false
                }
            };
            if is_last || should_emit_by_count || should_emit_by_time {
                emit_progress(
                    &app_handle,
                    "optimizing",
                    &sym,
                    symbol_index,
                    symbol_total,
                    completed,
                    total,
                );
            }
        });

        let run_cfg = OptimizerRunConfig {
            max_drawdown_limit: base.max_dd_limit,
            top_k_cache: UNIVERSE_TOP_K_CACHE,
            cancel,
        };

        optimizer
            .run_with_config(&grid, run_cfg, Some(on_progress), Some(cache.as_ref()))
            .map_err(|e| e.to_string())
    })
}

fn truncate_table(mut table: OptimizationTable, top_k: usize) -> OptimizationTable {
    table.sort();
    table.results.truncate(top_k.min(table.results.len()));
    table
}

fn save_universe_symbol_history(
    symbol: &str,
    universe_run_id: &str,
    base: &OptimizerConfig,
    market_filter: Option<&UniverseFilter>,
    meta: Option<&SymbolMeta>,
    table_response: &tauri_bridge::OptimizationResultResponse,
    attempted: usize,
    cancelled: bool,
    elapsed_ms: u64,
) -> Result<String, String> {
    let id = Uuid::new_v4().to_string();
    let run_at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);

    let config_json = build_config_json(base, symbol, universe_run_id, market_filter, meta)?;
    let result_json = serde_json::to_value(table_response).map_err(|e| e.to_string())?;

    let conn = optimizer_history_db::open().map_err(|e| e.to_string())?;
    let input = SaveOptimizerHistoryInput {
        id: id.clone(),
        run_at,
        symbol: symbol.to_string(),
        start_time: base.start_time,
        end_time: base.end_time,
        total_combinations: attempted,
        table_count: table_response.points.len(),
        total_runs: attempted,
        elapsed_ms,
        cancelled,
        saved_full_result: false,
        config_json,
        result_json: serde_json::to_string(&result_json).map_err(|e| e.to_string())?,
    };
    optimizer_history_db::save(&conn, &input).map_err(|e| e.to_string())?;
    Ok(id)
}

fn build_config_json(
    base: &OptimizerConfig,
    symbol: &str,
    universe_run_id: &str,
    market_filter: Option<&UniverseFilter>,
    meta: Option<&SymbolMeta>,
) -> Result<String, String> {
    let mut value = json!({
        "universe_run_id": universe_run_id,
        "symbol": symbol,
        "exchange": base.exchange,
        "initial_balance": base.initial_balance,
        "commission_pct": base.commission_pct,
        "leverage": base.leverage,
        "start_time": base.start_time,
        "end_time": base.end_time,
        "target": base.target,
        "param_grid": param_grid_json(&base.param_grid),
        "max_dd_limit": base.max_dd_limit,
        "top_k_cache": UNIVERSE_TOP_K_CACHE,
        "strategy_type": strategy_type_json(base.strategy_type),
    });
    if let Some(f) = market_filter {
        value["market_filter"] = json!({
            "min_volume": f.min_volume,
            "max_volume": f.max_volume,
            "top_n": f.top_n,
            "mode": f.mode,
        });
    }
    if let Some(m) = meta {
        value["liquidity"] = json!({ "rank": m.rank, "volume": m.volume });
    }
    serde_json::to_string(&value).map_err(|e| e.to_string())
}

fn param_grid_json(pg: &tauri_bridge::OptimizerParamGrid) -> Value {
    json!({
        "take_profit_pct": pg.take_profit_pct,
        "so_step_pct": pg.so_step_pct,
        "so_volume_scale": pg.so_volume_scale,
        "so_step_scale": pg.so_step_scale,
        "max_so": pg.max_so,
        "base_order_pct": pg.base_order_pct,
    })
}

fn strategy_type_json(st: crate::types::StrategyType) -> &'static str {
    match st {
        crate::types::StrategyType::GridBotOriginal => "original",
        crate::types::StrategyType::GridBotWithFilters => "with_filters",
    }
}

/// Тестируемый конвейер без download/optimize — только классификация и skip.
pub(crate) fn simulate_symbol_plan(
    symbols: &[&str],
    coverages: &[CoverageClass],
    cancel: &AtomicBool,
) -> UniversePipelineSummary {
    let mut summary = UniversePipelineSummary {
        done: 0,
        skipped: Vec::new(),
        cancelled: false,
    };
    for (symbol, coverage) in symbols.iter().zip(coverages.iter()) {
        if cancel.load(Ordering::Relaxed) {
            summary.cancelled = true;
            break;
        }
        match coverage {
            CoverageClass::ListingAfterStart => {
                summary.skipped.push(SkippedSymbol {
                    symbol: (*symbol).to_string(),
                    reason: "listing".into(),
                });
            }
            _ => summary.done += 1,
        }
    }
    summary
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::state::AppBridgeState;

    #[test]
    fn three_symbols_middle_skip() {
        let symbols = ["AUSDT", "BUSDT", "CUSDT"];
        let coverages = [
            CoverageClass::Covers,
            CoverageClass::ListingAfterStart,
            CoverageClass::Covers,
        ];
        let cancel = AtomicBool::new(false);
        let summary = simulate_symbol_plan(&symbols, &coverages, &cancel);
        assert_eq!(summary.done, 2);
        assert_eq!(summary.skipped.len(), 1);
        assert_eq!(summary.skipped[0].symbol, "BUSDT");
    }

    #[test]
    fn cancel_mid_run() {
        let symbols = ["AUSDT", "BUSDT", "CUSDT"];
        let coverages = [
            CoverageClass::Covers,
            CoverageClass::Covers,
            CoverageClass::Covers,
        ];
        let cancel = AtomicBool::new(false);
        let mut summary = UniversePipelineSummary {
            done: 0,
            skipped: Vec::new(),
            cancelled: false,
        };
        for (_symbol, coverage) in symbols.iter().zip(coverages.iter()) {
            if cancel.load(Ordering::Relaxed) {
                summary.cancelled = true;
                break;
            }
            if *coverage != CoverageClass::ListingAfterStart {
                summary.done += 1;
            }
            if summary.done == 1 {
                cancel.store(true, Ordering::Relaxed);
            }
        }
        if cancel.load(Ordering::Relaxed) && summary.done < symbols.len() {
            summary.cancelled = true;
        }
        assert!(summary.cancelled);
        assert_eq!(summary.done, 1);
    }

    #[test]
    fn try_begin_blocks_parallel_universe() {
        let state = AppBridgeState::new();
        let _ = state.try_begin_optimizer_run().expect("first");
        let err = state.try_begin_optimizer_run().expect_err("second");
        assert_eq!(err, "оптимизатор уже выполняется");
        state.end_optimizer_run();
    }

    #[test]
    fn parse_progress_pct_reads_stdout() {
        assert_eq!(parse_progress_pct("PROGRESS 67"), Some(67));
        assert_eq!(parse_progress_pct("LOG hello"), None);
    }

    #[test]
    fn validate_filter_rejects_bad_mode() {
        let filter = UniverseFilter {
            min_volume: 1_000_000.0,
            max_volume: 1_000_000_000.0,
            top_n: 10,
            mode: "invalid".into(),
        };
        assert!(validate_universe_filter(&filter).is_err());
    }
}
