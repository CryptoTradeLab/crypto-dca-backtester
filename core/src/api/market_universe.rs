//! # market_universe.rs — вселенная тикеров: Bybit + CoinGecko (порт `scripts/market_universe.py`)
//!
//! Строит список торгуемых USDT-перпетуалов Bybit, пересечённый с топ-N
//! CoinGecko по капитализации, и считает медианный 30-дневный оборот.
//! CoinGecko — бесплатный API, ключ не нужен.
//!
//! Кэши лежат в папке данных приложения (`<exe>\data`):
//! `coingecko_cache.json` (список монет, TTL 1 час) и
//! `volume_cache.json` (медианы оборотов, обновляются раз в сутки).

use crate::data::Exchange;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tokio::sync::Semaphore;
use tokio::task::JoinSet;

use crate::api::universe::{SymbolMeta, UniverseReject, UniverseResult};

const BYBIT_INSTRUMENTS: &str = "https://api.bybit.com/v5/market/instruments-info";
const BYBIT_KLINES: &str = "https://api.bybit.com/v5/market/kline";
const COINGECKO_MARKETS: &str = "https://api.coingecko.com/api/v3/coins/markets";

const CG_CACHE_TTL_SEC: f64 = 3600.0;
const CG_PER_PAGE: usize = 250;
const CG_RANK_LIMIT_ALL: usize = 2000;
const VOLUME_DAYS: i64 = 30;
const KLINES_WORKERS: usize = 10;
const KLINES_THROTTLE_SEC: f64 = 0.1;
const HTTP_TIMEOUT_SECS: u64 = 30;

// ─────────────────────────────────────────────
// Публичные типы
// ─────────────────────────────────────────────

/// Параметры построения вселенной (совпадают с `UniverseFilter` в IPC).
#[derive(Debug, Clone)]
pub struct UniverseOptions {
    pub min_volume: f64,
    pub max_volume: f64,
    pub top_n: usize,
    pub mode: String,
}

impl Default for UniverseOptions {
    fn default() -> Self {
        Self {
            min_volume: 1_000_000.0,
            max_volume: 1_000_000_000.0,
            top_n: 20,
            mode: "both".into(),
        }
    }
}

/// Событие прогресса (тот же протокол, что понимал Python-скрипт).
#[derive(Debug, Clone)]
pub enum UniverseEvent {
    Log(String),
    Progress(u8),
}

impl UniverseEvent {
    pub fn to_line(&self) -> String {
        match self {
            Self::Log(msg) => format!("LOG {msg}"),
            Self::Progress(pct) => format!("PROGRESS {}", (*pct).min(100)),
        }
    }
}

// ─────────────────────────────────────────────
// Внутренние типы
// ─────────────────────────────────────────────

