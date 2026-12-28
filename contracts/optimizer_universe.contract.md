# contracts/optimizer_universe.contract.md

## Модуль: api/universe (этап 3)

Групповой оптимизатор по фильтру вселенной. Задачи 33–36.

---

## IPC — типы запросов

```rust
UniverseFilter {
    min_volume: f64,
    max_volume: f64,
    top_n: u32,           // 3..200
    mode: String,         // "standard" | "copy" | "both" — standard/both: все; copy: только copy-trading
}

UniverseReject {
    symbol: Option<String>,
    reason: String,
}

UniverseResult {
    symbols: Vec<String>,           // отсортированы по market cap desc
    rejected: Vec<UniverseReject>,
}

MultiOptimizerConfig {
    symbols: Vec<String>,           // зафиксирован после превью
    universe_run_id: String,      // UUID, генерирует фронт
    base: OptimizerConfig,          // поле symbol игнорируется
}
```

---

## IPC — события (payload)

```rust
UniverseProgressPayload {
    phase: String,      // "checking_data" | "downloading" | "optimizing"
    symbol: String,
    symbol_index: usize,
    symbol_total: usize,
    completed: usize,   // optimizing: комбинации; downloading: 0–100
    total: usize,
}

UniverseSymbolDone {
    id: String,
    symbol: String,
    universe_run_id: String,
    attempted: usize,
    cancelled: bool,
    elapsed_ms: u64,
    best_score: f64,
    table_top_k: Vec<...>,          // урезанная таблица для UI
}

UniverseDone {
    universe_run_id: String,
    done: usize,
    skipped: Vec<{ symbol: String, reason: String }>,
    cancelled: bool,
    total: usize,
}
```

---

## Tauri команды

| Команда | Вход | Выход |
|---|---|---|
| `get_universe` | `UniverseFilter` | `UniverseResult` |
| `run_optimizer_universe` | `MultiOptimizerConfig` | `()` (результат через events) |
| `stop_optimizer` | — | без изменений |

---

## Tauri события

| Событие | Payload |
|---|---|
| `optimizer-universe-progress` | `UniverseProgressPayload` |
| `optimizer-universe-symbol` | `UniverseSymbolDone` |
| `optimizer-universe-error` | `{ symbol, reason }` — toast, прогон продолжается |
| `optimizer-universe-done` | `UniverseDone` |

---

## Покрытие данных — `data_coverage.rs`

```rust
enum CoverageClass {
    Covers,             // first <= start && last >= end
    Partial,            // last < end
    Missing,            // нет parquet или first > end
    ListingAfterStart,  // first > start (листинг позже окна)
}

classify_symbol_coverage(symbol, start_ms, end_ms, data_dir) -> CoverageClass
```

Лёгкая проверка по first/last из parquet metadata. **Не** вызывать `download_data.py check`.

| Класс | Действие в конвейере |
|---|---|
| `Covers` | сразу optimize |
| `Partial` | `download_data.py --command update` |
| `Missing` | `download_data.py --command add --from-date` |
| `ListingAfterStart` | skip + reason |

---

## Конкурентность и busy-слот

- **`OPT_POOL`:** `rayon::ThreadPool`, `num_threads = available_parallelism() - 1` (мин. 1).
- `run_optimizer` и `run_optimizer_universe` выполняют сетку внутри `OPT_POOL.install(...)`.
- **Инвариант:** один busy-слот на `run_optimizer` и `run_optimizer_universe`.

```rust
try_begin_optimizer_run() -> Result<Arc<AtomicBool>, String>  // Err если занят
end_optimizer_run()
is_optimizer_busy() -> bool
```

При занятом слоте: `Err("оптимизатор уже выполняется")`.

---

## Зависимости

- `api/state.rs` — OPT_POOL, busy-слот
- `api/data_coverage.rs` — classify_symbol_coverage
- `api/tauri_bridge.rs` — helpers: grid builders, load_store, python spawn
- `optimizer/runner.rs` — OptimizerRunner
- `scripts/market_universe.py` — get_universe (задача 35)
- `scripts/download_data.py` — add/update (задача 34)
