//! # metrics.rs — ранжирование результатов оптимизации
//!
//! Принимает список BacktestResult, сортирует по выбранному критерию.

use crate::types::{BacktestMetrics, GridBotConfig};

/// Конфигурация одного прогона оптимизатора
#[derive(Debug, Clone)]
pub enum OptimizedConfig {
    GridBot(GridBotConfig),
}

/// Результат одного прогона оптимизатора
#[derive(Debug, Clone)]
pub struct OptimizationResult {
    pub config: OptimizedConfig,
    pub metrics: BacktestMetrics,
    /// Итоговый score для ранжирования
    pub score: f64,
    /// PnL-субскор Quality Score (0..100, percentile по набору прогона)
    pub pnl_score: f64,
    /// PF-субскор Quality Score (0..100, кусочно-линейная карта с насыщением)
    pub pf_score: f64,
    /// DD-субскор Quality Score (0..100, кусочно-линейная карта с плато)
    pub dd_score: f64,
    /// Quality Score (0..100) = 0.45*pnl_score + 0.30*pf_score + 0.25*dd_score
    pub quality_score: f64,
}

/// Критерий оптимизации
#[derive(Debug, Clone, Copy)]
pub enum OptimizationTarget {
    /// Максимум Sharpe Ratio (риск-скорректированная доходность)
    MaxSharpe,
    /// Максимум чистой доходности
    MaxReturn,
    /// Минимум просадки
    MinDrawdown,
    /// Максимум Profit Factor
    MaxProfitFactor,
    /// Взвешенный: Sharpe * 0.4 + Return * 0.3 - Drawdown * 0.3
    Balanced,
}

impl OptimizationTarget {
    /// Рассчитать score для результата
    pub fn score(&self, m: &BacktestMetrics) -> f64 {
        match self {
            Self::MaxSharpe => {
                if m.sharpe_ratio.is_finite() { m.sharpe_ratio } else { 0.0 }
            }
            Self::MaxReturn => m.total_return_pct,
            Self::MinDrawdown => {
                if m.max_drawdown_pct > 0.0 { -m.max_drawdown_pct } else { 0.0 }
            }
            Self::MaxProfitFactor => {
                if m.profit_factor.is_finite() { m.profit_factor } else { 0.0 }
            }
            Self::Balanced => {
                let sharpe = if m.sharpe_ratio.is_finite() { m.sharpe_ratio } else { 0.0 };
                let ret    = m.total_return_pct / 100.0;
                let dd     = m.max_drawdown_pct / 100.0;
                sharpe * 0.4 + ret * 0.3 - dd * 0.3
            }
        }
    }
}

// ─── Quality Score ──────────────────────────────────────────────────────────
// QS = 0.45 * PnL Score + 0.30 * PF Score + 0.25 * DD Score, все субскоры в 0..100.
// PnL Score считается percentile-ранжированием по всему набору прогона,
// PF/DD Score — кусочно-линейными картами, устойчивыми к выбросам.

/// PnL Score: rank-based перцентиль (0..100) по набору значений текущего прогона.
/// Лучший PnL -> ~100, медианный -> ~50, худший -> ~0. Нефинитные значения -> 0.
/// Одинаковые значения получают одинаковый score (середина своей группы).
fn percentile_pnl_scores(pnl_values: &[f64]) -> Vec<f64> {
    let mut finite: Vec<f64> = pnl_values.iter().copied().filter(|v| v.is_finite()).collect();
    let m = finite.len();
    if m == 0 {
        return vec![0.0; pnl_values.len()];
    }
    finite.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let mut out = Vec::with_capacity(pnl_values.len());
    for v in pnl_values {
        if !v.is_finite() {
            out.push(0.0);
            continue;
        }
        if m == 1 {
            out.push(50.0);
            continue;
        }
        let lo = finite.partition_point(|x| *x < *v);
        let hi = finite.partition_point(|x| *x <= *v);
        let mid = (lo + hi) as f64 / 2.0 - 0.5;
        out.push(mid / (m as f64 - 1.0) * 100.0);
    }
    out
}

