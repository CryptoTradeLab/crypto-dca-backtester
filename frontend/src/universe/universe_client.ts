import { getExchange } from '../services/exchange'
// universe_client.ts — IPC для группового оптимизатора «Вселенная»

import { invoke } from '@tauri-apps/api/core'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'

import {
  stopOptimizer,
  type OptimizationPoint,
  type OptimizerConfig,
} from '../optimizer/optimizer_client'

export type UniverseMode = 'standard' | 'copy' | 'both'

export type UniversePhase = 'checking_data' | 'downloading' | 'optimizing'

export interface UniverseFilter {
  min_volume: number
  max_volume: number
  top_n: number
  mode: UniverseMode
}

export interface UniverseReject {
  symbol: string | null
  reason: string
}

/** Ликвидность тикера: место в рейтинге CoinGecko и медианный оборот Bybit за 30 дней (USDT). */
export interface SymbolMeta {
  rank: number | null
  volume: number
}

export interface UniverseResult {
  symbols: string[]
  rejected: UniverseReject[]
  meta: Record<string, SymbolMeta>
}

export interface MultiOptimizerConfig {
  symbols: string[]
  universe_run_id: string
  base: OptimizerConfig
  market_filter?: UniverseFilter
  symbol_meta?: Record<string, SymbolMeta>
}

/** «54/432K» — место в рейтинге CoinGecko / медианный суточный оборот на бирже. */
export function formatLiquidity(m?: { rank?: number | null; volume?: number | null } | null): string {
  if (!m) return ''
  const rank = m.rank != null && m.rank > 0 ? String(m.rank) : '–'
  const v = m.volume
  let vol = '–'
  if (v != null && Number.isFinite(v) && v > 0) {
    if (v >= 1e9) vol = `${+(v / 1e9).toFixed(2)}B`
    else if (v >= 1e6) vol = `${+(v / 1e6).toFixed(1)}M`
    else if (v >= 1e3) vol = `${Math.round(v / 1e3)}K`
    else vol = String(Math.round(v))
  }
  return `${rank}/${vol}`
}

export interface UniverseProgress {
  phase: UniversePhase
  symbol: string
  symbol_index: number
  symbol_total: number
  completed: number
  total: number
}

export interface UniverseSymbolDone {
  id: string
  symbol: string
  universe_run_id: string
  attempted: number
  cancelled: boolean
  elapsed_ms: number
  best_score: number
  table_top_k: OptimizationPoint[]
}

export interface SkippedSymbol {
  symbol: string
  reason: string
}

export interface UniverseDone {
  universe_run_id: string
  done: number
  skipped: SkippedSymbol[]
  cancelled: boolean
  total: number
}

export interface UniverseErrorPayload {
  symbol: string
  reason: string
}

export interface UniverseRunCallbacks {
  onProgress?: (progress: UniverseProgress) => void
  onSymbol?: (payload: UniverseSymbolDone) => void
  onError?: (payload: UniverseErrorPayload) => void
  onDone?: (payload: UniverseDone) => void
}

/** Получить список тикеров по фильтру вселенной. */
export async function getUniverse(filter: UniverseFilter): Promise<UniverseResult> {
  return invoke<UniverseResult>('get_universe', { filter, exchange: getExchange() })
}

/** Запустить групповой оптимизатор; результат через события. */
export async function runOptimizerUniverse(
  config: MultiOptimizerConfig,
  callbacks: UniverseRunCallbacks = {},
): Promise<void> {
  const unlisteners: UnlistenFn[] = []

  if (callbacks.onProgress) {
    unlisteners.push(
      await listen<UniverseProgress>('optimizer-universe-progress', (e) => {
        callbacks.onProgress?.(e.payload)
      }),
    )
  }
  if (callbacks.onSymbol) {
    unlisteners.push(
      await listen<UniverseSymbolDone>('optimizer-universe-symbol', (e) => {
        callbacks.onSymbol?.(e.payload)
      }),
    )
  }
  if (callbacks.onError) {
    unlisteners.push(
      await listen<UniverseErrorPayload>('optimizer-universe-error', (e) => {
        callbacks.onError?.(e.payload)
      }),
    )
  }
  if (callbacks.onDone) {
    unlisteners.push(
      await listen<UniverseDone>('optimizer-universe-done', (e) => {
        callbacks.onDone?.(e.payload)
      }),
    )
  }

  try {
    await invoke('run_optimizer_universe', { config: { ...config, base: { ...config.base, exchange: config.base.exchange ?? getExchange() } } })
  } finally {
    for (const un of unlisteners) {
      await un()
    }
  }
}

export { stopOptimizer }
