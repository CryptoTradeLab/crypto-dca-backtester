//! # execution — симулятор исполнения ордеров
//!
//! ## Состав (MVP)
//! - `simulator` — главный диспетчер: принимает ордера, возвращает Fill
//! - `matching` — матчинг лимитных и маркет-ордеров по свече
//! - `fees` — расчёт комиссий Bybit (maker/taker)
//!
//! ## Этап 2
//! - `stop_matching` — стоп и стоп-лимит ордера
//! - `order_book` — полноценная книга ордеров с приоритетами

pub mod fees;
pub mod matching;
pub mod simulator;

pub use simulator::ExecutionSimulator;