/// Якоря PF Score: (PF, score). Основной вес — в диапазоне 2..5,
/// PF >= 10 (как правило мало сделок) — насыщение на 99.
const PF_ANCHORS: [(f64, f64); 8] = [
    (0.5, 0.0),
    (1.0, 15.0),
    (1.2, 30.0),
    (1.5, 45.0),
    (2.0, 65.0),
    (3.0, 85.0),
    (5.0, 95.0),
    (10.0, 99.0),
];

/// PF Score (0..100). Inf (нет убыточных сделок) трактуется как насыщение 99,
/// NaN — как 0. Линейная интерполяция между якорями, за пределами — clamp.
pub fn pf_score(pf: f64) -> f64 {
    if pf.is_nan() {
        return 0.0;
    }
    if !pf.is_finite() {
        return PF_ANCHORS.last().unwrap().1;
    }
    if pf <= PF_ANCHORS[0].0 {
        return PF_ANCHORS[0].1;
    }
    if pf >= PF_ANCHORS.last().unwrap().0 {
        return PF_ANCHORS.last().unwrap().1;
    }
    let mut prev = PF_ANCHORS[0];
    for cur in &PF_ANCHORS[1..] {
        if pf <= cur.0 {
            let t = (pf - prev.0) / (cur.0 - prev.0);
            return prev.1 + t * (cur.1 - prev.1);
        }
        prev = *cur;
    }
    PF_ANCHORS.last().unwrap().1
}

/// Якоря DD Score: (DD%, score). Плато наверху — малый DD (1..10%)
/// не считается «намного лучше» соседних. DD > 100% -> 0.
const DD_ANCHORS: [(f64, f64); 9] = [
    (0.0, 98.0),
    (5.0, 95.0),
    (10.0, 92.0),
    (20.0, 85.0),
    (30.0, 70.0),
    (40.0, 50.0),
    (50.0, 25.0),
    (60.0, 5.0),
    (100.0, 0.0),
];

/// DD Score (0..100): меньше DD -> выше score. NaN/Inf -> 0, отрицательный -> 0%.
pub fn dd_score(dd: f64) -> f64 {
    if !dd.is_finite() {
        return 0.0;
    }
    let dd = dd.max(0.0);
    if dd <= DD_ANCHORS[0].0 {
        return DD_ANCHORS[0].1;
    }
    if dd >= DD_ANCHORS.last().unwrap().0 {
        return 0.0;
    }
    let mut prev = DD_ANCHORS[0];
    for cur in &DD_ANCHORS[1..] {
        if dd <= cur.0 {
            let t = (dd - prev.0) / (cur.0 - prev.0);
            return prev.1 + t * (cur.1 - prev.1);
        }
        prev = *cur;
    }
    0.0
}

/// Таблица результатов оптимизации
pub struct OptimizationTable {
    pub results: Vec<OptimizationResult>,
    pub target: OptimizationTarget,
}

impl OptimizationTable {
    pub fn new(target: OptimizationTarget) -> Self {
        OptimizationTable { results: Vec::new(), target }
    }

    /// Добавить результат прогона
    pub fn push(&mut self, config: OptimizedConfig, metrics: BacktestMetrics) {
        let score = self.target.score(&metrics);
        self.results.push(OptimizationResult {
            config,
            metrics,
            score,
            pnl_score: 0.0,
            pf_score: 0.0,
            dd_score: 0.0,
            quality_score: 0.0,
        });
    }

