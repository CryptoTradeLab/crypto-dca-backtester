// chartFocus.ts — запрос на переход графика к метке времени.
//
// Используется, чтобы клик по сделке в таблице переключал приложение в режим
// Backtest и прокручивал свечной график к соответствующей свече. app.svelte
// подписан на этот стор и выполняет переключение + scroll.

import { writable } from 'svelte/store'

export interface FocusRequest {
  /** Время в секундах (UTC), к которому нужно прокрутить график. */
  tsSec: number
  /** Меняется при каждом клике, чтобы эффект срабатывал повторно. */
  nonce: number
}

export const focusRequest = writable<FocusRequest | null>(null)

/** Запросить переход графика к свече сделки. */
export function focusChartAt(tsSec: number) {
  focusRequest.set({ tsSec, nonce: Date.now() })
}
