// main.rs — точка входа Tauri-приложения
//
// Порядок инициализации:
// 1. Логгер (tracing) — первым, до всего остального
// 2. Регистрация Tauri команд
// 3. Запуск окна

// Запрещает открытие консольного окна на Windows в продакшн-сборке
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;

use backtester_core::api::{state::AppBridgeState, tauri_bridge, universe};

/// Куда писать лог: `<папка exe>\logs\backtester.log`.
fn log_file_path() -> PathBuf {
    let root = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.to_path_buf()))
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."));
    root.join("logs").join("backtester.log")
}

/// Писатель лога: файл (и консоль в dev-сборке).
struct TeeWriter {
    file: std::fs::File,
}

impl Write for TeeWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        #[cfg(debug_assertions)]
        {
            let _ = std::io::stdout().write_all(buf);
        }
        self.file.write_all(buf)?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        #[cfg(debug_assertions)]
        {
            let _ = std::io::stdout().flush();
        }
        self.file.flush()
    }
}

/// Фабрика писателей для tracing-subscriber.
#[derive(Clone)]
struct LogWriter {
    file: Arc<std::fs::File>,
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for LogWriter {
    type Writer = TeeWriter;

    fn make_writer(&'a self) -> Self::Writer {
        TeeWriter {
            file: self.file.try_clone().expect("log file handle"),
        }
    }
}

fn main() {
    // ── Логгер ────────────────────────────────────────────────────────────
    // Формат: [время] УРОВЕНЬ модуль: сообщение
    // Уровни: backtester_core=debug (всё из ядра), warn (остальное)
    // Переопределить через переменную окружения: RUST_LOG=debug cargo tauri dev
    // Лог пишется в файл logs/backtester.log рядом с exe (папка создаётся),
    // в dev-сборке дополнительно дублируется в консоль.
    let log_path = log_file_path();
    let _ = std::fs::create_dir_all(log_path.parent().unwrap_or(std::path::Path::new(".")));
    // Не даём файлу расти бесконечно: при >10 МБ старый уходит в .old.
    if std::fs::metadata(&log_path).map(|m| m.len() > 10 * 1024 * 1024).unwrap_or(false) {
        let _ = std::fs::rename(&log_path, log_path.with_extension("old.log"));
    }
    let log_file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)
        .ok();

    let filter = std::env::var("RUST_LOG")
        .unwrap_or_else(|_| "backtester_core=debug,warn".to_string());
    let builder = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(true)
        .with_thread_ids(false)
        .with_file(false)
        .with_line_number(false)
        .with_ansi(log_file.is_none());
    match log_file {
        Some(file) => {
            let writer = LogWriter { file: Arc::new(file) };
            builder.with_writer(writer).init();
        }
        None => builder.init(),
    }

    tracing::info!("Бэктестер запускается... (log: {})", log_path.display());

    // ── Tauri ─────────────────────────────────────────────────────────────
    tauri::Builder::default()
        .manage(AppBridgeState::new())
        .invoke_handler(tauri::generate_handler![
            tauri_bridge::get_symbols,
            tauri_bridge::get_instrument_info,
            tauri_bridge::get_candles,
            tauri_bridge::run_backtest,
            tauri_bridge::run_optimizer,
            universe::get_universe,
            universe::run_optimizer_universe,
            tauri_bridge::stop_optimizer,
            tauri_bridge::list_optimization_history,
            tauri_bridge::save_optimization_history,
            tauri_bridge::delete_optimization_history,
            tauri_bridge::export_fills_csv,
            tauri_bridge::export_live_config,
            tauri_bridge::get_ticker_statuses,
            tauri_bridge::get_symbol_status,
            tauri_bridge::download_symbol,
            tauri_bridge::get_price_path_pct,
            tauri_bridge::save_price_path_pct,
            tauri_bridge::get_ticker_blacklist,
            tauri_bridge::add_ticker_blacklist,
            tauri_bridge::remove_ticker_blacklist,
        ])
        .run(tauri::generate_context!())
        .expect("Ошибка запуска Tauri");
}
