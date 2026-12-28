<script lang="ts">
  import { getExchange, setExchange, type Exchange } from './services/exchange'
  let exchange: Exchange = $state(getExchange())
  // app.svelte — главный layout приложения
  //
  // Структура:
  //   [Sidebar: GridBotParams] | [Main: Topbar + Chart + Equity + Metrics]
  //
  // Состояние хранится здесь, компоненты получают через props.

  import { onMount } from 'svelte'
  import type { IChartApi, ISeriesApi } from 'lightweight-charts'
  import {
    getSymbols, getTickerStatuses, getSymbolStatus, getInstrumentInfo, type InstrumentInfo, dateToTs, runBacktest,
    type BacktestResult, type GridBotConfig, type TradeMarker,
  } from './services/core_client'
  import { focusRequest } from './chart/chartFocus'

  import OptimizationTable from './optimizer/OptimizationTable.svelte'
  import ResultDetail from './optimizer/ResultDetail.svelte'
  import { runOptimizer, type OptimizerConfig, type OptimizationResult, type OptimizationPoint, type OptimizerProgress } from './optimizer/optimizer_client'
  import {
    runOptimizerUniverse,
    type MultiOptimizerConfig,
    type UniverseDone,
    type UniverseProgress,
    type UniverseSymbolDone,
  } from './universe/universe_client'
  import OptimizationHistory from './optimizer/OptimizationHistory.svelte'
  import {
    appendOptimizationHistory,
    createHistoryEntry,
    deleteOptimizationHistoryEntry,
    loadOptimizationHistory,
    totalCombinationsFromConfig,
    type OptimizationHistoryEntry,
  } from './optimizer/optimization_history'
  import MetricsBar    from './metrics/MetricsBar.svelte'
  import ChartContainer from './chart/ChartContainer.svelte'
  import MonthlyReturns from './chart/MonthlyReturns.svelte'
  import Sidebar       from './Sidebar.svelte'
  import { type ChartTimeframe } from './chart/data_provider'
  import { loadUiPrefs, saveUiPrefs, patchUiPrefs } from './services/ui_prefs'
  import EquityChart, { syncCrosshair, type ChartPeer } from './equity/EquityChart.svelte'
  import ExposureChart from './equity/ExposureChart.svelte'
  import DrawdownChart from './equity/DrawdownChart.svelte'
  import { formatChartDate } from './equity/format'
  import TradesTable from './metrics/TradesTable.svelte'
  import SettingsPage from './settings/SettingsPage.svelte'
  import type { SettingsSection } from './settings/NavPanel.svelte'
  import { getStoredTheme, applyTheme, toggleTheme, type ThemeName } from './theme'

  type BottomTab = 'overview' | 'trades'
  type AppMode = 'backtest' | 'optimizer' | 'universe' | 'settings'

  // ─── Состояние ─────────────────────────────────────────────────────────────

  let mode: AppMode = $state('backtest')

  // Секция настроек (синхронизируется между левым сайдбаром и контентом).
  let settingsSection: SettingsSection = $state('data')

  const EMPTY_MARKERS: TradeMarker[] = []
  // Диапазон графика по умолчанию — последние 90 дней. Это ускоряет первую
  // загрузку (читаются только 3 месячных parquet-файла вместо всего года).
  const DEFAULT_CHART_WINDOW_MS = 7 * 86_400_000

  let symbols:       string[]          = $state([])
  let instrumentInfo: InstrumentInfo | null = $state(null)
  const instrumentCache = new Map<string, InstrumentInfo>()
  $effect(() => {
    const symbol = currentSymbol
    const market = exchange
    const key = market + ':' + symbol
    let cancelled = false
    const cached = instrumentCache.get(key)
    instrumentInfo = cached ?? null
    if (!cached) {
      void getInstrumentInfo(symbol, market).then((info) => {
        instrumentCache.set(key, info)
        if (!cancelled) instrumentInfo = info
      }).catch(() => {})
    }
    return () => { cancelled = true }
  })
  let currentSymbol: string            = $state('HYPEUSDT')
  let showSymbolPicker                 = $state(false)
  let symbolFilter                     = $state('')
  let symbolWrap: HTMLDivElement | undefined = $state()
  let symbolSearchInput: HTMLInputElement | undefined = $state()
  let currentTf:     ChartTimeframe = $state('15m')
  let showMarkers:   boolean           = $state(true)
  let showRuler:     boolean           = $state(false)
  let showMonthlyTable: boolean         = $state(false)
  let backtestRunning:  boolean           = $state(false)
  let optimizerRunning: boolean           = $state(false)
  let universeRunning: boolean            = $state(false)
  let universeProgress: UniverseProgress | null = $state(null)
  let universeDone: UniverseDone | null   = $state(null)
  let universeToasts: { id: string; symbol: string; reason: string }[] = $state([])
  let universeLog: { ts: number; symbol: string; reason: string }[] = $state([])
  let universeSymbolResults: UniverseSymbolDone[] = $state([])
  let result:        BacktestResult | null = $state(null)
  let optimizerResult: OptimizationResult | null = $state(null)
  let lastOptimizerConfig: OptimizerConfig | null = $state(null)
  let optimizerProgress: OptimizerProgress | null = $state(null)
  const optimizationResultCache = new Map<string, OptimizationResult>()
  let selectedPoint: OptimizationPoint | null = $state(null)
  let optimizationHistory: OptimizationHistoryEntry[] = $state([])
  let selectedHistoryId: string | null = $state(null)
  let optimizerLeftEl: HTMLDivElement | undefined = $state()
  let universeLeftEl: HTMLDivElement | undefined = $state()
  let historyHeight = $state(0)
  let historyHeightReady = false
  let backtestSeed: GridBotConfig | null = $state(null)
  let lastBacktestConfig: GridBotConfig | null = $state(null)
  let lastBacktestElapsedMs: number | null = $state(null)
  let error:         string | null     = $state(null)
  let chartStart:    number           = $state(Date.now() - DEFAULT_CHART_WINDOW_MS)
  let chartEnd:      number           = $state(Date.now())

  let candleChart:   IChartApi | null = $state(null)
  let candleSeries:  ISeriesApi | null = $state(null)
  let equityPeer:    ChartPeer | null = $state(null)
  let exposurePeer:  ChartPeer | null = $state(null)
  let drawdownPeer:  ChartPeer | null = $state(null)
  let syncDone = false
  let equityPanelPct = $state(60)
  let chartsPanelEl: HTMLDivElement | undefined = $state()
  let chartsPanelHeight = $state(600)
  let bottomTab: BottomTab = $state('overview')
  let prefsReady = false
  let crosshairTime: number | null = $state(null)
  let theme: ThemeName = $state('light')

  const EQUITY_PCT_MIN = 20
  const EQUITY_PCT_MAX = 80
  const BOTTOM_PANEL_MIN = 90
  const HISTORY_MIN = 80
  let HISTORY_MAX = 480

  const timeframes: ChartTimeframe[] = ['1m', '5m', '15m', '1h', '4h', '1D']

  const filteredSymbols = $derived(
    symbols.filter((s) => {
      const q = symbolFilter.trim().toUpperCase()
      return q === '' || s.toUpperCase().startsWith(q)
    }),
  )

  const bottomPanelHeight = $derived(
    Math.max(BOTTOM_PANEL_MIN, Math.round(chartsPanelHeight * equityPanelPct / 100)),
  )

  const displayFills = $derived.by(() => {
    if (!result) return []
    if (result.fills?.length) return result.fills
    return result.trade_markers.map((m) => ({
      order_id: '',
      symbol: currentSymbol,
      side: m.side,
      fill_price: m.price,
      quantity: m.quantity,
      commission: 0,
      filled_at: m.timestamp,
      label: m.label,
    }))
  })

  const selectedHistoryEntry = $derived(
    selectedHistoryId
      ? optimizationHistory.find((e) => e.id === selectedHistoryId) ?? null
      : null,
  )

  const runDetailConfig = $derived(
    selectedHistoryEntry?.config ?? lastOptimizerConfig,
  )

  const runDetailElapsedMs = $derived(
    selectedHistoryEntry?.elapsedMs ?? optimizerResult?.elapsed_ms ?? null,
  )

  const runDetailCombinations = $derived.by(() => {
    if (selectedHistoryEntry) return selectedHistoryEntry.totalCombinations
    if (lastOptimizerConfig) return totalCombinationsFromConfig(lastOptimizerConfig)
    return optimizerResult?.total_runs ?? null
  })

  const runDetailCancelled = $derived(
    selectedHistoryEntry?.cancelled ?? optimizerResult?.cancelled ?? false,
  )

  const universeHistoryEntries = $derived.by(() => {
    return optimizationHistory.filter((e) => e.config.universe_run_id && (e.config.exchange ?? 'bybit') === exchange)
  })

  const historySplitEl = $derived(mode === 'universe' ? universeLeftEl : optimizerLeftEl)

  const bestUniverseEntry = $derived.by(() => {
    let best: OptimizationHistoryEntry | null = null
    let bestScore = -Infinity
    for (const entry of universeHistoryEntries) {
      const score = entry.result?.best?.score
      if (score != null && score > bestScore) {
        bestScore = score
        best = entry
      }
    }
    return best
  })

  $effect(() => {
    optimizerResult
    if (!optimizerResult || optimizerResult.points.length === 0) {
      selectedPoint = null
      return
    }
    if (!selectedPoint || !optimizerResult.points.includes(selectedPoint)) {
      selectedPoint = optimizerResult.best
    }
  })

  function setMode(next: AppMode) {
    mode = next
  }

  function toggleSettings() {
    if (mode === 'settings') {
      mode = 'backtest'
    } else {
      mode = 'settings'
    }
  }

  function formatElapsed(ms: number): string {
    if (ms < 1000) return `${ms} ms`
    const sec = ms / 1000
    return sec < 60 ? `${sec.toFixed(1)} s` : `${Math.floor(sec / 60)} min ${(sec % 60).toFixed(0)} s`
  }

  async function adjustChartRange(symbol: string, market: Exchange) {
    try {
      const status = await getSymbolStatus(symbol, market)
      if (!status || currentSymbol !== symbol || exchange !== market) return
      const first = dateToTs(status.first_candle)
      const last = dateToTs(status.last_candle) + 86_400_000 - 1
      if (chartStart > last || chartEnd < first) {
        const span = Math.max(chartEnd - chartStart, DEFAULT_CHART_WINDOW_MS)
        chartEnd = last
        chartStart = Math.max(first, last - span)
      }
    } catch { /* The chart can still use the current range. */ }
  }

  function defaultChartRange() {
    chartStart = Date.now() - DEFAULT_CHART_WINDOW_MS
    chartEnd = Date.now()
  }

  /// Диапазон графика по реально скачанным данным текущего тикера:
  /// последние ~30 дней из того, что есть на диске. Без данных (или в dev
  /// без Tauri) остаётся окно по умолчанию.
  async function chartRangeFromData() {
    try {
      const status = (await getTickerStatuses()).find(
        (t) => t.symbol === currentSymbol && t.status !== 'missing' && t.last_candle,
      )
      if (!status) return
      const last = dateToTs(status.last_candle)
      const first = dateToTs(status.first_candle || status.last_candle)
      chartEnd = last + 86_400_000 - 1
      chartStart = Math.max(first, chartEnd - 30 * 86_400_000)
    } catch {
      // dev без Tauri — оставляем окно по умолчанию
    }
  }

  function persistUiState(visible?: { from: number; to: number }) {
    saveUiPrefs({
      symbol: currentSymbol,
      timeframe: currentTf,
      chartStart,
      chartEnd,
      ...(visible
        ? { visibleFrom: visible.from, visibleTo: visible.to }
        : {
            visibleFrom: loadUiPrefs()?.visibleFrom,
            visibleTo: loadUiPrefs()?.visibleTo,
          }),
    })
  }

  // ─── Инициализация ─────────────────────────────────────────────────────────

  async function changeExchange(next: Exchange) {
    if (next === exchange || backtestRunning || optimizerRunning || universeRunning) return
    setExchange(next)
    exchange = next
    syncDone = false
    candleChart = null
    candleSeries = null
    crosshairTime = null
    showSymbolPicker = false
    result = null
    optimizerResult = null
    lastOptimizerConfig = null
    lastBacktestConfig = null
    selectedHistoryId = null
    selectedPoint = null
    universeDone = null
    universeSymbolResults = []
    error = null
    symbols = []
    try {
      const loaded = await getSymbols(next)
      if (exchange !== next) return
      symbols = loaded
      if (!symbols.includes(currentSymbol)) currentSymbol = symbols[0] ?? 'BTCUSDT'
      await adjustChartRange(currentSymbol, next)
    } catch (e) {
      if (exchange === next) error = String(e)
    }
  }

  function onToggleTheme() {
    theme = toggleTheme(theme)
  }

  onMount(async () => {
    // Применяем сохранённую тему (атрибут уже стоит на <html> со времени
    // загрузки модуля theme.ts, но диспатч нужен, чтобы графики
    // пересчитали свои JS-опции). Слушатели графиков безопасны (try/catch
    // внутри), поэтому диспатч не прерывает инициализацию.
    try {
      theme = getStoredTheme()
      applyTheme(theme)
      document.addEventListener('themechange', () => { theme = getStoredTheme() })
    } catch (e) {
      console.warn('Не удалось применить тему:', e)
    }

    // Старт всегда с HYPEUSDT + 15м (дефолт в $state), последний тикер/ТФ
    // не восстанавливаем — так решил пользователь. Диапазон графика всегда
    // сбрасываем на последние 90 дней (быстрее первая загрузка, проще UX).
    defaultChartRange()

    document.addEventListener('mousedown', handleDocumentMouseDown)

    try {
      optimizationHistory = await loadOptimizationHistory()
      for (const entry of optimizationHistory) {
        if (entry.result) {
          optimizationResultCache.set(entry.id, entry.result)
        }
      }
    } catch (e) {
      console.warn('Не удалось загрузить историю оптимизаций:', e)
      optimizationHistory = []
    }

    try {
      symbols = await getSymbols()
      if (symbols.length > 0 && !symbols.includes(currentSymbol)) {
        currentSymbol = symbols[0]
      }
      await chartRangeFromData()
    } catch (e) {
      console.error('Не удалось получить список символов:', e)
    } finally {
      prefsReady = true
      persistUiState()
    }

    return () => {
      document.removeEventListener('mousedown', handleDocumentMouseDown)
    }
  })

  $effect(() => {
    if (!prefsReady) return
    currentSymbol
    currentTf
    chartStart
    chartEnd
    persistUiState()
  })

  $effect(() => {
    if ((mode !== 'optimizer' && mode !== 'universe') || !historySplitEl || historyHeightReady) return
    historyHeightReady = true
  })

  $effect(() => {
    if (bottomTab !== 'overview') return
    queueMicrotask(() => {
      equityPeer?.chart.timeScale().fitContent()
      exposurePeer?.chart.timeScale().fitContent()
      drawdownPeer?.chart.timeScale().fitContent()
    })
  })

  $effect(() => {
    if (!chartsPanelEl) return
    const ro = new ResizeObserver(() => {
      chartsPanelHeight = chartsPanelEl?.clientHeight ?? chartsPanelHeight
    })
    ro.observe(chartsPanelEl)
    chartsPanelHeight = chartsPanelEl.clientHeight
    return () => ro.disconnect()
  })

  function pointToBacktestConfig(point: OptimizationPoint): GridBotConfig {
    const base = lastOptimizerConfig
    return {
      symbol: currentSymbol,
      initial_balance: base?.initial_balance ?? 1000,
      commission_pct: base?.commission_pct ?? 0.1,
      leverage: base?.leverage ?? 10,
      start_time: base?.start_time ?? chartStart,
      end_time: base?.end_time ?? chartEnd,
      strategy_type: base?.strategy_type === 'with_filters' && !base?.rsi_filter?.enabled && !base?.pump_filter?.enabled && !base?.sma_filter?.enabled ? 'original' : base?.strategy_type ?? 'original',
      rsi_filter: base?.rsi_filter,
      pump_filter: base?.pump_filter,
      sma_filter: base?.sma_filter,
      grid_timeframe_ms: base?.grid_timeframe_ms ?? null,
      strategy: {
        type: 'GridBot',
        direction: 'Long',
        base_order_pct: point.config.base_order_pct ?? 5,
        take_profit_pct: point.config.take_profit_pct ?? 0,
        max_so: point.config.max_so ?? 20,
        so_step_pct: point.config.so_step_pct ?? 1,
        so_volume_scale: point.config.so_volume_scale ?? 1.3,
        so_step_scale: point.config.so_step_scale ?? 1.1,
      },
    }
  }

  // ─── Запуск бэктеста ───────────────────────────────────────────────────────

  function openBacktestFromOptimizer(point: OptimizationPoint) {
    const cfg = pointToBacktestConfig(point)
    backtestSeed = cfg
    mode = 'backtest'
    handleRun(cfg)
  }

  function symbolDoneToResult(payload: UniverseSymbolDone): OptimizationResult | null {
    if (payload.table_top_k.length === 0) return null
    const best = payload.table_top_k.reduce((a, b) => (a.score >= b.score ? a : b))
    return {
      points: payload.table_top_k,
      best,
      total_runs: payload.attempted,
      elapsed_ms: payload.elapsed_ms,
      cancelled: payload.cancelled,
    }
  }

  async function applyUniverseSymbolResult(payload: UniverseSymbolDone) {
    try {
      optimizationHistory = await loadOptimizationHistory()
      const entry = optimizationHistory.find((e) => e.id === payload.id)
      if (entry) {
        if (entry.result) {
          optimizationResultCache.set(entry.id, entry.result)
        }
        applyOptimizationEntry(entry)
        return
      }
    } catch (e) {
      console.warn('Не удалось обновить историю после тикера:', e)
    }

    const fallback = symbolDoneToResult(payload)
    if (fallback) {
      optimizerResult = fallback
      selectedPoint = fallback.best
    }
  }

  function applyOptimizationEntry(entry: OptimizationHistoryEntry) {
    currentSymbol = entry.symbol
    chartStart = entry.startTime
    chartEnd = entry.endTime
    lastOptimizerConfig = entry.config
    selectedHistoryId = entry.id
    error = null
    const cachedResult = entry.result ?? optimizationResultCache.get(entry.id)
    if (cachedResult) {
      optimizerResult = cachedResult
      selectedPoint = cachedResult.best
    } else {
      selectedPoint = optimizerResult?.best ?? null
      error = 'History stores only the run parameters. Re-run the optimization to update the chart.'
    }
  }

  function selectOptimizationHistory(entry: OptimizationHistoryEntry) {
    applyOptimizationEntry(entry)
  }

  async function removeOptimizationHistory(id: string) {
    optimizationResultCache.delete(id)
    optimizationHistory = await deleteOptimizationHistoryEntry(id, optimizationHistory)
    if (selectedHistoryId === id) {
      selectedHistoryId = null
      optimizerResult = null
      selectedPoint = null
    }
  }

  async function handleOptimize(config: OptimizerConfig) {
    if (optimizerRunning || universeRunning) {
      return
    }
    optimizerRunning = true
    error = null
    selectedPoint = null
    optimizerProgress = null
    mode = 'optimizer'

    try {
      chartStart = config.start_time
      chartEnd = config.end_time
      // Берём symbol из формы (config.symbol), а не currentSymbol:
      // инпут тикера в OptimizerParams двусторонне связан с currentSymbol,
      // но на момент клика currentSymbol может ещё не обновиться.
      const runConfig = { ...config, symbol: config.symbol, exchange }
      lastOptimizerConfig = runConfig
      optimizerResult = await runOptimizer(
        runConfig,
        (progress) => {
          optimizerProgress = progress
        },
      )
      selectedPoint = optimizerResult.best
      if (optimizerResult.cancelled) {
        console.log('Оптимизатор остановлен, показаны частичные результаты')
      }
      console.log(
        'Оптимизатор OK:',
        optimizerResult.total_runs,
        'прогонов за',
        optimizerResult.elapsed_ms,
        'ms',
      )
      // Сохранение истории не должно блокировать кнопку «Запустить» (288+ точек = тяжёлый JSON).
      scheduleOptimizationHistorySave(runConfig, optimizerResult)
    } catch (e: any) {
      error = e?.message ?? String(e)
      console.error('Ошибка оптимизатора:', e)
    } finally {
      optimizerProgress = null
      optimizerRunning = false
    }
  }

  /** Записать прогон в историю асинхронно, без блокировки UI. */
  function scheduleOptimizationHistorySave(
    runConfig: OptimizerConfig,
    result: OptimizationResult,
  ) {
    setTimeout(() => {
      void (async () => {
        try {
          const entry = createHistoryEntry(runConfig, result, Boolean(runConfig.save_full_result))
          optimizationResultCache.set(entry.id, result)
          optimizationHistory = await appendOptimizationHistory(entry, optimizationHistory)
          selectedHistoryId = entry.id
        } catch (e) {
          console.warn('Не удалось сохранить историю оптимизации:', e)
        }
      })()
    }, 0)
  }

  function pushUniverseToast(symbol: string, reason: string) {
    const id = `${Date.now()}-${Math.random().toString(36).slice(2, 7)}`
    universeToasts = [...universeToasts, { id, symbol, reason }]
    universeLog = [...universeLog, { ts: Date.now(), symbol, reason }].slice(-50)
    setTimeout(() => {
      universeToasts = universeToasts.filter((t) => t.id !== id)
    }, 8000)
  }

  async function handleOptimizeUniverse(config: MultiOptimizerConfig) {
    if (universeRunning || optimizerRunning) return

    universeRunning = true
    universeProgress = null
    universeDone = null
    universeSymbolResults = []
    optimizerResult = null
    selectedPoint = null
    selectedHistoryId = null
    error = null
    mode = 'universe'
    config = { ...config, base: { ...config.base, exchange } }
    lastOptimizerConfig = { ...config.base, market_filter: config.market_filter }

    try {
      await runOptimizerUniverse(config, {
        onProgress: (p) => {
          universeProgress = p
        },
        onSymbol: async (payload) => {
          universeSymbolResults = [...universeSymbolResults, payload]
          await applyUniverseSymbolResult(payload)
        },
        onError: (payload) => {
          pushUniverseToast(payload.symbol, payload.reason)
        },
        onDone: (payload) => {
          universeDone = payload
        },
      })
    } catch (e: unknown) {
      error = e instanceof Error ? e.message : String(e)
      console.error('Ошибка вселенной:', e)
    } finally {
      universeProgress = null
      universeRunning = false
      try {
        optimizationHistory = await loadOptimizationHistory()
      } catch (e) {
        console.warn('Не удалось обновить историю вселенной:', e)
      }
    }
  }

  function universePhaseLabel(phase: string): string {
    switch (phase) {
      case 'checking_data':
        return 'Checking data…'
      case 'downloading':
        return 'Downloading…'
      case 'optimizing':
        return 'Combinations'
      default:
        return phase
    }
  }

  async function handleRun(config: GridBotConfig, useCache = false) {
    if (backtestRunning) return
    backtestRunning = true
    error   = null
    result  = null
    const started = Date.now()

    try {
      chartStart = config.start_time
      chartEnd   = config.end_time
      console.log('[CHART DEBUG] после бэктеста chartStart=', new Date(chartStart).toISOString(), 'chartEnd=', new Date(chartEnd).toISOString(), '| config.start_time=', new Date(config.start_time).toISOString(), 'config.end_time=', new Date(config.end_time).toISOString())
      currentTf  = config.sma_filter?.enabled ? '1m' : '15m'
      bottomTab  = 'overview'
      patchUiPrefs({ visibleFrom: undefined, visibleTo: undefined })
      const runConfig = { ...config, symbol: config.symbol }
      result = await runBacktest(runConfig, useCache)
      lastBacktestConfig = runConfig
      console.log(
        'Бэктест OK:',
        result.metrics.total_trades,
        'сделок',
        result.liquidated ? 'ЛИКВИДАЦИЯ' : '',
        useCache ? '(кэш)' : '',
      )
    } catch (e: any) {
      error = e?.message ?? String(e)
      console.error('Ошибка бэктеста:', e)
    } finally {
      lastBacktestElapsedMs = Date.now() - started
      console.log(`[ЗАМЕР] общее время до finally = ${lastBacktestElapsedMs} мс`)
      backtestRunning = false
    }
  }

  // ─── Symbol picker ─────────────────────────────────────────────────────────

  function handleDocumentMouseDown(e: MouseEvent) {
    if (!showSymbolPicker || !symbolWrap) return
    if (!symbolWrap.contains(e.target as Node)) {
      showSymbolPicker = false
    }
  }

  function handleSymbolKeydown(e: KeyboardEvent) {
    if (e.key === 'Escape') {
      showSymbolPicker = false
      symbolFilter = ''
    }
    if (e.key === 'Enter' && filteredSymbols.length === 1) {
      selectSymbol(filteredSymbols[0])
    }
  }

  async function openSymbolPicker() {
    symbols = await getSymbols()
    symbolFilter = ''
    showSymbolPicker = true
    queueMicrotask(() => symbolSearchInput?.focus())
  }

  function selectSymbol(s: string) {
    currentSymbol = s
    void adjustChartRange(s, exchange)
    showSymbolPicker = false
    symbolFilter = ''
    result = null
  }

  // ─── Синхронизация графиков ────────────────────────────────────────────────

  function setupChartSync() {
    if (syncDone || !candleChart || !candleSeries || !equityPeer || !exposurePeer || !drawdownPeer) return

    const candle: ChartPeer = { chart: candleChart, series: candleSeries }
    const onTime = (time: number | null) => { crosshairTime = time }

    syncCrosshair(candleChart, candleSeries, [equityPeer, exposurePeer, drawdownPeer], onTime)
    syncCrosshair(equityPeer.chart, equityPeer.series, [exposurePeer, drawdownPeer, candle], onTime)
    syncCrosshair(exposurePeer.chart, exposurePeer.series, [equityPeer, drawdownPeer, candle], onTime)
    syncCrosshair(drawdownPeer.chart, drawdownPeer.series, [equityPeer, exposurePeer, candle], onTime)

    syncDone = true
  }

  function onCandleChartReady(chart: IChartApi, series: ISeriesApi) {
    candleChart = chart
    candleSeries = series
    setupChartSync()
  }

  // Клик по сделке в таблице → переключиться в Backtest и подвести
  // график к свече. Стор focusRequest меняется при каждом клике (nonce).
  // Передаём цель в ChartContainer через реактивный проп focusSec; сам скролл
  // выполняется ТОЛЬКО после загрузки свечей (внутри loadOnce), иначе вызов
  // setVisibleRange на ещё пустом графике вешает Lightweight Charts.
  let focusSec = $state<number | null>(null)
  $effect(() => {
    const req = $focusRequest
    if (!req) return
    if (mode !== 'backtest') mode = 'backtest'
    focusSec = req.tsSec
  })

  function onEquityChartReady(chart: IChartApi, series: ISeriesApi) {
    equityPeer = { chart, series }
    setupChartSync()
  }

  function onExposureChartReady(chart: IChartApi, series: ISeriesApi) {
    exposurePeer = { chart, series }
    setupChartSync()
  }

  function onDrawdownChartReady(chart: IChartApi, series: ISeriesApi) {
    drawdownPeer = { chart, series }
    setupChartSync()
  }

  function scrollCandleToTime(timeSec: number) {
    if (!candleChart) return
    try {
      candleChart.timeScale().setVisibleRange({
        from: (timeSec - 3 * 24 * 3600) as never,
        to: (timeSec + 3 * 24 * 3600) as never,
      })
    } catch (e) {
      console.warn('scrollCandleToTime: не удалось (график не готов?):', e)
    }
  }

  function startPanelResize(e: PointerEvent) {
    e.preventDefault()
    const panel = chartsPanelEl
    if (!panel) return
    const panelH = panel.clientHeight || chartsPanelHeight
    const startY = e.clientY
    const startPct = equityPanelPct
    const handle = e.currentTarget as HTMLElement
    handle.setPointerCapture(e.pointerId)

    function onMove(ev: PointerEvent) {
      const deltaPct = ((startY - ev.clientY) / panelH) * 100
      equityPanelPct = Math.min(
        EQUITY_PCT_MAX,
        Math.max(EQUITY_PCT_MIN, startPct + deltaPct),
      )
    }

    function onUp(ev: PointerEvent) {
      handle.releasePointerCapture(ev.pointerId)
      handle.removeEventListener('pointermove', onMove)
      handle.removeEventListener('pointerup', onUp)
      handle.removeEventListener('pointercancel', onUp)
    }

    handle.addEventListener('pointermove', onMove)
    handle.addEventListener('pointerup', onUp)
    handle.addEventListener('pointercancel', onUp)
  }

  function startOptimizerHistoryResize(e: PointerEvent) {
    e.preventDefault()
    const startY = e.clientY
    const startH = historyHeight || HISTORY_MIN
    const handle = e.currentTarget as HTMLElement
    handle.setPointerCapture(e.pointerId)

    if (optimizerLeftEl) {
      HISTORY_MAX = Math.max(HISTORY_MIN + 120, Math.floor(optimizerLeftEl.clientHeight * 0.85))
    } else if (universeLeftEl) {
      HISTORY_MAX = Math.max(HISTORY_MIN + 120, Math.floor(universeLeftEl.clientHeight * 0.85))
    }

    function onMove(ev: PointerEvent) {
      historyHeight = Math.min(
        HISTORY_MAX,
        Math.max(HISTORY_MIN, startH - (ev.clientY - startY)),
      )
    }

    function onUp(ev: PointerEvent) {
      handle.releasePointerCapture(ev.pointerId)
      handle.removeEventListener('pointermove', onMove)
      handle.removeEventListener('pointerup', onUp)
      handle.removeEventListener('pointercancel', onUp)
    }

    handle.addEventListener('pointermove', onMove)
    handle.addEventListener('pointerup', onUp)
    handle.addEventListener('pointercancel', onUp)
  }
