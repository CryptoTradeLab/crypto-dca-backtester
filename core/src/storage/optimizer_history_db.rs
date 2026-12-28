//! # optimizer_history_db — SQLite история прогонов оптимизатора

use crate::types::{BacktesterError, Result};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};

/// Запись истории оптимизации для IPC.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OptimizerHistoryRecord {
    pub id: String,
    pub run_at: i64,
    pub symbol: String,
    pub start_time: i64,
    pub end_time: i64,
    pub total_combinations: usize,
    pub table_count: usize,
    pub total_runs: usize,
    pub elapsed_ms: u64,
    pub cancelled: bool,
    pub saved_full_result: bool,
    pub config_json: String,
    pub result_json: String,
}

/// Аргументы сохранения записи истории оптимизации.
#[derive(Debug, Clone)]
pub struct SaveOptimizerHistoryInput {
    pub id: String,
    pub run_at: i64,
    pub symbol: String,
    pub start_time: i64,
    pub end_time: i64,
    pub total_combinations: usize,
    pub table_count: usize,
    pub total_runs: usize,
    pub elapsed_ms: u64,
    pub cancelled: bool,
    pub saved_full_result: bool,
    pub config_json: String,
    pub result_json: String,
}

/// Открыть локальную БД приложения (`data/history.db`) и инициализировать
/// таблицу истории оптимизатора.
pub fn open() -> Result<Connection> {
    let path = crate::paths::history_db_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| BacktesterError::DataLoadError(format!("data dir: {e}")))?;
    }
    let conn = Connection::open(&path)
        .map_err(|e| BacktesterError::DataLoadError(format!("SQLite history open: {e}")))?;
    init_schema(&conn)?;
    Ok(conn)
}

/// Получить историю оптимизаций, новые записи первыми.
pub fn list(conn: &Connection) -> Result<Vec<OptimizerHistoryRecord>> {
    init_schema(conn)?;
    let mut stmt = conn
        .prepare(
            "SELECT id, run_at, symbol, start_time, end_time,
                    total_combinations, table_count, total_runs, elapsed_ms,
                    cancelled, saved_full_result, config_json, result_json
             FROM optimizer_history
             ORDER BY run_at DESC, id DESC",
        )
        .map_err(sqlite_err)?;
    let rows = stmt
        .query_map([], |row| {
            Ok(OptimizerHistoryRecord {
                id: row.get(0)?,
                run_at: row.get(1)?,
                symbol: row.get(2)?,
                start_time: row.get(3)?,
                end_time: row.get(4)?,
                total_combinations: row.get::<_, i64>(5)? as usize,
                table_count: row.get::<_, i64>(6)? as usize,
                total_runs: row.get::<_, i64>(7)? as usize,
                elapsed_ms: row.get::<_, i64>(8)? as u64,
                cancelled: row.get::<_, i64>(9)? != 0,
                saved_full_result: row.get::<_, i64>(10)? != 0,
                config_json: row.get(11)?,
                result_json: row.get(12)?,
            })
        })
        .map_err(sqlite_err)?;
    rows.collect::<std::result::Result<Vec<_>, _>>()
        .map_err(sqlite_err)
}

/// Сохранить запись истории оптимизации.
pub fn save(conn: &Connection, input: &SaveOptimizerHistoryInput) -> Result<()> {
    init_schema(conn)?;
    conn.execute(
        "INSERT OR REPLACE INTO optimizer_history
         (id, run_at, symbol, start_time, end_time, total_combinations,
          table_count, total_runs, elapsed_ms, cancelled, saved_full_result,
          config_json, result_json)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
        params![
            &input.id,
            input.run_at,
            &input.symbol,
            input.start_time,
            input.end_time,
            input.total_combinations as i64,
            input.table_count as i64,
            input.total_runs as i64,
            input.elapsed_ms as i64,
            if input.cancelled { 1 } else { 0 },
            if input.saved_full_result { 1 } else { 0 },
            &input.config_json,
            &input.result_json,
        ],
    )
    .map_err(sqlite_err)?;
    Ok(())
}

/// Удалить запись истории по ID.
pub fn delete(conn: &Connection, id: &str) -> Result<()> {
    init_schema(conn)?;
    conn.execute("DELETE FROM optimizer_history WHERE id = ?1", [id])
        .map_err(sqlite_err)?;
    Ok(())
}

fn init_schema(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS optimizer_history (
            id                 TEXT PRIMARY KEY,
            run_at             INTEGER NOT NULL,
            symbol             TEXT NOT NULL,
            start_time         INTEGER NOT NULL,
            end_time           INTEGER NOT NULL,
            total_combinations INTEGER NOT NULL,
            table_count        INTEGER NOT NULL,
            total_runs         INTEGER NOT NULL,
            elapsed_ms         INTEGER NOT NULL,
            cancelled          INTEGER NOT NULL DEFAULT 0,
            saved_full_result  INTEGER NOT NULL DEFAULT 0,
            config_json        TEXT NOT NULL,
            result_json        TEXT NOT NULL
        );
        ",
    )
    .map_err(sqlite_err)?;
    Ok(())
}

fn sqlite_err(e: rusqlite::Error) -> BacktesterError {
    BacktesterError::DataLoadError(format!("SQLite optimizer history error: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_input(id: &str, run_at: i64) -> SaveOptimizerHistoryInput {
        SaveOptimizerHistoryInput {
            id: id.to_string(),
            run_at,
            symbol: "BTCUSDT".to_string(),
            start_time: 1_700_000_000_000,
            end_time: 1_700_086_400_000,
            total_combinations: 10,
            table_count: 5,
            total_runs: 10,
            elapsed_ms: 100,
            cancelled: false,
            saved_full_result: false,
            config_json: r#"{"symbol":"BTCUSDT"}"#.to_string(),
            result_json: r#"{"points":[],"best":{},"total_runs":10,"elapsed_ms":100,"cancelled":false}"#
                .to_string(),
        }
    }

    #[test]
    fn history_keeps_more_than_100_entries() {
        let conn = Connection::open_in_memory().expect("memory db");
        for i in 0..105 {
            let input = sample_input(&format!("id-{i}"), i);
            save(&conn, &input).expect("save");
        }
        let records = list(&conn).expect("list");
        assert_eq!(records.len(), 105);
    }
}
