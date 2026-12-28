//! # portfolio — управление счётом и позициями
//!
//! ## Состав
//! - `manager` — применение Fill к Account, пересчёт PnL
//! - `pnl` — расчёт unrealized/realized PnL
//! - `uta_margin` — Margin Balance, Account MMR, Available Margin (Bybit UTA)
//! - `margin_tiers` — тиры Maintenance Margin Bybit
//! - `liquidation` — движок ликвидаций UTA Cross

pub mod liquidation;
pub mod manager;
pub mod margin_tiers;
pub mod pnl;
pub mod funding_schedule;
pub mod uta_margin;

pub use liquidation::{
    check_liquidation, cross_liquidation_price, is_account_liquidated_fast, LiquidationCheck,
    LiquidationCheckMode,
};
pub use manager::PortfolioManager;
pub use margin_tiers::{MarginTier, MarginTierTable};
pub use funding_schedule::FundingSchedule;
pub use uta_margin::{uta_snapshot, UtaSnapshot};
