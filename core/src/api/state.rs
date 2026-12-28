//! # state.rs — общее состояние Tauri (кэш, отмена оптимизатора)

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex};

use crate::api::candle_cache::CandleCache;
use crate::data::ArrowStore;
use crate::optimizer::BacktestCache;

/// Выделенный rayon-пул для оптимизатора (резерв 1 CPU-ядра для UI/бэктеста).
static OPT_POOL: LazyLock<rayon::ThreadPool> = LazyLock::new(|| {
    let n = std::thread::available_parallelism()
        .map(|p| p.get().saturating_sub(1).max(1))
        .unwrap_or(1);
    rayon::ThreadPoolBuilder::new()
        .num_threads(n)
        .build()
        .expect("OPT_POOL")
});

/// Доступ к выделенному пулу оптимизатора.
pub fn opt_pool() -> &'static rayon::ThreadPool {
    &OPT_POOL
}

/// Состояние приложения, доступное из IPC-команд.
pub struct AppBridgeState {
    /// Кэш результатов оптимизатора (между прогонами параметров в одной
    /// оптимизации). Кэш одиночного бэктеста намеренно отключён — см.
    /// run_backtest, где use_cache игнорируется.
    pub backtest_cache: Arc<BacktestCache>,
    /// Кэш агрегированных свечей по таймфреймам (ускоряет смену ТФ в UI).
    pub candle_cache: Arc<CandleCache>,
    /// Кэш загруженных ArrowStore по символу. Убирает повторное чтение
    /// parquet-файлов с диска при смене таймфрейма, зуме и скролле графика.
    /// Хранит ПОЛНЫЙ стор (весь диапазон) — используется бэктестом, которому
    /// нужны свечи за весь период прогона, а не только окно графика.
    pub store_cache: Arc<StoreCache>,
    /// Кэш оконных загрузок графика: только диапазон [from_ts, to_ts], который
    /// просит UI. Ключ — symbol|from|to. Это ускоряет смену тикера: грузим не
    /// всю историю (у старых монет 2.7M свечей ~7с), а только окно графика
    /// (7 дней ~672 свечи ~0.1с). Не трогает store_cache, чтобы не сломать
    /// бэктест.
    pub range_cache: Arc<RangeCache>,
    /// Токен отмены текущего прогона оптимизатора (отдельный на каждый запуск).
    current_cancel: Mutex<Option<Arc<AtomicBool>>>,
}

/// Потокобезопасный кэш ArrowStore, разделяемый между запросами свечей.
///
/// Защищён от гонки простым способом: вся загрузка символа происходит под
/// одним локом `stores`. Если несколько запросов одновременно просят один
/// символ, пока он ещё не загружен — они выстраиваются в очередь на локе;
/// первый читает диск, остальные, получив лок, находят стор уже в кэше и
/// возвращают его, не читая диск повторно. Это устраняет двойную/тройную
/// загрузку при старте UI, когда несколько эффектов одновременно дёргают
/// get_candles.
pub struct StoreCache {
    stores: Mutex<HashMap<String, Arc<ArrowStore>>>,
}

impl Default for StoreCache {
    fn default() -> Self {
        Self::new()
    }
}

impl StoreCache {
    pub fn new() -> Self {
        StoreCache {
            stores: Mutex::new(HashMap::new()),
        }
    }

    /// Взять стор из кэша, если он уже загружен.
    pub fn get(&self, symbol: &str) -> Option<Arc<ArrowStore>> {
        self.stores
            .lock()
            .ok()
            .and_then(|m| m.get(symbol).cloned())
    }

    /// Получить стор символа, загрузив его через `loader`, если в кэше нет.
    /// Параллельные запросы одного символа не читают диск повторно (см. описание
    /// StoreCache).
    pub fn get_or_load<F>(&self, symbol: &str, loader: F) -> (Arc<ArrowStore>, bool)
    where
        F: FnOnce() -> Arc<ArrowStore>,
    {
        let mut stores = match self.stores.lock() {
            Ok(g) => g,
            Err(_) => {
                // poisoned — грузим без кэша.
                return (loader(), false);
            }
        };
        // Пока ждали лок, другой поток мог уже загрузить символ.
        if let Some(s) = stores.get(symbol) {
            return (s.clone(), true);
        }
        let store = loader();
        stores.insert(symbol.to_string(), store.clone());
        (store, false)
    }

    /// Сохранить стор символа в кэш (оставлено для совместимости).
    pub fn insert(&self, symbol: String, store: Arc<ArrowStore>) {
        if let Ok(mut m) = self.stores.lock() {
            m.insert(symbol, store);
        }
    }

