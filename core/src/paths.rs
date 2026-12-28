//! # paths — портативные пути приложения
//!
//! Всё, что приложение пишет на диск, хранится рядом с исполняемым файлом:
//! `<папка exe>\data`. Никаких домашних каталогов и скрытых папок в профиле
//! пользователя: папку с exe можно переносить куда угодно (флешка, архив).

use std::path::PathBuf;

/// Корень приложения — папка, где лежит исполняемый файл.
///
/// Если путь к exe получить не удалось (например, в тестах), берём текущую
/// рабочую папку.
pub fn app_root() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.to_path_buf()))
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Папка пользовательских данных: `<папка exe>\data`.
pub fn data_dir() -> PathBuf {
    app_root().join("data")
}

/// Создать папку данных (и родителей), если её нет.
pub fn ensure_data_dir() -> std::io::Result<PathBuf> {
    let dir = data_dir();
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

/// Файл настроек приложения: `<папка exe>\data\config.json`.
pub fn config_path() -> PathBuf {
    data_dir().join("config.json")
}

/// Папка журналов прогонов: `<папка exe>\data\runs`.
pub fn runs_dir() -> PathBuf {
    data_dir().join("runs")
}

/// Папка истории ставок финансирования: `<папка exe>\data\funding`.
pub fn funding_dir() -> PathBuf {
    data_dir().join("funding")
}

/// Папка экспорта CSV и конфигов: `<папка exe>\data\exports`.
pub fn exports_dir() -> PathBuf {
    data_dir().join("exports")
}

/// Файл локальной базы истории оптимизаций: `<папка exe>\data\history.db`.
pub fn history_db_path() -> PathBuf {
    data_dir().join("history.db")
}