    /// Рассчитать Quality Score для ВСЕХ результатов набора (нормализация PnL
    /// по распределению текущего прогона). Вызывается после полного сбора,
    /// до любых truncate/top-K. Существующий `score`/порядок не меняются.
    pub fn compute_quality_scores(&mut self) {
        let pnl: Vec<f64> = self.results.iter().map(|r| r.metrics.total_return_pct).collect();
        let pnl_scores = percentile_pnl_scores(&pnl);
        for (r, pnl_s) in self.results.iter_mut().zip(pnl_scores) {
            r.pnl_score = pnl_s;
            r.pf_score = pf_score(r.metrics.profit_factor);
            r.dd_score = dd_score(r.metrics.max_drawdown_pct);
            r.quality_score = 0.45 * r.pnl_score + 0.30 * r.pf_score + 0.25 * r.dd_score;
        }
    }

    /// Отсортировать по score (лучший первый)
    pub fn sort(&mut self) {
        self.results.sort_by(|a, b| {
            b.score.partial_cmp(&a.score).unwrap_or(std::cmp::Ordering::Equal)
        });
    }

    /// Топ N результатов
    pub fn top(&self, n: usize) -> &[OptimizationResult] {
        &self.results[..n.min(self.results.len())]
    }

    /// Лучший результат
    pub fn best(&self) -> Option<&OptimizationResult> {
        self.results.first()
    }

