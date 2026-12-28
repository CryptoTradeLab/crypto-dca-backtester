//! # replay.rs — воспроизведение прогона из EventStore
//!
//! Загружает JSONL-файл и воспроизводит события в хронологическом порядке.
//! Используется для:
//! - Пошагового дебага через ИИ-агента
//! - Поиска причины просадки: "покажи все события между ts_from и ts_to"
//! - ExchangeValidation: сравнение с реальными данными биржи

use std::io::{BufRead, BufReader};
use std::fs::File;
use std::path::Path;

use crate::event_store::types::Event;
use crate::types::BacktesterError;

pub struct EventReplay {
    events: Vec<Event>,
    cursor: usize,
}

impl EventReplay {
    /// Загрузить журнал событий из файла
    pub fn load(path: impl AsRef<Path>) -> Result<Self, BacktesterError> {
        let file = File::open(path.as_ref())
            .map_err(BacktesterError::IoError)?;

        let reader = BufReader::new(file);
        let mut events = Vec::new();

        for (line_num, line) in reader.lines().enumerate() {
            let line = line.map_err(BacktesterError::IoError)?;
            if line.trim().is_empty() {
                continue;
            }

            let event: Event = serde_json::from_str(&line).map_err(|e| {
                BacktesterError::DataLoadError(
                    format!("Строка {}: {}", line_num + 1, e)
                )
            })?;

            events.push(event);
        }

        // Гарантируем хронологический порядок
        events.sort_by_key(|e| e.timestamp());

        tracing::info!("EventReplay: загружено {} событий", events.len());

        Ok(EventReplay { events, cursor: 0 })
    }

    /// Следующее событие (None = конец журнала)
    pub fn next(&mut self) -> Option<&Event> {
        let event = self.events.get(self.cursor)?;
        self.cursor += 1;
        Some(event)
    }

    /// Все события в диапазоне времени [from_ts, to_ts]
    pub fn range(&self, from_ts: i64, to_ts: i64) -> Vec<&Event> {
        self.events
            .iter()
            .filter(|e| {
                let ts = e.timestamp();
                ts >= from_ts && ts <= to_ts
            })
            .collect()
    }

    /// Только исполненные ордера
    pub fn fills(&self) -> Vec<&Event> {
        self.events
            .iter()
            .filter(|e| matches!(e, Event::OrderFilled { .. }))
            .collect()
    }

    /// Снапшоты портфеля (для быстрой перемотки UI)
    pub fn snapshots(&self) -> Vec<&Event> {
        self.events
            .iter()
            .filter(|e| matches!(e, Event::PortfolioSnapshot { .. }))
            .collect()
    }

    /// Найти снапшот ближайший к timestamp (для перемотки)
    pub fn nearest_snapshot(&self, ts: i64) -> Option<&Event> {
        self.events
            .iter()
            .filter(|e| matches!(e, Event::PortfolioSnapshot { .. }))
            .filter(|e| e.timestamp() <= ts)
            .last()
    }

    /// Количество событий
    pub fn len(&self) -> usize {
        self.events.len()
    }

    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
    }

    /// Сбросить курсор на начало
    pub fn reset(&mut self) {
        self.cursor = 0;
    }

    /// Краткая сводка по прогону для дебага
    pub fn summary(&self) -> ReplaySummary {
        let mut fills = 0usize;
        let mut cancelled = 0usize;
        let mut candles = 0usize;

        for event in &self.events {
            match event {
                Event::OrderFilled { .. }    => fills += 1,
                Event::OrderCancelled { .. } => cancelled += 1,
                Event::MarketPrice { .. }    => candles += 1,
                _ => {}
            }
        }

        ReplaySummary {
            total_events: self.events.len(),
            candles,
            fills,
            cancelled,
            start_ts: self.events.first().map(|e| e.timestamp()),
            end_ts:   self.events.last().map(|e| e.timestamp()),
        }
    }
}

/// Краткая сводка по прогону
#[derive(Debug)]
pub struct ReplaySummary {
    pub total_events: usize,
    pub candles:      usize,
    pub fills:        usize,
    pub cancelled:    usize,
    pub start_ts:     Option<i64>,
    pub end_ts:       Option<i64>,
}
