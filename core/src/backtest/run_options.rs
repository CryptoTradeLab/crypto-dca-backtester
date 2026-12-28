//! # run_options.rs — режимы запуска бэктеста

/// Параметры одного прогона (полный UI или лёгкий metrics-only для оптимизатора).
#[derive(Debug, Clone, Copy, Default)]
pub struct BacktestRunOptions {
    /// Не строить equity_curve и trade_markers (только fills + метрики).
    pub metrics_only: bool,
    /// Прервать прогон, если текущая просадка превысила порог (%).
    pub max_drawdown_limit: Option<f64>,
    /// Ликвидация только на open + adverse extreme свечи (без каждого price event).
    /// Шпиль с откатом не пропускается: Long проверяет Low, Short — High.
    /// Теряется лишь точный момент внутри пути (маркер ближе к extreme/концу свечи).
    pub coarse_liquidation: bool,
}

impl BacktestRunOptions {
    /// Полный прогон для UI-бэктеста.
    pub fn full() -> Self {
        Self {
            metrics_only: false,
            max_drawdown_limit: None,
            // UI и оптимизатор: одна схема — open + adverse extreme.
            // Проверка на каждом PriceEvent давала ~1с+ на 400k свечей без выигрыша
            // по факту ликвидации (extreme уже ловит шпиль).
            coarse_liquidation: true,
        }
    }

    /// Лёгкий прогон для сетки оптимизатора.
    pub fn optimizer(max_drawdown_limit: Option<f64>) -> Self {
        Self {
            metrics_only: true,
            max_drawdown_limit,
            coarse_liquidation: true,
        }
    }
}
