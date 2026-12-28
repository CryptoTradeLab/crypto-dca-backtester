//! # funding_schedule.rs — ставки funding rate Bybit (Этап 2)
//!
//! Загружает исторические ставки из `data/funding/{symbol}.parquet` рядом с exe
//! и применяет их к открытым позициям каждые 8 часов (480 свечей M1).

use std::path::PathBuf;

use crate::portfolio::PortfolioManager;
use crate::types::{BacktesterError, MarketPrice, Result, Side};

/// Расписание funding rate для одного символа
pub struct FundingSchedule {
    /// Пары (timestamp ms, ставка в долях, например 0.0001 = 0.01%)
    rates: Vec<(i64, f64)>,
}

impl FundingSchedule {
    /// Загрузить ставки из `data/funding/{symbol}.parquet`.
    ///
    /// Если файл отсутствует — возвращает пустое расписание (funding = 0).
    pub fn load(symbol: &str) -> Result<Self> {
        Self::load_for_exchange(crate::data::Exchange::Bybit, symbol)
    }

    pub fn load_for_exchange(exchange: crate::data::Exchange, symbol: &str) -> Result<Self> {
        let path = match exchange {
            crate::data::Exchange::Bybit => Self::funding_path(symbol),
            crate::data::Exchange::Binance => exchange.data_dir().with_file_name("funding_binance").join(format!("{symbol}.parquet")),
        };
        if !path.exists() {
            tracing::debug!("FundingSchedule: файл не найден, funding отключён — {}", path.display());
            return Ok(FundingSchedule { rates: Vec::new() });
        }

        let rates = Self::load_parquet(&path)?;
        tracing::info!("FundingSchedule: загружено {} ставок для {}", rates.len(), symbol);
        Ok(FundingSchedule { rates })
    }

    /// Создать расписание из готовых пар (для тестов).
    pub fn from_rates(rates: Vec<(i64, f64)>) -> Self {
        let mut rates = rates;
        rates.sort_by_key(|(ts, _)| *ts);
        FundingSchedule { rates }
    }

    /// Применить funding к открытой позиции по символу.
    ///
    /// Long платит при положительной ставке, Short получает.
    /// Возвращает сумму изменения баланса (отрицательная = списание).
    pub fn apply_funding(
        &self,
        portfolio: &mut PortfolioManager,
        mp: &MarketPrice,
    ) -> f64 {
        let rate = self.rate_at(mp.timestamp);
        if rate.abs() < 1e-12 {
            return 0.0;
        }

        let pos = match portfolio.account.positions.get(&mp.symbol) {
            Some(p) if !p.is_empty() => p.clone(),
            _ => return 0.0,
        };

        let notional = pos.size * mp.candle.close;
        let payment = notional * rate;

        let delta = match pos.side {
            Side::Buy => -payment,
            Side::Sell => payment,
        };

        portfolio.account.balance += delta;
        delta
    }

    /// Ставка funding, действующая на timestamp (ближайшая ≤ ts).
    pub fn rate_at(&self, timestamp: i64) -> f64 {
        if self.rates.is_empty() {
            return 0.0;
        }

        let idx = self.rates.partition_point(|(ts, _)| *ts <= timestamp);
        if idx == 0 {
            return 0.0;
        }
        self.rates[idx - 1].1
    }

    /// Путь к файлу funding rate: `data/funding/{symbol}.parquet` рядом с exe.
    fn funding_path(symbol: &str) -> PathBuf {
        crate::paths::funding_dir().join(format!("{}.parquet", symbol))
    }

    /// Прочитать Parquet: столбцы timestamp (INT64), rate (DOUBLE).
    fn load_parquet(path: &std::path::Path) -> Result<Vec<(i64, f64)>> {
        use parquet::file::reader::{FileReader, SerializedFileReader};
        use parquet::record::RowAccessor;
        use std::fs::File;

        let file = File::open(path).map_err(BacktesterError::IoError)?;
        let reader = SerializedFileReader::new(file)
            .map_err(|e| BacktesterError::DataLoadError(e.to_string()))?;

        let mut rates = Vec::new();
        for row in reader
            .get_row_iter(None)
            .map_err(|e| BacktesterError::DataLoadError(e.to_string()))?
        {
            let row = row.map_err(|e| BacktesterError::DataLoadError(e.to_string()))?;
            rates.push((
                row.get_long(0)
                    .map_err(|e| BacktesterError::DataLoadError(e.to_string()))?,
                row.get_double(1)
                    .map_err(|e| BacktesterError::DataLoadError(e.to_string()))?,
            ));
        }

        rates.sort_by_key(|(ts, _)| *ts);
        Ok(rates)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{Candle, Fill, Side};

    fn make_mp(ts: i64, price: f64) -> MarketPrice {
        MarketPrice {
            timestamp: ts,
            symbol: "BTCUSDT".into(),
            candle: Candle {
                symbol: "BTCUSDT".into(),
                open_time: ts,
                open: price,
                high: price,
                low: price,
                close: price,
                volume: 1.0,
            },
        }
    }

    #[test]
    fn test_rate_at_nearest() {
        let schedule = FundingSchedule::from_rates(vec![
            (0, 0.0001),
            (480 * 60_000, 0.0002),
        ]);
        assert!((schedule.rate_at(0) - 0.0001).abs() < 1e-9);
        assert!((schedule.rate_at(480 * 60_000) - 0.0002).abs() < 1e-9);
        assert!((schedule.rate_at(100_000) - 0.0001).abs() < 1e-9);
    }

    #[test]
    fn test_apply_funding_long_pays() {
        let schedule = FundingSchedule::from_rates(vec![(0, 0.001)]);
        let mut pm = PortfolioManager::new(1_000.0, 10.0);

        let fill = Fill {
            order_id: uuid::Uuid::new_v4(),
            symbol: "BTCUSDT".into(),
            side: Side::Buy,
            fill_price: 50_000.0,
            quantity: 0.01,
            commission: 0.0,
            filled_at: 0,
            label: None,
        };
        pm.apply_fill(&fill).unwrap();

        let balance_before = pm.account.balance;
        let delta = schedule.apply_funding(&mut pm, &make_mp(480 * 60_000, 50_000.0));

        // 0.01 * 50000 * 0.001 = 0.5 USDT списание
        assert!((delta + 0.5).abs() < 0.01);
        assert!((pm.account.balance - (balance_before - 0.5)).abs() < 0.01);
    }

    #[test]
    fn test_apply_funding_no_position() {
        let schedule = FundingSchedule::from_rates(vec![(0, 0.001)]);
        let mut pm = PortfolioManager::new(1_000.0, 10.0);
        let delta = schedule.apply_funding(&mut pm, &make_mp(0, 50_000.0));
        assert_eq!(delta, 0.0);
    }
}