#[derive(Debug, Clone)]
struct Candidate {
    symbol: String,
    base_coin: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CgCoin {
    symbol: String,
    market_cap: f64,
    rank: i64,
    name: String,
}

#[derive(Debug, Serialize, Deserialize)]
struct CgCache {
    ts: f64,
    limit: usize,
    rows: Vec<CgCoin>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct VolumeCacheEntry {
    date: String,
    median: Option<f64>,
    days: i64,
}

type VolumeCache = HashMap<String, VolumeCacheEntry>;

#[derive(Debug, Clone)]
struct Matched {
    symbol: String,
    rank: i64,
}

#[derive(Debug, Clone)]
struct Accepted {
    symbol: String,
    rank: i64,
    median_turnover_30d: f64,
}

// ─────────────────────────────────────────────
// Точка входа
// ─────────────────────────────────────────────

/// Построить вселенную. Ошибки валидации входных параметров и сети
/// возвращаются наружу, как у Python-скрипта (`ERROR`).
pub async fn run<F>(
    opts: UniverseOptions,
    data_dir: PathBuf,
    mut on_event: F,
) -> Result<UniverseResult, String>
where
    F: FnMut(UniverseEvent),
{
    validate(&opts)?;
    std::fs::create_dir_all(&data_dir).map_err(|e| e.to_string())?;
    let client = reqwest::Client::new();

    on_event(UniverseEvent::Progress(0));
    let exchange = Exchange::from_data_dir(&data_dir);
    let candidates = if exchange == Exchange::Binance {
        if opts.mode == "copy" { return Err("Copy trading filter is available for Bybit only".into()); }
        fetch_binance_candidates(&client).await?
    } else {
        fetch_bybit_candidates(&client, &opts.mode, 1.0, &mut on_event).await?
    };
    on_event(UniverseEvent::Log(format!(
        "Exchange candidates after basic filters: {}",
        candidates.len()
    )));
    on_event(UniverseEvent::Progress(20));

    // top-n == 0: фильтр по рангу выключен, но ранги нужны для сортировки.
    let mut rank_lookup: Option<HashMap<String, CgCoin>> = None;
    let cg_by_symbol: HashMap<String, CgCoin> = if opts.top_n == 0 {
        on_event(UniverseEvent::Log(
            "top-n=0: фильтр по рангу отключён, берём всех кандидатов биржи".into(),
        ));
        let mut map: HashMap<String, CgCoin> = HashMap::new();
        for c in &candidates {
            map.entry(c.base_coin.clone()).or_insert(CgCoin {
                symbol: c.base_coin.clone(),
                market_cap: 0.0,
                rank: 1_000_000_000,
                name: c.base_coin.clone(),
            });
        }
        match fetch_coingecko_top(&client, CG_RANK_LIMIT_ALL, 1.0, &data_dir, &mut on_event).await {
            Ok(ranks) => rank_lookup = Some(ranks),
            Err(err) => on_event(UniverseEvent::Log(format!(
                "CoinGecko недоступен ({err}) — без рангов"
            ))),
        }
        map
    } else {
        fetch_coingecko_top(&client, opts.top_n, 1.0, &data_dir, &mut on_event).await?
    };
    on_event(UniverseEvent::Progress(30));

    let result = build_universe(
        &client,
        candidates,
        cg_by_symbol,
        rank_lookup,
        &opts,
        &data_dir,
        &mut on_event,
    )
    .await?;

    on_event(UniverseEvent::Log(format!(
        "Universe size: {}",
        result.symbols.len()
    )));
    on_event(UniverseEvent::Progress(100));
    Ok(result)
}

fn validate(opts: &UniverseOptions) -> Result<(), String> {
    if opts.min_volume < 0.0 || opts.max_volume <= 0.0 {
        return Err("min-volume/max-volume must be positive".into());
    }
    if opts.min_volume > opts.max_volume {
        return Err("min-volume must be <= max-volume".into());
    }
    if opts.top_n > 1000 {
        return Err("top-n must be between 0 and 1000".into());
    }
    match opts.mode.as_str() {
        "standard" | "copy" | "both" => Ok(()),
        other => Err(format!("unknown mode: {other}")),
    }
}

// ─────────────────────────────────────────────
// Bybit
// ─────────────────────────────────────────────

async fn fetch_binance_candidates(client: &reqwest::Client) -> Result<Vec<Candidate>, String> {
    let value = get_json_retry(client, "https://fapi.binance.com/fapi/v1/exchangeInfo", &[], "Binance instruments", 3, 0.0, &mut |_| {}).await?;
    let rows = value.get("symbols").and_then(|v| v.as_array()).ok_or("Binance instruments: expected symbols")?;
    Ok(rows.iter().filter_map(|row| {
        let field = |key| row.get(key).and_then(|v| v.as_str());
        if field("status") != Some("TRADING") || field("quoteAsset") != Some("USDT") || field("contractType") != Some("PERPETUAL") { return None; }
        Some(Candidate { symbol: field("symbol")?.to_owned(), base_coin: field("baseAsset")?.to_owned() })
    }).collect())
}

async fn fetch_bybit_candidates<F>(
    client: &reqwest::Client,
    mode: &str,
    throttle: f64,
    on_event: &mut F,
) -> Result<Vec<Candidate>, String>
where
    F: FnMut(UniverseEvent),
{
    on_event(UniverseEvent::Log(
        "fetching Bybit instruments-info".into(),
    ));
    let instruments = fetch_bybit_paginated(client, BYBIT_INSTRUMENTS, throttle, "Bybit instruments").await?;

    let mut out = Vec::new();
    for inst in instruments {
        let symbol = inst.get("symbol").and_then(|v| v.as_str()).unwrap_or("");
        let status = inst.get("status").and_then(|v| v.as_str()).unwrap_or("");
        let quote = inst.get("quoteCoin").and_then(|v| v.as_str()).unwrap_or("");
        let contract = inst
            .get("contractType")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let base_coin = inst.get("baseCoin").and_then(|v| v.as_str()).unwrap_or("");
        let copy_trading = inst
            .get("copyTrading")
            .and_then(|v| v.as_str())
            .unwrap_or("none");

        if status != "Trading" {
            continue;
        }
        if quote != "USDT" {
            continue;
        }
        if !contract.is_empty() && contract != "LinearPerpetual" {
            continue;
        }
        if !passes_copy_trading(copy_trading, mode) {
            continue;
        }
        out.push(Candidate {
            symbol: symbol.to_string(),
            base_coin: base_coin.to_string(),
        });
    }
    Ok(out)
}

fn passes_copy_trading(copy_trading: &str, mode: &str) -> bool {
    match mode {
        "standard" | "both" => true,
        "copy" => copy_trading.trim().to_lowercase() != "none",
        _ => false,
    }
}

async fn fetch_bybit_paginated(
    client: &reqwest::Client,
    url: &str,
    throttle: f64,
    label: &str,
) -> Result<Vec<serde_json::Value>, String> {
    let mut items = Vec::new();
    let mut cursor: Option<String> = None;
    loop {
        let mut params = vec![
            ("category", "linear".to_string()),
            ("limit", "1000".to_string()),
        ];
        if let Some(c) = &cursor {
            params.push(("cursor", c.clone()));
        }
        let value = get_json_retry(client, url, &params, label, 6, throttle, &mut |_| {}).await?;
        let result = value.get("result").cloned().unwrap_or(serde_json::json!({}));
        if let Some(list) = result.get("list").and_then(|v| v.as_array()) {
            items.extend(list.iter().cloned());
        }
        cursor = result
            .get("nextPageCursor")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .filter(|s| !s.is_empty());
        if cursor.is_none() {
            break;
        }
    }
    Ok(items)
}

async fn fetch_median_30d_turnover(
    exchange: Exchange,
    client: &reqwest::Client,
    symbol: &str,
    throttle: f64,
) -> (Option<f64>, i64) {
    if exchange == Exchange::Binance {
        let today = chrono::Utc::now().timestamp_millis().div_euclid(86_400_000) * 86_400_000;
        let params = vec![
            ("symbol", symbol.to_string()), ("interval", "1d".to_string()),
            ("endTime", (today - 1).to_string()), ("limit", VOLUME_DAYS.to_string()),
        ];
        let value = match get_json_retry(client, "https://fapi.binance.com/fapi/v1/klines", &params, "Binance daily klines", 2, throttle, &mut |_| {}).await {
            Ok(value) => value, Err(_) => return (None, -1),
        };
        let Some(rows) = value.as_array() else { return (None, -1); };
        let mut daily: Vec<f64> = rows.iter().filter_map(|row| row.get(7)?.as_str()?.parse().ok()).collect();
        if daily.iter().any(|v| !v.is_finite() || *v < 0.0) { return (None, -1); }
        let n = daily.len();
        if n < VOLUME_DAYS as usize { return (None, n as i64); }
        daily.sort_by(f64::total_cmp);
        let median = (daily[(n - 1) / 2] + daily[n / 2]) / 2.0;
        return (Some(median), n as i64);
    }
    let params = vec![
        ("category", "linear".to_string()),
        ("symbol", symbol.to_string()),
        ("interval", "D".to_string()),
        ("limit", VOLUME_DAYS.to_string()),
    ];
    let value = match get_json_retry(client, BYBIT_KLINES, &params, "Bybit klines", 2, throttle, &mut |_| {})
        .await
    {
        Ok(v) => v,
        Err(_) => return (None, -1),
    };
    let rows = value
        .pointer("/result/list")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    if (rows.len() as i64) < VOLUME_DAYS {
        return (None, rows.len() as i64);
    }

    let mut daily = Vec::new();
    for row in rows {
        let Some(arr) = row.as_array() else { continue };
        let turnover = arr
            .get(6)
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .and_then(|s| s.parse::<f64>().ok())
            .unwrap_or_else(|| {
                let close = arr
                    .get(4)
                    .and_then(|v| v.as_str())
                    .and_then(|s| s.parse::<f64>().ok())
                    .unwrap_or(0.0);
                let volume = arr
                    .get(5)
                    .and_then(|v| v.as_str())
                    .and_then(|s| s.parse::<f64>().ok())
                    .unwrap_or(0.0);
                close * volume
            });
        daily.push(turnover);
    }
    if (daily.len() as i64) < VOLUME_DAYS {
        return (None, daily.len() as i64);
    }
    daily.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let n = daily.len();
    let median = if n % 2 == 1 {
        daily[n / 2]
    } else {
        (daily[n / 2 - 1] + daily[n / 2]) / 2.0
    };
    (Some(median), n as i64)
}

async fn fetch_medians_parallel<F>(
    exchange: Exchange,
    client: &reqwest::Client,
    symbols: &[String],
    on_event: &mut F,
) -> HashMap<String, (Option<f64>, i64)>
where
    F: FnMut(UniverseEvent),
{
    let mut results = HashMap::new();
    if symbols.is_empty() {
        return results;
    }
    let total = symbols.len();
    let sem = Arc::new(Semaphore::new(KLINES_WORKERS));
    let mut set: JoinSet<(String, (Option<f64>, i64))> = JoinSet::new();

    for sym in symbols {
        let Ok(permit) = sem.clone().acquire_owned().await else {
            break;
        };
        let client = client.clone();
        let s = sym.clone();
        set.spawn(async move {
            let _permit = permit;
            tokio::time::sleep(Duration::from_secs_f64(KLINES_THROTTLE_SEC)).await;
            let r = fetch_median_30d_turnover(exchange, &client, &s, 0.0).await;
            (s, r)
        });
    }

    let mut done = 0usize;
    while let Some(joined) = set.join_next().await {
        done += 1;
        if let Ok((sym, r)) = joined {
            results.insert(sym, r);
        }
        if done % 25 == 0 || done == total {
            on_event(UniverseEvent::Progress(
                (35 + 60 * done / total) as u8,
            ));
        }
    }
    results
}

// ─────────────────────────────────────────────
// CoinGecko
// ─────────────────────────────────────────────

async fn fetch_coingecko_top<F>(
    client: &reqwest::Client,
    top_n: usize,
    throttle: f64,
    data_dir: &Path,
    on_event: &mut F,
) -> Result<HashMap<String, CgCoin>, String>
where
    F: FnMut(UniverseEvent),
{
    on_event(UniverseEvent::Log(format!(
        "fetching CoinGecko top-{top_n}"
    )));
    let cache_path = data_dir.join("coingecko_cache.json");
    let cached: Option<CgCache> = std::fs::read_to_string(&cache_path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok());
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0);

