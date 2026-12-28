/// Управление светлой/тёмной темой приложения.
///
/// Тема хранится как атрибут `data-theme` на <html>:
///   - светлая  -> без атрибута (значения по умолчанию в :root)
///   - тёмная   -> data-theme="dark"  (override в :root[data-theme="dark"])
/// Выбор пользователя сохраняется в localStorage. При смене темы
/// рассылается событие `themechange` на document, чтобы графики
/// (Lightweight Charts) могли пересчитать свои JS-опции из CSS-переменных.
///
/// ВАЖНО: начальная тема применяется на уровне модуля (при его импорте,
/// ДО mount приложения), чтобы графики при первом рендаре прочитали
/// правильные CSS-переменные через getComputedStyle. Диспатч `themechange`
/// при начальной загрузке НЕ шлём — слушатели (графики) ещё не готовы к
/// chart.applyOptions, и синхронный вызов из onMount прервал бы инициализацию
/// (загрузку истории и т.д.). Диспатч нужен только при ручном переключении.

export type ThemeName = 'light' | 'dark'

const THEME_KEY = 'backtester.theme'

const DARK_ATTR = 'dark'

/// Прочитать сохранённую тему (по умолчанию светлая).
export function getStoredTheme(): ThemeName {
  try {
    return localStorage.getItem(THEME_KEY) === 'dark' ? 'dark' : 'light'
  } catch {
    return 'light'
  }
}

/// Только применить атрибут + сохранить выбор. Без диспатча события.
/// Используется при начальной загрузке (до готовности слушателей).
function setThemeAttr(theme: ThemeName): void {
  const root = document.documentElement
  if (theme === 'dark') {
    root.setAttribute('data-theme', DARK_ATTR)
  } else {
    root.removeAttribute('data-theme')
  }
  try {
    localStorage.setItem(THEME_KEY, theme)
  } catch {
    /* localStorage может быть недоступен (private mode) — не критично */
  }
}

/// Применить тему к <html> и разослать событие `themechange`.
/// Используется при ручном переключении (графики уже готовы).
export function applyTheme(theme: ThemeName): void {
  setThemeAttr(theme)
  document.dispatchEvent(new CustomEvent<ThemeName>('themechange', { detail: theme }))
}

/// Переключить на противоположную тему, вернуть новую.
export function toggleTheme(current: ThemeName): ThemeName {
  const next: ThemeName = current === 'dark' ? 'light' : 'dark'
  applyTheme(next)
  return next
}

/// Прочитать CSS-переменную из :root с учётом активной темы.
export function cssVar(name: string): string {
  return getComputedStyle(document.documentElement).getPropertyValue(name).trim()
}

// Применяем сохранённую тему сразу при загрузке модуля (до mount),
// чтобы графики прочитали правильные CSS-переменные при первом рендере.
setThemeAttr(getStoredTheme())
