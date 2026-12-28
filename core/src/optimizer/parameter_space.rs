//! # parameter_space.rs — пространство параметров для оптимизатора
//!
//! Определяет сетку значений для перебора.
//! Поддерживает линейный и логарифмический шаг.

use crate::types::GridBotConfig;

/// Диапазон одного параметра
#[derive(Debug, Clone)]
pub struct ParameterRange {
    pub name: String,
    pub values: Vec<f64>,
}

impl ParameterRange {
    /// Линейный диапазон: [start, start+step, start+2*step, ..., end]
    pub fn linear(name: &str, start: f64, end: f64, step: f64) -> Self {
        let step = step.abs();
        if step <= 0.0 || !start.is_finite() || !end.is_finite() {
            return ParameterRange { name: name.to_string(), values: vec![] };
        }
        let (lo, hi) = if start <= end { (start, end) } else { (end, start) };
        let mut values = Vec::new();
        let mut v = lo;
        while v <= hi + 1e-10 {
            values.push((v * 1000.0).round() / 1000.0);
            v += step;
        }
        ParameterRange { name: name.to_string(), values }
    }

    /// Фиксированные значения
    pub fn fixed(name: &str, values: Vec<f64>) -> Self {
        ParameterRange { name: name.to_string(), values }
    }

    /// Целые числа
    pub fn integers(name: &str, start: i64, end: i64, step: i64) -> Self {
        let step = step.unsigned_abs().max(1) as usize;
        let (lo, hi) = if start <= end { (start, end) } else { (end, start) };
        let values = (lo..=hi)
            .step_by(step)
            .map(|v| v as f64)
            .collect();
        ParameterRange { name: name.to_string(), values }
    }
}

/// Сетка параметров GridBot для оптимизации
#[derive(Debug, Clone)]
pub struct ParameterGrid {
    pub take_profit_pct:  ParameterRange,
    pub base_order_pct:   ParameterRange,
    pub max_so:           ParameterRange,
    pub so_step_pct:      ParameterRange,
    pub so_volume_scale:  ParameterRange,
    pub so_step_scale:    ParameterRange,
}

impl ParameterGrid {
    /// Создать сетку по умолчанию (разумные диапазоны для GridBot)
    pub fn default_gridbot() -> Self {
        ParameterGrid {
            take_profit_pct:  ParameterRange::linear("take_profit_pct", 0.5, 3.0, 0.5),
            base_order_pct:   ParameterRange::linear("base_order_pct",  1.0, 5.0, 1.0),
            max_so:           ParameterRange::integers("max_so",         5, 20, 5),
            so_step_pct:      ParameterRange::linear("so_step_pct",     0.5, 2.0, 0.5),
            so_volume_scale:  ParameterRange::linear("so_volume_scale", 1.0, 2.0, 0.5),
            so_step_scale:    ParameterRange::linear("so_step_scale",   1.0, 1.5, 0.1),
        }
    }

    /// Общее количество комбинаций
    pub fn total_combinations(&self) -> usize {
        self.take_profit_pct.values.len()
            * self.base_order_pct.values.len()
            * self.max_so.values.len()
            * self.so_step_pct.values.len()
            * self.so_volume_scale.values.len()
            * self.so_step_scale.values.len()
    }

    /// Итератор по всем комбинациям параметров
    pub fn iter(&self) -> impl Iterator<Item = GridBotConfig> + '_ {
        use crate::types::GridDirection;

        self.take_profit_pct.values.iter().flat_map(move |&tp| {
        self.base_order_pct.values.iter().flat_map(move |&bo| {
        self.max_so.values.iter().flat_map(move |&so| {
        self.so_step_pct.values.iter().flat_map(move |&step| {
        self.so_volume_scale.values.iter().flat_map(move |&vscale| {
        self.so_step_scale.values.iter().map(move |&sscale| {
            GridBotConfig {
                direction: GridDirection::Long,
                base_order_pct:  bo,
                take_profit_pct: tp,
                max_so:          so as usize,
                so_step_pct:     step,
                so_volume_scale: vscale,
                so_step_scale:   sscale,
            }
        })})})})})})
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_linear_range() {
        let r = ParameterRange::linear("tp", 0.5, 2.0, 0.5);
        assert_eq!(r.values, vec![0.5, 1.0, 1.5, 2.0]);
    }

    #[test]
    fn test_total_combinations() {
        // Маленькая сетка для теста
        let grid = ParameterGrid {
            take_profit_pct:  ParameterRange::fixed("tp",  vec![1.0, 2.0]),
            base_order_pct:   ParameterRange::fixed("bo",  vec![2.0]),
            max_so:           ParameterRange::fixed("so",  vec![10.0]),
            so_step_pct:      ParameterRange::fixed("sp",  vec![1.0]),
            so_volume_scale:  ParameterRange::fixed("vs",  vec![1.3]),
            so_step_scale:    ParameterRange::fixed("ss",  vec![1.1]),
        };
        assert_eq!(grid.total_combinations(), 2);
    }

    #[test]
    fn test_iter_produces_correct_count() {
        let grid = ParameterGrid {
            take_profit_pct:  ParameterRange::fixed("tp", vec![1.0, 2.0]),
            base_order_pct:   ParameterRange::fixed("bo", vec![2.0, 3.0]),
            max_so:           ParameterRange::fixed("so", vec![10.0]),
            so_step_pct:      ParameterRange::fixed("sp", vec![1.0]),
            so_volume_scale:  ParameterRange::fixed("vs", vec![1.3]),
            so_step_scale:    ParameterRange::fixed("ss", vec![1.1]),
        };
        assert_eq!(grid.iter().count(), 4); // 2 * 2 * 1 * 1 * 1 * 1
    }
}