    let mut rows: Option<Vec<CgCoin>> = None;
    if let Some(c) = &cached {
        if now - c.ts < CG_CACHE_TTL_SEC && c.limit >= top_n {
            rows = Some(c.rows.clone());
            on_event(UniverseEvent::Log(
                "CoinGecko: список из кэша (<1 ч)".into(),
            ));
        }
    }

    if rows.is_none() {
        let mut acc: Vec<CgCoin> = Vec::new();
        let mut page = 1usize;
        while acc.len() < top_n {
            let params = vec![
                ("vs_currency", "usd".to_string()),
                ("order", "market_cap_desc".to_string()),
                ("per_page", CG_PER_PAGE.to_string()),
                ("page", page.to_string()),
                ("sparkline", "false".to_string()),
            ];
            let value = get_json_retry(
                client,
                COINGECKO_MARKETS,
                &params,
                "CoinGecko",
                4,
                throttle,
                &mut |m| on_event(UniverseEvent::Log(m)),
            )
            .await?;
            let Some(arr) = value.as_array() else {
                return Err("CoinGecko: unexpected response".into());
            };
            if arr.is_empty() {
                break;
            }
            for coin in arr {
                acc.push(CgCoin {
                    symbol: coin
                        .get("symbol")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_uppercase(),
                    market_cap: coin
                        .get("market_cap")
                        .and_then(|v| v.as_f64())
                        .unwrap_or(0.0),
                    rank: coin
                        .get("market_cap_rank")
                        .and_then(|v| v.as_i64())
                        .unwrap_or(0),
                    name: coin
                        .get("name")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string(),
                });
            }
            if arr.len() < CG_PER_PAGE {
                break;
            }
            page += 1;
        }
        let cache = CgCache {
            ts: now,
            limit: top_n,
            rows: acc.clone(),
        };
        if let Ok(text) = serde_json::to_string(&cache) {
            let _ = std::fs::write(&cache_path, text);
        }
        rows = Some(acc);
    }