    /// Полностью сбросить кэш (например, после скачивания новых баров на диск).
    /// Бэктест и график должны перечитать parquet с диска, иначе увидят
    /// устаревшие свечи из памяти.
    pub fn clear(&self) {
        if let Ok(mut m) = self.stores.lock() {
            m.clear();
        }
    }
}

/// Кэш оконных загрузок графика: только диапазон [from_ts, to_ts], который
/// просит UI. Ключ — `symbol|from_ts|to_ts`. Позволяет при повторном показе
/// того же окна (например, смена ТФ без смены диапазона) не читать диск.
/// При расширении/сдвиге окна ключ меняется → перезагрузка нужного диапазона.
pub struct RangeCache {
    inner: Mutex<HashMap<String, Arc<ArrowStore>>>,
}

impl Default for RangeCache {
    fn default() -> Self {
        Self::new()
    }
}

impl RangeCache {
    pub fn new() -> Self {
        RangeCache {
            inner: Mutex::new(HashMap::new()),
        }
    }

    /// Ключ: символ + границы диапазона.
    pub fn key(symbol: &str, from_ts: i64, to_ts: i64) -> String {
        format!("{}|{}|{}", symbol, from_ts, to_ts)
    }

    /// Взять загруженный диапазон из кэша.
    pub fn get(&self, key: &str) -> Option<Arc<ArrowStore>> {
        self.inner.lock().ok().and_then(|m| m.get(key).cloned())
    }

    /// Сохранить загруженный диапазон в кэш.
    pub fn insert(&self, key: String, store: Arc<ArrowStore>) {
        if let Ok(mut m) = self.inner.lock() {
            // Ограничение роста: при переполнении очищаем (окна маленькие).
            if m.len() > 200 {
                m.clear();
            }
            m.insert(key, store);
        }
    }

    /// Полностью сбросить кэш оконных загрузок (после обновления баров на диске).
    pub fn clear(&self) {
        if let Ok(mut m) = self.inner.lock() {
            m.clear();
        }
    }
}

impl Default for AppBridgeState {
    fn default() -> Self {
        Self::new()
    }
}

impl AppBridgeState {
    pub fn new() -> Self {
        AppBridgeState {
            backtest_cache: Arc::new(BacktestCache::new()),
            candle_cache: Arc::new(CandleCache::new()),
            store_cache: Arc::new(StoreCache::new()),
            range_cache: Arc::new(RangeCache::new()),
            current_cancel: Mutex::new(None),
        }
    }

    /// Попытаться занять слот оптимизатора.
    ///
    /// Возвращает `Err("оптимизатор уже выполняется")`, если одиночный или
    /// групповой прогон уже идёт.
    pub fn try_begin_optimizer_run(&self) -> Result<Arc<AtomicBool>, String> {
        let mut slot = self
            .current_cancel
            .lock()
            .map_err(|_| "ошибка блокировки слота оптимизатора".to_string())?;
        if slot.is_some() {
            return Err("оптимизатор уже выполняется".into());
        }
        let cancel = Arc::new(AtomicBool::new(false));
        *slot = Some(Arc::clone(&cancel));
        Ok(cancel)
    }

    /// Занят ли слот оптимизатора (одиночный или групповой прогон).
    pub fn is_optimizer_busy(&self) -> bool {
        self.current_cancel
            .lock()
            .ok()
            .is_some_and(|slot| slot.is_some())
    }

    /// Завершить прогон оптимизатора и сбросить токен отмены.
    pub fn end_optimizer_run(&self) {
        if let Ok(mut slot) = self.current_cancel.lock() {
            *slot = None;
        }
    }

    /// Запросить остановку только текущего прогона.
    pub fn request_optimizer_stop(&self) {
        if let Ok(slot) = self.current_cancel.lock() {
            if let Some(c) = slot.as_ref() {
                c.store(true, Ordering::Relaxed);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn try_begin_optimizer_run_rejects_second_call() {
        let state = AppBridgeState::new();
        assert!(!state.is_optimizer_busy());
        let _first = state.try_begin_optimizer_run().expect("первый вызов OK");
        assert!(state.is_optimizer_busy());
        let err = state
            .try_begin_optimizer_run()
            .expect_err("второй вызов без end должен вернуть Err");
        assert_eq!(err, "оптимизатор уже выполняется");
        state.end_optimizer_run();
        assert!(!state.is_optimizer_busy());
    }
}
