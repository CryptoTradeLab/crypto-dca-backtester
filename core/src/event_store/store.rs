//! # store.rs — запись событий прогона в файл
//!
//! Формат: JSONL (один JSON-объект на строку) — проще Parquet для MVP Этапа 2,
//! читается любым инструментом, легко парсится при replay.
//!
//! Файл: `data/runs/{run_id}.jsonl` рядом с exe
//! Буферизация: flush каждые 1000 событий или при явном вызове flush().

use std::fs::{File, OpenOptions};
use std::io::{BufWriter, Write};
use std::path::PathBuf;

use crate::event_store::types::Event;
use crate::types::BacktesterError;

pub struct EventStore {
    writer: BufWriter<File>,
    event_count: usize,
    /// Путь к файлу (для логов)
    path: PathBuf,
    /// Буферизировать N событий перед flush
    flush_every: usize,
}

impl EventStore {
    /// Создать новый EventStore для прогона
    ///
    /// `run_id` — уникальный идентификатор прогона (например timestamp запуска)
    pub fn new(run_id: &str) -> Result<Self, BacktesterError> {
        let dir = Self::runs_dir();
        std::fs::create_dir_all(&dir).map_err(BacktesterError::IoError)?;

        let path = dir.join(format!("{}.jsonl", run_id));
        let file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(&path)
            .map_err(BacktesterError::IoError)?;

        tracing::info!("EventStore: запись в {}", path.display());

        Ok(EventStore {
            writer: BufWriter::with_capacity(64 * 1024, file), // 64KB буфер
            event_count: 0,
            path,
            flush_every: 1000,
        })
    }

    /// Записать событие
    pub fn append(&mut self, event: Event) -> Result<(), BacktesterError> {
        let json = serde_json::to_string(&event)
            .map_err(|e| BacktesterError::DataLoadError(e.to_string()))?;

        writeln!(self.writer, "{}", json)
            .map_err(BacktesterError::IoError)?;

        self.event_count += 1;

        // Автоматический flush каждые N событий
        if self.event_count % self.flush_every == 0 {
            self.flush()?;
        }

        Ok(())
    }

    /// Принудительный сброс буфера на диск
    pub fn flush(&mut self) -> Result<(), BacktesterError> {
        self.writer.flush().map_err(BacktesterError::IoError)
    }

    /// Количество записанных событий
    pub fn event_count(&self) -> usize {
        self.event_count
    }

    /// Путь к файлу журнала
    pub fn path(&self) -> &PathBuf {
        &self.path
    }

    /// Директория для хранения прогонов: `data/runs` рядом с exe.
    pub fn runs_dir() -> PathBuf {
        crate::paths::runs_dir()
    }

    /// Список всех сохранённых прогонов
    pub fn list_runs() -> Vec<String> {
        let dir = Self::runs_dir();
        std::fs::read_dir(&dir)
            .map(|entries| {
                entries
                    .filter_map(|e| e.ok())
                    .filter_map(|e| {
                        let name = e.file_name().into_string().ok()?;
                        name.strip_suffix(".jsonl").map(|s| s.to_string())
                    })
                    .collect()
            })
            .unwrap_or_default()
    }
}

impl Drop for EventStore {
    /// Гарантируем flush при уничтожении объекта
    fn drop(&mut self) {
        let _ = self.writer.flush();
        tracing::info!(
            "EventStore: закрыт, записано {} событий → {}",
            self.event_count,
            self.path.display()
        );
    }
}