    let mut by_symbol: HashMap<String, CgCoin> = HashMap::new();
    for coin in rows.unwrap_or_default().into_iter().take(top_n) {
        if coin.symbol.is_empty() || coin.rank <= 0 {
            continue;
        }
        match by_symbol.get(&coin.symbol) {
            Some(prev) if prev.rank <= coin.rank => {}
            _ => {
                by_symbol.insert(coin.symbol.clone(), coin);
            }
        }
    }
    Ok(by_symbol)
}

// ─────────────────────────────────────────────
// Сборка вселенной
// ─────────────────────────────────────────────

async fn build_universe<F>(
    client: &reqwest::Client,
    candidates: Vec<Candidate>,
    cg_by_symbol: HashMap<String, CgCoin>,
    rank_lookup: Option<HashMap<String, CgCoin>>,
    opts: &UniverseOptions,
    data_dir: &Path,
    on_event: &mut F,
) -> Result<UniverseResult, String>
where
    F: FnMut(UniverseEvent),
{
    let mut bybit_by_base: HashMap<String, Candidate> = HashMap::new();
    for item in &candidates {
        bybit_by_base.insert(item.base_coin.to_uppercase(), item.clone());
    }
    // Тикеры с множителем (1000PEPE) привязываем к базовой монете,
    // если «чистого» тикера на Bybit нет.
    for item in &candidates {
        bybit_by_base
            .entry(norm_base(&item.base_coin))
            .or_insert_with(|| item.clone());
    }

    let mut rejected: Vec<UniverseReject> = Vec::new();
    let mut cg_ranked: Vec<CgCoin> = cg_by_symbol.into_values().collect();
    cg_ranked.sort_by(|a, b| {
        a.rank
            .cmp(&b.rank)
            .then_with(|| b.market_cap.partial_cmp(&a.market_cap).unwrap_or(std::cmp::Ordering::Equal))
    });

    let mut missing_names: Vec<String> = Vec::new();
    let mut matched: Vec<Matched> = Vec::new();
    for cg in cg_ranked {
        let Some(item) = bybit_by_base.get(&cg.symbol) else {
            missing_names.push(cg.symbol.clone());
            continue;
        };
        let mut rank = cg.rank;
        if rank >= 1_000_000_000 {
            if let Some(lookup) = &rank_lookup {
                let hit = lookup
                    .get(&cg.symbol)
                    .or_else(|| lookup.get(&norm_base(&cg.symbol)));
                rank = hit.map(|h| h.rank).unwrap_or(1_000_000_000);
            }
        }
        matched.push(Matched {
            symbol: item.symbol.clone(),
            rank,
        });
    }

    if !missing_names.is_empty() {
        rejected.push(UniverseReject {
            symbol: None,
            reason: format!(
                "нет подходящих USDT linear perpetual (из CoinGecko top-N): {}",
                missing_names.join(", ")
            ),
        });
    }

    let day = chrono::Utc::now().format("%Y-%m-%d").to_string();
    let volume_path = data_dir.join("volume_cache.json");
    let mut cache: VolumeCache = std::fs::read_to_string(&volume_path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();

    let symbols_for_fetch: Vec<String> = matched
        .iter()
        .filter(|m| cache.get(&m.symbol).map(|c| c.date.as_str()) != Some(day.as_str()))
        .map(|m| m.symbol.clone())
        .collect();
    if !symbols_for_fetch.is_empty() {
        on_event(UniverseEvent::Log(format!(
            "30-дневные медианы: запрос {}, из кэша {}",
            symbols_for_fetch.len(),
            matched.len() - symbols_for_fetch.len()
        )));
    }
    let fetched = fetch_medians_parallel(Exchange::from_data_dir(data_dir), client, &symbols_for_fetch, on_event).await;

    if !symbols_for_fetch.is_empty() {
        let errors = fetched.values().filter(|(_, days)| *days < 0).count();
        if symbols_for_fetch.len() >= 10 && errors > symbols_for_fetch.len() / 2 {
            return Err(format!(
                "не удалось получить klines для {errors}/{} тикеров (лимит биржи?) — попробуйте ещё раз",
                symbols_for_fetch.len()
            ));
        }
        if errors > 0 {
            on_event(UniverseEvent::Log(format!(
                "klines не получены для {errors}/{} тикеров — отклоняю их",
                symbols_for_fetch.len()
            )));
        }
    }

    let mut below_min = 0usize;
    let mut above_max = 0usize;
    let mut accepted: Vec<Accepted> = Vec::new();

    for item in &matched {
        let (median, days) = if let Some(c) = cache.get(&item.symbol) {
            if c.date == day {
                (c.median, c.days)
            } else {
                let r = fetched.get(&item.symbol).copied().unwrap_or((None, -1));
                cache.insert(
                    item.symbol.clone(),
                    VolumeCacheEntry {
                        date: day.clone(),
                        median: r.0,
                        days: r.1,
                    },
                );
                r
            }
        } else {
            let r = fetched.get(&item.symbol).copied().unwrap_or((None, -1));
            cache.insert(
                item.symbol.clone(),
                VolumeCacheEntry {
                    date: day.clone(),
                    median: r.0,
                    days: r.1,
                },
            );
            r
        };

        if days < 0 {
            rejected.push(UniverseReject {
                symbol: Some(item.symbol.clone()),
                reason: "ошибка запроса klines".into(),
            });
            continue;
        }
        if days < VOLUME_DAYS {
            rejected.push(UniverseReject {
                symbol: Some(item.symbol.clone()),
                reason: format!("новый листинг: история всего {days} дн. из {VOLUME_DAYS}"),
            });
            continue;
        }
        let Some(median) = median else {
            rejected.push(UniverseReject {
                symbol: Some(item.symbol.clone()),
                reason: "ошибка запроса klines".into(),
            });
            continue;
        };
        if median < opts.min_volume {
            below_min += 1;
            continue;
        }
        if median > opts.max_volume {
            above_max += 1;
            continue;
        }
        accepted.push(Accepted {
            symbol: item.symbol.clone(),
            rank: item.rank,
            median_turnover_30d: median,
        });
    }

    if let Ok(text) = serde_json::to_string(&cache) {
        let _ = std::fs::write(&volume_path, text);
    }

    if below_min > 0 {
        rejected.push(UniverseReject {
            symbol: None,
            reason: format!(
                "{below_min} тикер(ов): медианный оборот 30д ниже min {}",
                fmt_vol(opts.min_volume)
            ),
        });
    }
    if above_max > 0 {
        rejected.push(UniverseReject {
            symbol: None,
            reason: format!(
                "{above_max} тикер(ов): медианный оборот 30д выше max {}",
                fmt_vol(opts.max_volume)
            ),
        });
    }

    accepted.sort_by(|a, b| {
        a.rank
            .cmp(&b.rank)
            .then_with(|| {
                b.median_turnover_30d
                    .partial_cmp(&a.median_turnover_30d)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .then_with(|| a.symbol.cmp(&b.symbol))
    });
    if opts.top_n > 0 && accepted.len() > opts.top_n {
        accepted.truncate(opts.top_n);
    }

    let symbols: Vec<String> = accepted.iter().map(|a| a.symbol.clone()).collect();
    let mut meta: HashMap<String, SymbolMeta> = HashMap::new();
    for a in &accepted {
        meta.insert(
            a.symbol.clone(),
            SymbolMeta {
                rank: (a.rank > 0 && a.rank < 1_000_000_000).then_some(a.rank as u32),
                volume: a.median_turnover_30d,
            },
        );
    }

    Ok(UniverseResult {
        symbols,
        rejected,
        meta,
    })
}

/// 1000PEPE -> PEPE, 1000000BABYDOGE -> BABYDOGE (множитель лота Bybit).
fn norm_base(base: &str) -> String {
    let bytes = base.as_bytes();
    if bytes.first() == Some(&b'1') {
        let zeros = bytes.iter().skip(1).take_while(|&&c| c == b'0').count();
        if zeros >= 3 {
            if let Some(&next) = bytes.get(1 + zeros) {
                if next.is_ascii_uppercase() {
                    return base[1 + zeros..].to_string();
                }
            }
        }
    }
    base.to_string()
}

fn fmt_vol(v: f64) -> String {
    if v >= 1e9 {
        format!("${:.2}B", v / 1e9)
    } else {
        format!("${:.1}M", v / 1e6)
    }
}

// ─────────────────────────────────────────────
// HTTP
// ─────────────────────────────────────────────

async fn get_json_retry(
    client: &reqwest::Client,
    url: &str,
    params: &[(&str, String)],
    label: &str,
    max_retries: u32,
    throttle: f64,
    log: &mut impl FnMut(String),
) -> Result<serde_json::Value, String> {
    for attempt in 0..max_retries {
        if throttle > 0.0 {
            tokio::time::sleep(Duration::from_secs_f64(throttle)).await;
        }
        match client
            .get(url)
            .query(params)
            .header("User-Agent", "backtester/0.1")
            .timeout(Duration::from_secs(HTTP_TIMEOUT_SECS))
            .send()
            .await
        {
            Ok(resp) => {
                let status = resp.status();
                if status.as_u16() == 429 {
                    let wait = (throttle * 2f64.powi(attempt as i32 + 1)).min(60.0);
                    log(format!("{label}: rate limit 429, retry in {wait:.1}s"));
                    tokio::time::sleep(Duration::from_secs_f64(wait)).await;
                    continue;
                }
                if !status.is_success() {
                    if attempt + 1 >= max_retries {
                        return Err(format!("{label}: HTTP {status}"));
                    }
                    tokio::time::sleep(Duration::from_secs_f64(
                        (throttle * 2f64.powi(attempt as i32)).min(60.0),
                    ))
                    .await;
                    continue;
                }
                let value: serde_json::Value = resp
                    .json()
                    .await
                    .map_err(|e| format!("{label}: JSON {e}"))?;
                if let Some(code) = value.get("retCode").and_then(|v| v.as_i64()) {
                    if code != 0 {
                        let msg = value
                            .get("retMsg")
                            .and_then(|v| v.as_str())
                            .unwrap_or("unknown error");
                        return Err(format!("{label}: {msg}"));
                    }
                }
                return Ok(value);
            }
            Err(err) => {
                if attempt + 1 >= max_retries {
                    return Err(format!("{label}: {err}"));
                }
                tokio::time::sleep(Duration::from_secs_f64(
                    (throttle * 2f64.powi(attempt as i32)).min(60.0),
                ))
                .await;
            }
        }
    }
    Err(format!(
        "{label}: rate limit exceeded after {max_retries} retries"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    #[ignore = "live public API, two daily turnover requests"]
    async fn exchange_volume_smoke() {
        let client = reqwest::Client::new();
        let candidates = fetch_binance_candidates(&client).await.unwrap();
        assert!(candidates.iter().any(|c| c.symbol == "HYPEUSDT"));
        let (bybit, bd) = fetch_median_30d_turnover(Exchange::Bybit, &client, "HYPEUSDT", 0.1).await;
        let (binance, nd) = fetch_median_30d_turnover(Exchange::Binance, &client, "HYPEUSDT", 0.1).await;
        assert_eq!(bd, 30);
        assert_eq!(nd, 30);
        let bybit = bybit.unwrap();
        let binance = binance.unwrap();
        assert!(bybit > 0.0 && binance > 0.0 && bybit != binance);
        println!("HYPEUSDT 30-day median USDT turnover: Bybit={bybit:.2}; Binance={binance:.2}");
    }

    #[test]
    fn normalizes_bybit_lot_multipliers() {
        assert_eq!(norm_base("1000PEPE"), "PEPE");
        assert_eq!(norm_base("1000000BABYDOGE"), "BABYDOGE");
        assert_eq!(norm_base("BTC"), "BTC");
        assert_eq!(norm_base("1000SATS"), "SATS");
    }

    #[test]
    fn formats_volumes() {
        assert_eq!(fmt_vol(2_500_000.0), "$2.5M");
        assert_eq!(fmt_vol(1_250_000_000.0), "$1.25B");
    }
}