    /// Всего прогонов
    pub fn len(&self) -> usize {
        self.results.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{BacktestMetrics, GridBotConfig, GridDirection};

    fn make_metrics(ret: f64, sharpe: f64, dd: f64) -> BacktestMetrics {
        BacktestMetrics {
            total_return_pct: ret,
            sharpe_ratio: sharpe,
            max_drawdown_pct: dd,
            max_dd_duration_ms: 0,
            total_realized_pnl: 0.0,
            total_commission: 0.0,
            total_funding: 0.0,
            sortino_ratio: 0.0,
            total_trades: 10,
            winning_trades: 7,
            losing_trades: 3,
            win_rate_pct: 70.0,
            profit_factor: 2.0,
            avg_win_usdt: 50.0,
            avg_loss_usdt: 20.0,
            avg_trade_duration_min: 0.0,
            max_trade_duration_min: 0.0,
            start_time: 0,
            end_time: 1000,
            initial_balance: 1000.0,
            final_equity: 1000.0 + ret * 10.0,
        }
    }

    fn default_config() -> GridBotConfig {
        GridBotConfig {
            direction: GridDirection::Long,
            base_order_pct: 2.0,
            take_profit_pct: 1.0,
            max_so: 10,
            so_step_pct: 1.0,
            so_volume_scale: 1.3,
            so_step_scale: 1.1,
        }
    }

    #[test]
    fn test_sort_by_sharpe() {
        let mut table = OptimizationTable::new(OptimizationTarget::MaxSharpe);
        table.push(OptimizedConfig::GridBot(default_config()), make_metrics(10.0, 1.5, 5.0));
        table.push(OptimizedConfig::GridBot(default_config()), make_metrics(20.0, 0.8, 10.0));
        table.push(OptimizedConfig::GridBot(default_config()), make_metrics(15.0, 2.1, 7.0));
        table.sort();

        // Лучший Sharpe = 2.1
        assert!((table.best().unwrap().score - 2.1).abs() < 0.01);
    }

    fn make_metrics_full(ret: f64, pf: f64, dd: f64) -> BacktestMetrics {
        let mut m = make_metrics(ret, 1.0, dd);
        m.profit_factor = pf;
        m
    }

    fn quality_for(points: &[(f64, f64, f64)]) -> Vec<f64> {
        let mut table = OptimizationTable::new(OptimizationTarget::MaxReturn);
        for &(ret, pf, dd) in points {
            table.push(OptimizedConfig::GridBot(default_config()), make_metrics_full(ret, pf, dd));
        }
        table.compute_quality_scores();
        table.results.iter().map(|r| r.quality_score).collect()
    }

    /// Пример из ТЗ: максимум PnL (B) НЕ обязан быть первым из-за DD 65%.
    /// Меньший DD и больший PF должны повышать QS.
    #[test]
    fn test_quality_score_example() {
        // A: 700% / 20% / 2.5   B: 750% / 65% / 2.1   C: 450% / 12% / 3.0   D: 300% / 8% / 2.0
        let qs = quality_for(&[(700.0, 2.5, 20.0), (750.0, 2.1, 65.0), (450.0, 3.0, 12.0), (300.0, 2.0, 8.0)]);
        let (a, b, c, d) = (qs[0], qs[1], qs[2], qs[3]);

        // Максимальный PnL не сортирует по себе: A лучше B (лучше PF и DD)
        assert!(a > b, "A ({a}) должен опережать B ({b})");
        // Лучший из набора по балансу — A (не B с максимальным PnL)
        assert!(a >= c && a >= d);
        // Меньший DD и больший PF повышают QS: C > D при том же порядке PnL
        assert!(c > d, "C ({c}) должен опережать D ({d})");
        // Все score конечны и в диапазоне 0..100
        for v in &qs {
            assert!(v.is_finite() && (0.0..=100.0).contains(v));
        }
    }

    #[test]
    fn test_quality_score_sub_scores() {
        let mut table = OptimizationTable::new(OptimizationTarget::MaxReturn);
        table.push(OptimizedConfig::GridBot(default_config()), make_metrics_full(100.0, 3.0, 10.0));
        table.push(OptimizedConfig::GridBot(default_config()), make_metrics_full(200.0, 2.0, 30.0));
        table.compute_quality_scores();
        let (r1, r2) = (&table.results[0], &table.results[1]);

        assert!((r1.pnl_score - 0.0).abs() < 1e-9, "худший PnL -> ~0");
        assert!((r2.pnl_score - 100.0).abs() < 1e-9, "лучший PnL -> ~100");
        assert!(r1.pf_score > r2.pf_score, "PF 3 => score выше PF 2");
        assert!(r1.dd_score > r2.dd_score, "DD 10% => score выше DD 30%");

        let expected_q1 = 0.45 * r1.pnl_score + 0.30 * r1.pf_score + 0.25 * r1.dd_score;
        assert!((r1.quality_score - expected_q1).abs() < 1e-9, "QS = взвешенная сумма");
        assert!(r1.pnl_score.abs() < 1e-9 && (r2.pnl_score - 100.0).abs() < 1e-9, "percentile-комплементарность PnL");
    }

    #[test]
    fn test_pf_score_piecewise() {
        // Карта: PF < 1 — очень низкий, 1.2 низкий, 1.5 средний, 2 хороший, 3 очень хороший, насыщение на 10+.
        assert!(pf_score(0.8) < pf_score(1.0));
        assert!(pf_score(1.0) < pf_score(1.2));
        assert!(pf_score(1.2) < pf_score(1.5));
        assert!(pf_score(1.5) < pf_score(2.0));
        assert!(pf_score(2.0) < pf_score(3.0));
        assert!(pf_score(3.0) < pf_score(5.0));
        // PF 30-50 не даёт огромного преимущества над PF 5-10: рост ограничен.
        assert!(pf_score(30.0) - pf_score(5.0) < 10.0);
        assert!((pf_score(10.0) - pf_score(50.0)).abs() < 1e-9);
        assert!((pf_score(f64::INFINITY) - 99.0).abs() < 1e-9, "Inf PF -> насыщение 99");
        assert_eq!(pf_score(f64::NAN), 0.0);
    }

    #[test]
    fn test_dd_score_piecewise() {
        // Плато сверху: DD 1% НЕ «намного лучше» DD 8%.
        assert!(dd_score(1.0) - dd_score(8.0) < 5.0, "DD 1% vs 8% — близкие score");
        assert!(dd_score(5.0) > dd_score(25.0));
        assert!(dd_score(25.0) > dd_score(35.0));
        assert!(dd_score(35.0) > dd_score(45.0));
        assert!(dd_score(45.0) > dd_score(55.0));
        assert!(dd_score(55.0) > dd_score(70.0));
        assert_eq!(dd_score(200.0), 0.0, "большой DD -> 0");
        assert_eq!(dd_score(f64::NAN), 0.0);
        assert_eq!(dd_score(f64::INFINITY), 0.0);
        assert_eq!(dd_score(-5.0), dd_score(0.0), "отрицательный DD трактуется как 0%");
    }

    #[test]
    fn test_quality_score_edge_cases() {
        // Всё одинаково: score не NaN, все равны; PnL-перцентиль — середина шкалы (50).
        let qs = quality_for(&[(10.0, 2.0, 20.0), (10.0, 2.0, 20.0), (10.0, 2.0, 20.0)]);
        assert!(qs.iter().all(|v| v.is_finite()));
        assert!((qs[0] - qs[1]).abs() < 1e-9 && (qs[1] - qs[2]).abs() < 1e-9);
        let mut table = OptimizationTable::new(OptimizationTarget::MaxReturn);
        for &(ret, pf, dd) in &[(10.0, 2.0, 20.0), (10.0, 2.0, 20.0), (10.0, 2.0, 20.0)] {
            table.push(OptimizedConfig::GridBot(default_config()), make_metrics_full(ret, pf, dd));
        }
        table.compute_quality_scores();
        for r in &table.results {
            assert!((r.pnl_score - 50.0).abs() < 1e-9, "одинаковые PnL -> середина шкалы");
        }

        // Один результат: QS конечен.
        let qs1 = quality_for(&[(42.0, 2.0, 15.0)]);
        assert!(qs1[0].is_finite() && (0.0..=100.0).contains(&qs1[0]));

        // PnL NaN/Inf/отрицательный, PF Inf/NaN, DD 0/NaN: QS конечный, не NaN.
        let mut m = make_metrics_full(f64::NAN, f64::INFINITY, 0.0);
        let mut table = OptimizationTable::new(OptimizationTarget::MaxReturn);
        table.push(OptimizedConfig::GridBot(default_config()), m);
        m = make_metrics_full(f64::INFINITY, f64::NAN, f64::NAN);
        table.push(OptimizedConfig::GridBot(default_config()), m);
        m = make_metrics_full(100.0, 2.5, 5.0);
        table.push(OptimizedConfig::GridBot(default_config()), m);
        m = make_metrics_full(-50.0, 30.0, 0.0);
        table.push(OptimizedConfig::GridBot(default_config()), m);
        table.compute_quality_scores();

        for r in &table.results {
            assert!(r.quality_score.is_finite(), "QS не должен быть NaN/Inf");
            assert!((0.0..=100.0).contains(&r.quality_score));
            assert!(r.pnl_score.is_finite());
            assert!(r.pf_score.is_finite());
            assert!(r.dd_score.is_finite());
        }
        // Отрицательный PnL — самый низкий percentile (0), положительный — максимум (100).
        let neg = &table.results[3];
        assert_eq!(neg.pnl_score, 0.0);
        assert!((table.results[2].pnl_score - 100.0).abs() < 1e-9);
        // PnL NaN/Inf не участвуют в ранжировании и получают 0.
        assert_eq!(table.results[0].pnl_score, 0.0);
        assert_eq!(table.results[1].pnl_score, 0.0);
        // PF 30 насыщен; DD 0 — высокий score.
        assert!((neg.pf_score - pf_score(30.0)).abs() < 1e-9);
        assert!((neg.dd_score - dd_score(0.0)).abs() < 1e-9);

        // Пустой набор — не паникует.
        let mut empty = OptimizationTable::new(OptimizationTarget::MaxReturn);
        empty.compute_quality_scores();
        assert_eq!(empty.len(), 0);
    }
}