</script>

<div class="app">

  <!-- ── Общая левая панель (параметры по режиму / навигация настроек) ── -->
  {#key exchange}
  <Sidebar
    {mode}
    bind:section={settingsSection}
    bind:symbol={currentSymbol}
    backtestRunning={backtestRunning}
    backtestSeed={backtestSeed}
    backtestError={error}
    lastBacktestElapsedMs={lastBacktestElapsedMs}
    optimizerRunning={optimizerRunning}
    universeRunning={universeRunning}
    optimizerProgress={optimizerProgress}
    optimizerResult={optimizerResult}
    optimizerSeed={lastOptimizerConfig}
    universeProgress={universeProgress}
    onrun={handleRun}
    onoptimize={handleOptimize}
    onoptimizeUniverse={handleOptimizeUniverse}
  />
  {/key}

  <!-- ── Правая часть ── -->
  <div class="main">

    <!-- Topbar: строка 1 — режимы + (настройки как 4-я вкладка) -->
    <div class="topbar">
      <div class="topbar-row">
        <div class="mode-tabs">
          <select class="symbol-btn" aria-label="Exchange" value={exchange}
            disabled={backtestRunning || optimizerRunning || universeRunning}
            onchange={(e) => void changeExchange(e.currentTarget.value as Exchange)}>
            <option value="bybit">Bybit</option>
            <option value="binance">Binance</option>
          </select>
          <button type="button" class="mode-tab {mode === 'backtest' ? 'active' : ''}" onclick={() => setMode('backtest')}>Backtest</button>
          <button type="button" class="mode-tab {mode === 'optimizer' ? 'active' : ''}" onclick={() => setMode('optimizer')}>Optimizer</button>
          <button type="button" class="mode-tab {mode === 'universe' ? 'active' : ''}" onclick={() => setMode('universe')}>Multi</button>
          <button type="button" class="mode-tab {mode === 'settings' ? 'active' : ''}" onclick={() => toggleSettings()}>Settings</button>
        </div>

        <button type="button" class="tool-btn theme-toggle" onclick={onToggleTheme} title="Toggle theme" aria-label="Toggle theme" aria-pressed={theme === 'dark'}>
          {#if theme === 'dark'}
          <svg viewBox="0 0 24 24" width="14" height="14" aria-hidden="true"><path d="M21 12.8A9 9 0 1 1 11.2 3 7 7 0 0 0 21 12.8Z" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linejoin="round"/></svg>
          {:else}
          <svg viewBox="0 0 24 24" width="14" height="14" aria-hidden="true"><circle cx="12" cy="12" r="4.2" fill="none" stroke="currentColor" stroke-width="1.75"/><path d="M12 2v2.5M12 19.5V22M4.2 4.2l1.8 1.8M18 18l1.8 1.8M2 12h2.5M19.5 12H22M4.2 19.8l1.8-1.8M18 6l1.8-1.8" stroke="currentColor" stroke-width="1.75" stroke-linecap="round"/></svg>
          {/if}
        </button>
      </div>

      <!-- строка 2 — тикер + ТФ + иконки (только Бэктест) -->
      {#if mode === 'backtest'}
      <div class="topbar-row">
        <div class="symbol-wrap" bind:this={symbolWrap}>
          <button class="symbol-btn" onclick={openSymbolPicker}>
            {currentSymbol}
            <span class="chevron">▾</span>
          </button>

          {#if showSymbolPicker}
          <div class="symbol-dropdown">
            <input class="symbol-search" bind:this={symbolSearchInput} bind:value={symbolFilter} placeholder="Enter symbol..." onkeydown={handleSymbolKeydown} />
            {#each filteredSymbols as s}
            <button class="symbol-item" onclick={() => selectSymbol(s)}>{s}</button>
            {/each}
            {#if symbols.length === 0}
            <div class="symbol-empty">No data. Download bars in Data settings</div>
            {:else if filteredSymbols.length === 0}
            <div class="symbol-empty">No symbols "{symbolFilter}"</div>
            {/if}
          </div>
          {/if}
        </div>

        {#if instrumentInfo}
          <span class="instrument-spec" title="Min quantity: {instrumentInfo.min_quantity}; Min notional: {instrumentInfo.min_notional ?? '—'} USDT">
            Tick {instrumentInfo.tick_size} · Qty {instrumentInfo.quantity_step}
          </span>
        {/if}
        <div class="tf-group">
          {#each timeframes as tf}
          <button class="tf-btn" class:active={currentTf === tf} onclick={() => currentTf = tf}>{tf}</button>
          {/each}
        </div>

        <button type="button" class="tool-btn" class:active={showMarkers} onclick={() => showMarkers = !showMarkers} title="Trades" aria-label="Trades" aria-pressed={showMarkers}>
          <svg viewBox="0 0 24 24" width="14" height="14" aria-hidden="true"><path d="M4 6h16M4 12h16M4 18h10" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round"/></svg>
        </button>

          <button type="button" class="tool-btn" class:active={showRuler} onclick={() => showRuler = !showRuler} title="Ruler (measure)" aria-label="Ruler" aria-pressed={showRuler}>
          <svg viewBox="0 0 24 24" width="14" height="14" aria-hidden="true"><path fill="none" stroke="currentColor" stroke-width="1.75" d="M4 20L20 4" /><circle cx="4" cy="20" r="1.75" fill="currentColor" /><circle cx="20" cy="4" r="1.75" fill="currentColor" /></svg>
        </button>
        <button type="button" class="tool-btn" class:active={showMonthlyTable} onclick={() => showMonthlyTable = !showMonthlyTable} title="Table (monthly returns)" aria-label="Table" aria-pressed={showMonthlyTable}>
          <svg viewBox="0 0 24 24" width="14" height="14" aria-hidden="true"><rect x="3" y="4" width="18" height="16" rx="2" ry="2" fill="none" stroke="currentColor" stroke-width="1.5"/><path d="M3 10h18" stroke="currentColor" stroke-width="1.5" fill="none" /></svg>
        </button>
      </div>
      {/if}
    </div>

    {#if mode === 'settings'}
      <SettingsPage bind:section={settingsSection} />
    {:else if mode === 'backtest'}
    <!-- Свечной график с маркерами сделок + метрики + equity/drawdown -->
    <div class="charts-panel" bind:this={chartsPanelEl}>
      {#if backtestRunning}
        <div class="calc-badge">⏳ Calculating…</div>
      {/if}

      <MetricsBar metrics={result?.metrics ?? null} liquidated={result?.liquidated === true} equityCurve={result?.equity_curve ?? []} />

      <div class="chart-area">
        {#key exchange}
        <ChartContainer
          symbol={currentSymbol}
          timeframe={currentTf}
          {showMarkers}
          rulerActive={showRuler}
          tradeMarkers={result?.trade_markers ?? EMPTY_MARKERS}
          focusSec={focusSec}
          smaFilter={result ? lastBacktestConfig?.sma_filter ?? null : null}
          startTime={chartStart}
          endTime={chartEnd}
          fitMode={'full'}
          onChartReady={onCandleChartReady}
          on:rulerclear={() => { showRuler = false }}
        />
        {/key}
        {#if showMonthlyTable}
          <MonthlyReturns equityCurve={result?.equity_curve ?? []} monthlyReturns={result?.monthly_returns} visible={true} />
        {/if}
      </div>

      <div
        class="panel-splitter"
        role="separator"
        aria-orientation="horizontal"
        aria-label="Resize bottom panel height"
        onpointerdown={startPanelResize}
      ></div>

      <div class="bottom-panel" style="height: {bottomPanelHeight}px">
        <div class="eq-stack">
          <div class="eq-tabs">
            <button
              type="button"
              class="bottom-tab"
              class:active={bottomTab === 'overview'}
              onclick={() => bottomTab = 'overview'}
            >Equity / Drawdown</button>
            <button
              type="button"
              class="bottom-tab"
              class:active={bottomTab === 'trades'}
              class:violet={bottomTab === 'trades'}
              onclick={() => bottomTab = 'trades'}
            >
              Trades
              {#if displayFills.length}
                <span class="tab-count">{displayFills.length}</span>
              {/if}
            </button>
          </div>

          <div class="eq-charts" class:hidden={bottomTab !== 'overview'}>
            <div class="eq-row">
              <div class="eq-label">EQUITY</div>
              <EquityChart
                equityCurve={result?.equity_curve ?? []}
                crosshairTime={crosshairTime}
                onChartReady={onEquityChartReady}
                onTimeClick={scrollCandleToTime}
              />
            </div>
            <div class="exp-row">
              <div class="exp-label">EXPOSURE</div>
              <ExposureChart
                equityCurve={result?.equity_curve ?? []}
                crosshairTime={crosshairTime}
                onChartReady={onExposureChartReady}
                onTimeClick={scrollCandleToTime}
              />
            </div>
            <div class="dd-row">
              <div class="dd-label">DRAWDOWN</div>
              <DrawdownChart
                equityCurve={result?.equity_curve ?? []}
                crosshairTime={crosshairTime}
                onChartReady={onDrawdownChartReady}
                onTimeClick={scrollCandleToTime}
              />
            </div>
            {#if crosshairTime}
              <div class="xhair-date" title="Click any chart to jump to this date on candles">
                {formatChartDate(crosshairTime)}
              </div>
            {/if}
          </div>

          <div class="eq-trades" class:hidden={bottomTab !== 'trades'}>
            <TradesTable
              symbol={currentSymbol}
              fills={displayFills}
              onTimeClick={scrollCandleToTime}
            />
          </div>
        </div>
      </div>
    </div>
    {:else if mode === 'optimizer'}
    <div class="optimizer-main">
      {#if optimizerResult}
        <div class="optimizer-meta">
          <span>
            {optimizerResult.points.length.toLocaleString()}
            / {optimizerResult.total_runs.toLocaleString()} variants
            {#if optimizerResult.cancelled}
              <span class="cancelled-tag">(stopped)</span>
            {/if}
          </span>
          <span class="optimizer-time">
            ⏱ {formatElapsed(optimizerResult.elapsed_ms)}
          </span>
        </div>
      {/if}
      {#if error && mode === 'optimizer'}
        <div class="optimizer-error">Error: {error}</div>
      {/if}
      <div class="optimizer-split">
        <div class="opt-body">
        <div class="optimizer-left" bind:this={optimizerLeftEl}>
          <div class="optimizer-chart-panel">
            <ResultDetail
              config={runDetailConfig}
              elapsedMs={runDetailElapsedMs}
              totalCombinations={runDetailCombinations}
              cancelled={runDetailCancelled}
            />
          </div>

          <div
            class="panel-splitter"
            role="separator"
            aria-orientation="horizontal"
            aria-label="Resize history panel height"
            onpointerdown={startOptimizerHistoryResize}
          ></div>

          <div
            class="optimizer-history-panel"
            style="height: {historyHeight || 'auto'}; flex: {historyHeight ? '0 0 auto' : '1 1 auto'}"
          >
            <OptimizationHistory
              entries={optimizationHistory.filter(entry => (entry.config.exchange ?? 'bybit') === exchange)}
              selectedId={selectedHistoryId}
              onselect={selectOptimizationHistory}
              ondelete={removeOptimizationHistory}
            />
          </div>
        </div>
        <div class="opt-col-right">
          <div class="panel-title">Results</div>
          <div class="card table-card">
            <OptimizationTable
              points={optimizerResult?.points ?? []}
              strategyType={lastOptimizerConfig?.strategy_type ?? 'original'}
              symbol={currentSymbol}
              leverage={lastOptimizerConfig?.leverage ?? 10}
              bind:selected={selectedPoint}
              onopenbacktest={openBacktestFromOptimizer}
            />
          </div>
        </div>
        </div>
      </div>
    </div>
    {:else if mode === 'universe'}
    <div class="universe-main">
      {#if universeToasts.length > 0}
        <div class="toast-stack">
          {#each universeToasts as toast (toast.id)}
            <div class="toast-item">
              <strong>{toast.symbol}</strong>: {toast.reason}
            </div>
          {/each}
        </div>
      {/if}

      {#if optimizerResult}
        <div class="optimizer-meta">
          <span>
            <span class="n">{optimizerResult.points.length.toLocaleString()}</span>
            / {optimizerResult.total_runs.toLocaleString()} variants
            {#if optimizerResult.cancelled}
              <span class="cancelled-tag">(stopped)</span>
            {/if}
          </span>
          <span class="optimizer-time">
            ⏱ {formatElapsed(optimizerResult.elapsed_ms)}
          </span>
          {#if universeDone}
            <span class="universe-run-tag">
              Run: {universeDone.done}/{universeDone.total}
              {#if universeDone.skipped.length > 0}
                · skipped {universeDone.skipped.length}
              {/if}
            </span>
          {/if}
        </div>
      {:else if universeRunning && universeProgress}
        <div class="optimizer-meta">
          <span>
            {universeProgress.symbol} {universeProgress.symbol_index}/{universeProgress.symbol_total}
            · {universePhaseLabel(universeProgress.phase)}
            {#if universeProgress.phase === 'downloading' && universeProgress.total > 0}
              {universeProgress.completed}%
            {/if}
            {#if universeProgress.phase === 'optimizing'}
              · combinations {universeProgress.completed}/{universeProgress.total}
            {/if}
          </span>
        </div>
      {/if}

      {#if error && mode === 'universe'}
        <div class="optimizer-error">Error: {error}</div>
      {/if}

      <div class="optimizer-split">
        <div class="opt-body">
        <div class="universe-left" bind:this={universeLeftEl}>
          <div class="card universe-detail-panel">
            <ResultDetail
              config={runDetailConfig}
              elapsedMs={runDetailElapsedMs}
              totalCombinations={runDetailCombinations}
              cancelled={runDetailCancelled}
            />
            {#if bestUniverseEntry?.result && !selectedHistoryId}
              <div class="best-universe-inline">
                Best in run:
                <strong>{bestUniverseEntry.symbol}</strong>
                — score {bestUniverseEntry.result.best.score.toFixed(4)}
              </div>
            {/if}
          </div>

          {#if optimizerResult}
            <div
              class="panel-splitter"
              role="separator"
              aria-orientation="horizontal"
              aria-label="Resize history panel height"
              onpointerdown={startOptimizerHistoryResize}
            ></div>
          {/if}

          <div
            class="card history-card"
            style="height: {historyHeight || 'auto'}; flex: {historyHeight ? '0 0 auto' : '1 1 auto'}"
          >
            {#if universeLog.length > 0}
              <div class="universe-log">
                <div class="universe-log-head">
                  <span>Run log</span>
                  <button type="button" class="log-clear" onclick={() => (universeLog = [])}>clear</button>
                </div>
                <div class="universe-log-body">
                  {#each universeLog as entry (entry.ts + entry.symbol + entry.reason)}
                    <div class="log-row">
                      <span class="log-sym">{entry.symbol}</span>
                      <span class="log-reason">{entry.reason}</span>
                    </div>
                  {/each}
                </div>
              </div>
            {/if}
            <OptimizationHistory
              entries={universeHistoryEntries}
              selectedId={selectedHistoryId}
              onselect={selectOptimizationHistory}
              ondelete={removeOptimizationHistory}
            />
          </div>
        </div>

        <div class="opt-col-right">
          <div class="panel-title">Results</div>
          <div class="card table-card">
            <OptimizationTable
              points={optimizerResult?.points ?? []}
              strategyType={lastOptimizerConfig?.strategy_type ?? 'original'}
              symbol={currentSymbol}
              leverage={lastOptimizerConfig?.leverage ?? 10}
              bind:selected={selectedPoint}
              onopenbacktest={openBacktestFromOptimizer}
            />
          </div>
        </div>
        </div>
      </div>
    </div>
    {/if}

  </div>

</div>

<style>
  .instrument-spec { font-size: 11px; color: var(--c-text-secondary, #777); white-space: nowrap; }
  /* Global tokens, fonts, reset and reticle live in src/styles/*.css
     (imported once in main.ts). Only app-shell-specific layout stays here. */

  .app {
    display: grid;
    grid-template-columns: var(--sidebar-w) 1fr;
    height: 100vh;
    background: var(--c-bg);
    color: var(--c-ink);
  }

  .main {
    flex: 1;
    display: flex;
    flex-direction: column;
    overflow: hidden;
    min-width: 0;
    min-height: 0;
    position: relative;
  }

  .charts-panel {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
  }

  /* ── Topbar ── */
  .topbar {
    flex: 0 0 auto;
    display: flex;
    flex-direction: column;
    background: var(--c-chrome);
  }

  .topbar-row {
    display: flex;
    align-items: center;
    gap: 14px;
    padding: 10px 22px;
    flex-wrap: wrap;
  }

  /* Тонкая линия под вкладками — продолжение линии под логотипом. */
  .topbar-row:first-child {
    min-height: 52px;
    border-bottom: 1px solid var(--c-border);
  }

  .mode-tabs {
    display: flex;
    gap: 2px;
    padding: 3px;
    background: var(--c-panel-2);
    border: 1px solid var(--c-border);
    border-radius: 9px;
  }

  .mode-tab {
    font-family: var(--c-font-disp);
    font-size: 13px;
    font-weight: 600;
    border: none;
    background: transparent;
    color: var(--c-ink-soft);
    cursor: pointer;
    padding: 7px 16px;
    border-radius: 6px;
    transition: all .12s;
  }

  .mode-tab:hover { color: var(--c-ink); }

  .mode-tab.active {
    background: var(--c-accent);
    color: var(--c-accent-ink);
    box-shadow: 0 1px 4px var(--c-accent-soft);
  }

  .optimizer-main {
    flex: 1;
    display: flex;
    flex-direction: column;
    min-height: 0;
    overflow: hidden;
  }

  .universe-main {
    flex: 1;
    display: flex;
    flex-direction: column;
    min-height: 0;
    overflow: hidden;
  }

  .universe-left {
    display: flex;
    flex-direction: column;
    gap: 14px;
    min-height: 0;
    overflow-y: auto;
    flex: 1 1 32%;
    min-width: 250px;
  }

  .universe-detail-panel {
    display: flex;
    flex-direction: column;
    justify-content: flex-start;
    gap: 8px;
    padding: 0;
    min-height: 120px;
  }

  .table-card {
    overflow: hidden;
    padding: 0;
    display: flex;
    flex-direction: column;
    min-height: 0;
    flex: 1 1 auto;
  }
  .table-card :global(.table-wrap) {
    flex: 1 1 auto;
    min-height: 0;
    display: flex;
    flex-direction: column;
  }
  .table-card :global(.table-scroll) {
    flex: 1 1 auto;
    min-height: 0;
    overflow: auto;
  }

  .history-card {
    display: flex;
    flex-direction: column;
    overflow: hidden;
    min-height: var(--c-radius-lg);
    flex: 1 1 auto;
  }

  .best-universe-inline {
    font-family: var(--c-font-mono);
    font-size: 11.5px;
    line-height: 1.7;
    color: var(--c-ink-soft);
    padding: 12px 16px;
    background: var(--c-accent-soft);
    border: 1px solid var(--c-accent-soft);
    border-radius: var(--c-radius);
  }
  .best-universe-inline strong { color: var(--c-ink); }

  .universe-run-tag {
    font-size: 11px;
    color: var(--c-ink-soft);
  }

  .toast-stack {
    position: absolute;
    top: 44px;
    right: 12px;
    z-index: 50;
    display: flex;
    flex-direction: column;
    gap: 6px;
    max-width: 360px;
  }

  .toast-item {
    padding: 8px 12px;
    font-size: 12px;
    background: var(--c-warn-soft);
    border: 0.5px solid var(--c-warn);
    border-radius: var(--c-radius-sm);
    color: var(--c-warn);
    box-shadow: 0 2px 8px var(--c-shadow-sm);
  }

  .optimizer-meta {
    flex: 0 0 auto;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 12px 22px;
    font-family: var(--c-font-mono);
    font-size: 12px;
    color: var(--c-ink-faint);
    background: var(--c-panel);
    border-bottom: 1px solid var(--c-border);
  }
  .optimizer-meta .n { color: var(--c-accent); font-weight: 700; font-family: var(--c-font-disp); font-size: 14px; }

  .optimizer-time {
    color: var(--c-ink-soft);
    font-weight: 500;
  }

  .cancelled-tag {
    color: var(--c-neg);
    font-weight: 500;
  }

  .optimizer-error {
    flex: 0 0 auto;
    padding: 8px 12px;
    font-size: 12px;
    color: var(--c-neg);
    background: var(--c-neg-soft);
    border-bottom: 0.5px solid var(--c-border);
  }

  .optimizer-split {
    flex: 1;
    display: flex;
    flex-direction: column;
    gap: 14px;
    padding: 14px 22px;
    min-height: 0;
    overflow: hidden;
  }

  .opt-body {
    flex: 1;
    display: flex;
    gap: 14px;
    min-height: 0;
    overflow: hidden;
  }

  .optimizer-left {
    display: flex;
    flex-direction: column;
    min-height: 0;
    overflow-y: auto;
    border-right: none;
    gap: 8px;
    flex: 1 1 32%;
    min-width: 250px;
  }

  .opt-col-right {
    display: flex;
    flex-direction: column;
    min-height: 0;
    flex: 1 1 68%;
    min-width: 0;
    gap: 8px;
  }

  .panel-title {
    flex: 0 0 auto;
    font-family: var(--c-font-disp);
    font-size: 11px;
    font-weight: 600;
    text-transform: uppercase;
    letter-spacing: .08em;
    color: var(--c-ink-faint);
    padding: 2px 2px 0;
  }

  .optimizer-chart-panel {
    min-height: 120px;
    display: flex;
    flex-direction: column;
    min-width: 0;
    overflow: hidden;
  }

  .optimizer-history-panel {
    flex: 1 1 auto;
    min-height: 0;
    overflow: hidden;
    display: flex;
    flex-direction: column;
  }

  .universe-log {
    flex: 0 0 auto;
    border-bottom: 0.5px solid var(--c-border);
    max-height: 140px;
    display: flex;
    flex-direction: column;
    background: var(--c-warn-soft);
  }

  .universe-log-head {
    flex: 0 0 auto;
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 4px 10px;
    font-size: 10px;
    text-transform: uppercase;
    letter-spacing: 0.04em;
    color: var(--c-warn);
    background: var(--c-warn-soft);
  }

  .log-clear {
    border: none;
    background: transparent;
    color: var(--c-neg);
    font-size: 10px;
    cursor: pointer;
    padding: 0 2px;
  }

  .universe-log-body {
    overflow-y: auto;
    padding: 4px 10px;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .log-row {
    display: flex;
    gap: 6px;
    font-size: 11px;
    line-height: 1.35;
  }

  .log-sym {
    font-weight: 600;
    color: var(--c-ink);
    flex-shrink: 0;
  }

  .log-reason { color: var(--c-neg); }

  .symbol-wrap { position: relative; }

  .symbol-btn {
    font-family: var(--c-font-mono);
    font-size: 13px;
    font-weight: 600;
    padding: 7px 12px;
    border: 1px solid var(--c-border);
    border-radius: 9px;
    background: var(--c-panel-2);
    cursor: pointer;
    display: flex;
    align-items: center;
    gap: 4px;
    color: var(--c-ink);
  }
  .chevron { font-size: 10px; color: var(--c-ink-faint); }

  .symbol-dropdown {
    position: absolute;
    top: calc(100% + 4px);
    left: 0;
    background: var(--c-panel);
    border: 1px solid var(--c-border);
    border-radius: 8px;
    padding: 4px;
    min-width: 180px;
    z-index: 100;
    box-shadow: var(--c-shadow-md);
    max-height: 260px;
    overflow-y: auto;
  }

  .symbol-search {
    width: 100%;
    box-sizing: border-box;
    margin-bottom: 4px;
    padding: 6px 10px;
    font-size: 12px;
    border: 1px solid var(--c-border);
    border-radius: 6px;
    outline: none;
  }

  .symbol-search:focus {
    border-color: var(--c-accent);
    box-shadow: 0 0 0 3px var(--c-accent-soft);
  }

  .symbol-item {
    display: block;
    width: 100%;
    text-align: left;
    padding: 6px 10px;
    font-size: 13px;
    border: none;
    background: transparent;
    cursor: pointer;
    border-radius: 6px;
  }
  .symbol-item:hover { background: var(--c-panel-2); }

  .symbol-empty { padding: 8px 10px; font-size: 12px; color: var(--c-ink-faint); }

  .tf-group {
    display: flex;
    gap: 2px;
    padding: 3px;
    background: var(--c-panel-2);
    border: 1px solid var(--c-border);
    border-radius: 9px;
  }

  .tf-btn {
    font-family: var(--c-font-mono);
    font-size: 12px;
    font-weight: 600;
    padding: 7px 11px;
    border: 1px solid transparent;
    border-radius: 6px;
    background: transparent;
    color: var(--c-ink-soft);
    cursor: pointer;
  }
  .tf-btn.active {
    background: var(--c-accent);
    color: var(--c-accent-ink);
  }

  .tool-btn {
    width: 30px;
    height: 30px;
    display: flex;
    align-items: center;
    justify-content: center;
    border: 1px solid transparent;
    border-radius: 8px;
    background: transparent;
    color: var(--c-ink-soft);
    cursor: pointer;
    padding: 0;
    flex-shrink: 0;
    transition: all .12s;
  }

  .tool-btn:hover {
    background: var(--c-panel-2);
    color: var(--c-ink);
  }

  .tool-btn.active {
    background: var(--c-accent-soft);
    color: var(--c-accent);
    border-color: var(--c-accent);
  }

  .theme-toggle {
    margin-left: auto;
  }

  /* ── Chart ── */
  .chart-area {
    flex: 1;
    min-height: 120px;
    position: relative;
    overflow: hidden;
    background: var(--c-panel);
    border: 1px solid var(--c-border);
    border-radius: var(--c-radius-lg);
    margin: 14px 22px;
  }

  .panel-splitter {
    flex: 0 0 8px;
    cursor: ns-resize;
    background: var(--c-border-soft);
    border-top: 0.5px solid var(--c-border);
    border-bottom: 0.5px solid var(--c-border);
    touch-action: none;
    transition: background 0.15s;
  }

  .panel-splitter:hover,
  .panel-splitter:active {
    background: var(--c-accent-soft);
  }

  .chart-overlay {
    position: absolute;
    inset: 0;
    display: flex;
    align-items: center;
    justify-content: center;
    font-size: 13px;
    color: var(--c-ink-faint);
    background: var(--c-panel);
    z-index: 10;
    pointer-events: none;
  }
  .chart-overlay.chart-error { color: var(--c-neg); }

  /* Неблокирующий индикатор расчёта — маленькая пилюля сверху по центру,
     не перекрывает графики/кнопки/таймфреймы. */
  .calc-badge {
    position: absolute;
    top: 12px;
    left: 50%;
    transform: translateX(-50%);
    z-index: 12;
    display: flex;
    align-items: center;
    gap: 6px;
    font-size: 12px;
    font-weight: 600;
    color: var(--c-accent);
    background: var(--c-accent-soft);
    border: 1px solid var(--c-accent);
    border-radius: 999px;
    padding: 5px 14px;
    pointer-events: none;
  }

  /* ── Bottom panel (tabs) ── */
  .bottom-panel {
    flex: 0 0 auto;
    display: flex;
    flex-direction: column;
    min-height: 0;
    overflow: hidden;
    border-top: none;
  }

  .eq-tabs {
    flex: 0 0 auto;
    display: flex;
    align-items: center;
    gap: 4px;
    padding: 6px 10px;
    border-bottom: 1px solid var(--c-border);
    background: var(--c-panel);
    border-radius: var(--c-radius-lg) var(--c-radius-lg) 0 0;
  }

  .bottom-tab {
    display: flex;
    align-items: center;
    gap: 5px;
    padding: 7px 12px;
    font-family: var(--c-font-disp);
    font-size: 12.5px;
    font-weight: 600;
    color: var(--c-ink-soft);
    background: transparent;
    border: none;
    border-radius: 7px;
    cursor: pointer;
    transition: all .12s;
  }

  .bottom-tab:hover {
    color: var(--c-ink);
  }

  .bottom-tab.active {
    background: var(--c-accent-soft);
    color: var(--c-accent);
  }

  .bottom-tab.violet {
    color: var(--c-accent);
  }

  .tab-count {
    font-family: var(--c-font-mono);
    font-size: 10px;
    color: var(--c-ink-soft);
    background: var(--c-border-soft);
    padding: 1px 6px;
    border-radius: 9px;
    font-weight: 400;
  }

  .bottom-tab.active .tab-count {
    background: var(--c-panel);
    color: var(--c-accent);
  }

  .eq-stack {
    position: relative;
    display: flex;
    flex-direction: column;
    height: 100%;
    min-height: 0;
    background: var(--c-panel);
    border: 1px solid var(--c-border);
    border-radius: var(--c-radius-lg);
    margin: 14px 22px;
    overflow: hidden;
  }

  .eq-charts {
    position: relative;
    flex: 1;
    min-height: 0;
    display: grid;
    grid-template-rows: 2fr 1fr 2fr;
    padding: 8px 0 6px;
  }

  .eq-trades {
    flex: 1;
    min-height: 0;
    overflow: hidden;
  }

  .hidden {
    display: none;
  }

  .eq-row, .exp-row, .dd-row {
    position: relative;
    overflow: hidden;
    min-height: 0;
  }

  .exp-row, .dd-row {
    border-top: 1px solid var(--c-border);
  }

  .xhair-date {
    position: absolute;
    bottom: 4px;
    left: 50%;
    transform: translateX(-50%);
    z-index: 5;
    font-family: var(--c-font-disp);
    font-size: 12px;
    font-weight: 700;
    color: var(--c-accent-ink);
    background: var(--c-accent);
    border-radius: 4px;
    padding: 3px 14px;
    pointer-events: none;
    letter-spacing: 0.06em;
    box-shadow: var(--c-shadow-sm);
    white-space: nowrap;
  }

  .eq-label {
    position: absolute;
    top: 3px;
    left: 10px;
    font-family: var(--c-font-disp);
    font-size: 10.5px;
    color: var(--c-ink-faint);
    font-weight: 600;
    text-transform: uppercase;
    letter-spacing: 0.06em;
    pointer-events: none;
    z-index: 1;
  }

  .dd-label {
    position: absolute;
    top: 3px;
    left: 10px;
    font-family: var(--c-font-disp);
    font-size: 10.5px;
    color: var(--c-neg);
    font-weight: 600;
    text-transform: uppercase;
    letter-spacing: 0.06em;
    pointer-events: none;
    z-index: 1;
  }

  .exp-label {
    position: absolute;
    top: 3px;
    left: 10px;
    font-family: var(--c-font-disp);
    font-size: 10.5px;
    color: var(--c-accent);
    font-weight: 600;
    text-transform: uppercase;
    letter-spacing: 0.06em;
    pointer-events: none;
    z-index: 1;
  }

  .eq-charts :global(.chart-wrap),
  .eq-trades :global(.chart-wrap) {
    flex: 1;
    min-height: 0;
  }

  .main :global(.metrics-bar) {
    flex: 0 0 auto;
    border-top: 1px solid var(--c-border);
  }
</style>
