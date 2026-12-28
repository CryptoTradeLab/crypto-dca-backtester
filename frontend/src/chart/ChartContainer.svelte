<script lang="ts">
  // ChartContainer.svelte — свечной график (Lightweight Charts 4)

  import { onMount, createEventDispatcher } from 'svelte'
  import {
    createChart,
    CrosshairMode,
    type CandlestickData,
    type IChartApi,
    type ISeriesApi,
    type LineData,
  } from 'lightweight-charts'
  import { fetchCandles, type ChartTimeframe } from './data_provider'
  import { attachTradeTriangles, attachExchangeTriangles, type TradeTrianglesPrimitive } from './TradeMarkers'
  import { focusVisibleBarsAtEnd, toChartTime } from './chart_time'
  import {
    computeMeasure,
    drawRuler,
    pointerToPoint,
    type RulerMeasure,
    type RulerPoint,
  } from './ruler_tool'
  import { type SmaFilterConfig, type TradeMarker } from '../services/core_client'
  import { loadUiPrefs, patchUiPrefs } from '../services/ui_prefs'
  import { cssVar } from '../theme'
  import type { UTCTimestamp } from 'lightweight-charts'

  // Цвета графика зависят от темы и заданы CSS-переменными в tokens.css
  // (Lightweight Charts читает их из JS-опций, а не из CSS).
  function chartTextColor() { return cssVar('--c-chart-text') || '#888' }
  function chartGridColor() { return cssVar('--c-chart-grid') || 'rgba(0,0,0,0.06)' }
  function chartCrossColor() { return cssVar('--c-chart-crosshair') || 'rgba(120,120,120,0.5)' }
  function candleUpColor() { return cssVar('--c-pos') || '#16A34A' }
  function candleDownColor() { return cssVar('--c-neg') || '#DC2626' }

  function reapplyChartTheme() {
    if (!chart) return
    try {
      chart.applyOptions({
        layout: { textColor: chartTextColor() },
        grid: { vertLines: { color: chartGridColor() }, horzLines: { color: chartGridColor() } },
        crosshair: { vertLine: { color: chartCrossColor() }, horzLine: { color: chartCrossColor() } },
      })
      candleSeries?.applyOptions({
        upColor: candleUpColor(),
        downColor: candleDownColor(),
        borderUpColor: candleUpColor(),
        borderDownColor: candleDownColor(),
        wickUpColor: candleUpColor(),
        wickDownColor: candleDownColor(),
      })
    } catch (e) {
      console.warn('Не удалось обновить тему графика:', e)
    }
  }

  interface Props {
    symbol: string
    timeframe?: ChartTimeframe
    showMarkers?: boolean
    rulerActive?: boolean
    tradeMarkers?: TradeMarker[]
    /// Маркеры реальной торговли (биржи) — рисуются оранжевыми кружками
    /// поверх свечей бэктеста для визуальной сверки входов/выходов.
    exchangeMarkers?: TradeMarker[]
    /// Время (сек) сделки, к которой нужно подвести график.
    /// Применяется только ПОСЛЕ загрузки свечей, чтобы не вешать Lightweight Charts.
    focusSec?: number | null
    smaFilter?: SmaFilterConfig | null
    startTime?: number
    endTime?: number
    /// 'auto' — показывать последние бары (TradingView Auto, по умолчанию).
    /// 'full' — показывать ВЕСЬ диапазон startTime..endTime (используется
    /// после бэктеста, чтобы график охватывал период прогона, а не только
    /// последнюю неделю, и crosshair по equity работал по всему периоду).
    fitMode?: 'auto' | 'full'
    onChartReady?: (chart: IChartApi, series: ISeriesApi<'Candlestick'>) => void
  }

  let {
    symbol,
    timeframe = '1m',
    showMarkers = true,
    rulerActive = false,
    tradeMarkers = [],
    exchangeMarkers = [],
    focusSec = null,
    smaFilter = null,
    // По умолчанию показываем последние 90 дней — это ускоряет первую
    // загрузку (читаются только 3 месячных parquet-файла вместо года).
    startTime = Date.now() - 90 * 86_400_000,
    endTime = Date.now(),
    fitMode = 'auto',
    onChartReady,
  }: Props = $props()

  let container: HTMLDivElement
  let rulerCanvas = $state<HTMLCanvasElement>()
  let chart: IChartApi | null = null
  let candleSeries: ISeriesApi<'Candlestick'> | null = null
  let smaLineSeries: ISeriesApi<'Line'> | null = null
  let tradeTriangles: TradeTrianglesPrimitive | null = null
  let exchangeTriangles: TradeTrianglesPrimitive | null = null
  let hasData = $state(false)
  let loadError = $state<string | null>(null)
  let lastLoadedData: CandlestickData<UTCTimestamp>[] = []
  let resizeDebounce: ReturnType<typeof setTimeout> | null = null
  let rangeSaveDebounce: ReturnType<typeof setTimeout> | null = null
  /** Ключ последней успешной загрузки — не грузить повторно без смены параметров */
  let loadedKey = ''
  let showScrollBtn = $state(false)
  let rulerAnchor: RulerPoint | null = $state(null)
  let rulerPreview: RulerPoint | null = $state(null)
  let rulerMeasure: RulerMeasure | null = $state(null)
  let rulerDragging = $state(false)
  const dispatch = createEventDispatcher()

  const AUTO_VISIBLE_BARS = 300
  const MIN_SAVED_VISIBLE_BARS = 30

  function loadKey(): string {
    const smaKey = smaFilter?.enabled
      ? `sma=${smaFilter.length}:${smaFilter.shift_pct}`
      : 'sma=off'
    return `${symbol}|${timeframe}|${startTime}|${endTime}|m=${tradeMarkers.length}|show=${showMarkers}|${smaKey}`
  }

  function periodRangeSec(): { fromSec: number; toSec: number } {
    return {
      fromSec: toChartTime(startTime) as number,
      toSec: toChartTime(endTime) as number,
    }
  }

  function resolveLoadRange(): { fromSec: number; toSec: number } {
    const { fromSec, toSec } = periodRangeSec()
    // Полный период формы — иначе при chartEnd > последней свечи остаётся 1–2 бара
    return { fromSec, toSec }
  }

  function estimateVisibleBars(
    fromSec: number,
    toSec: number,
    data: CandlestickData<UTCTimestamp>[],
  ): number {
    if (data.length < 2) return data.length
    const span = Math.max(1, toSec - fromSec)
    const totalSpan = (data[data.length - 1].time as number) - (data[0].time as number)
    const avgBarSec = Math.max(1, totalSpan / (data.length - 1))
    return span / avgBarSec
  }

  function tryRestoreSavedRange(data: CandlestickData<UTCTimestamp>[]): boolean {
    if (!chart || data.length === 0) return false

    const saved = loadUiPrefs()
    if (
      saved?.visibleFrom == null ||
      saved?.visibleTo == null ||
      saved.symbol !== symbol ||
      saved.timeframe !== timeframe
    ) {
      return false
    }

    const from = saved.visibleFrom as number
    const to = saved.visibleTo as number
    const dataFrom = data[0].time as number
    const dataTo = data[data.length - 1].time as number

    if (from < dataFrom || to > dataTo + 86_400) return false
    if (estimateVisibleBars(from, to, data) < MIN_SAVED_VISIBLE_BARS) return false

    try {
      chart.timeScale().setVisibleRange({
        from: from as UTCTimestamp,
        to: to as UTCTimestamp,
      })
      return true
    } catch {
      return false
    }
  }

  async function loadOnce(fit: boolean) {
    if (!candleSeries) return

    const key = loadKey()
    const cached = key === loadedKey && lastLoadedData.length > 0

    if (cached) {
      refreshTriangles()
      return
    }

    const { fromSec, toSec } = resolveLoadRange()
    if (fromSec >= toSec) return

    const from_ts = Math.floor(fromSec * 1000)
    const to_ts = Math.ceil(toSec * 1000)
    console.log('[CHART DEBUG] loadOnce', symbol, 'from=', new Date(from_ts).toISOString(), 'to=', new Date(to_ts).toISOString(), 'tf=', timeframe)

    try {
      loadError = null
      const data = await fetchCandles(symbol, from_ts, to_ts, timeframe)
      if (data.length === 0) {
        candleSeries.setData([])
        lastLoadedData = []
        loadedKey = ''
        hasData = false
        clearSmaLine()
        refreshTriangles()
        loadError = 'No candles for the selected period'
        return
      }

      candleSeries.setData(data)
      lastLoadedData = data
      loadedKey = key
      hasData = true
      applySmaLine(data)

      if (fit && chart) {
        applyVisibleRange(data)
      }
      refreshTriangles()
      updateScrollBtnVisibility()

      // Подвести график к сделке, по которой кликнули в таблице (только
      // после загрузки свечей — иначе setVisibleRange вешает график).
      if (focusSec != null && chart) {
        try {
          chart.timeScale().setVisibleRange({
            from: (focusSec - 3 * 24 * 3600) as UTCTimestamp,
            to: (focusSec + 3 * 24 * 3600) as UTCTimestamp,
          })
        } catch (e) {
          console.warn('Не удалось подвести график к сделке:', e)
        }
      }
    } catch (e) {
      hasData = false
      loadError = e instanceof Error ? e.message : String(e)
      console.error('Candle load error:', e)
    }
  }

  function applyVisibleRange(data: CandlestickData<UTCTimestamp>[]) {
    if (!chart || data.length === 0) return

    if (tryRestoreSavedRange(data)) {
      updateScrollBtnVisibility()
      return
    }

    // После бэктеста хотим видеть ВЕСЬ период прогона, а не последние бары,
    // иначе crosshair по equity (окт-июль) упирается в край видимого окна.
    if (fitMode === 'full') {
      try {
        chart.timeScale().setVisibleRange({
          from: toChartTime(startTime) as UTCTimestamp,
          to: toChartTime(endTime) as UTCTimestamp,
        })
      } catch {
        chart.timeScale().fitContent()
      }
      updateScrollBtnVisibility()
      return
    }

    focusVisibleBarsAtEnd(chart, data, AUTO_VISIBLE_BARS)
  }

  function ensureSmaLineSeries(): ISeriesApi<'Line'> | null {
    if (!chart) return null
    if (!smaLineSeries) {
      smaLineSeries = chart.addLineSeries({
        color: cssVar('--c-accent') || '#D6A552',
        lineWidth: 2,
        priceLineVisible: false,
        lastValueVisible: false,
      })
    }
    return smaLineSeries
  }

  function clearSmaLine() {
    if (chart && smaLineSeries) {
      chart.removeSeries(smaLineSeries)
    }
    smaLineSeries = null
  }

  function applySmaLine(data: CandlestickData<UTCTimestamp>[]) {
    if (!smaFilter?.enabled || smaFilter.length <= 0 || data.length === 0) {
      clearSmaLine()
      return
    }

    const series = ensureSmaLineSeries()
    if (!series) return

    const length = Math.max(1, Math.floor(smaFilter.length))
    const shift = 1.0 + smaFilter.shift_pct / 100.0
    const values: number[] = []
    const lineData: LineData<UTCTimestamp>[] = []
    let sum = 0

    for (const bar of data) {
      const ohlc4 = (bar.open + bar.high + bar.low + bar.close) / 4
      values.push(ohlc4)
      sum += ohlc4

      if (values.length > length) {
        sum -= values.shift() ?? 0
      }

      if (values.length === length) {
        lineData.push({
          time: bar.time,
          value: (sum / length) * shift,
        })
      }
    }

    series.setData(lineData)
  }

  function autoFitBars() {
    if (!chart || lastLoadedData.length === 0) return
    focusVisibleBarsAtEnd(chart, lastLoadedData, AUTO_VISIBLE_BARS)
    updateScrollBtnVisibility()
  }

  function updateScrollBtnVisibility() {
    if (!chart || lastLoadedData.length === 0) {
      showScrollBtn = false
      return
    }
    const range = chart.timeScale().getVisibleLogicalRange()
    if (!range) {
      showScrollBtn = false
      return
    }
    showScrollBtn = range.to < lastLoadedData.length - 0.5
  }

  function scrollToLatestBar() {
    if (!chart) return
    chart.timeScale().scrollToPosition(0, true)
    updateScrollBtnVisibility()
  }

  function persistVisibleRange() {
    if (!chart) return
    const range = chart.timeScale().getVisibleRange()
    if (!range) return
    patchUiPrefs({
      symbol,
      timeframe,
      chartStart: startTime,
      chartEnd: endTime,
      visibleFrom: range.from as number,
      visibleTo: range.to as number,
    })
  }

  function scheduleRangeSave() {
    if (rangeSaveDebounce) clearTimeout(rangeSaveDebounce)
    rangeSaveDebounce = setTimeout(persistVisibleRange, 300)
  }

  function refreshTriangles() {
    if (!candleSeries) return
    tradeTriangles = attachTradeTriangles(
      candleSeries,
      tradeTriangles,
      tradeMarkers,
      showMarkers,
      timeframe,
    )
    tradeTriangles?.updateAllViews()
    exchangeTriangles = attachExchangeTriangles(
      candleSeries,
      exchangeTriangles,
      exchangeMarkers,
      exchangeMarkers.length > 0,
      timeframe,
    )
    exchangeTriangles?.updateAllViews()
  }

  function scheduleResizeFit() {
    if (resizeDebounce) clearTimeout(resizeDebounce)
    resizeDebounce = setTimeout(() => {
      if (chart && lastLoadedData.length > 0) {
        applyVisibleRange(lastLoadedData)
      }
      redrawRuler()
    }, 150)
  }

  function syncRulerCanvasSize() {
    if (!rulerCanvas || !container) return
    const w = container.clientWidth
    const h = container.clientHeight
    if (w <= 0 || h <= 0) return
    const dpr = window.devicePixelRatio || 1
    rulerCanvas.width = Math.round(w * dpr)
    rulerCanvas.height = Math.round(h * dpr)
    rulerCanvas.style.width = `${w}px`
    rulerCanvas.style.height = `${h}px`
    const ctx = rulerCanvas.getContext('2d')
    if (ctx) ctx.setTransform(dpr, 0, 0, dpr, 0, 0)
  }

  function redrawRuler() {
    if (!chart || !candleSeries || !rulerCanvas) return
    syncRulerCanvasSize()
    const ctx = rulerCanvas.getContext('2d')
    if (!ctx) return
    drawRuler(ctx, chart, candleSeries, lastLoadedData, rulerMeasure, rulerPreview, rulerAnchor)
  }

  function clearRuler() {
    rulerAnchor = null
    rulerPreview = null
    rulerMeasure = null
    rulerDragging = false
    redrawRuler()
  }

  function setRulerChartInteraction(active: boolean) {
    if (!chart) return
    chart.applyOptions({
      handleScroll: !active,
      handleScale: !active,
    })
  }

  // New interaction model:
  // - First click (press+release) sets the anchor point.
  // - Moving mouse shows preview (while anchor set and measure not computed).
  // - Second click (press+release) sets the end point and computes the measure.
  // - The measure persists until any click anywhere in the app clears it (and notifies parent).
  function onRulerPointerUp(e: PointerEvent) {
    if (!rulerActive || !chart || !candleSeries) return
    e.preventDefault()
    const rect = container.getBoundingClientRect()
    const point = pointerToPoint(chart, candleSeries, e.clientX - rect.left, e.clientY - rect.top)
    if (!point) return

    // First click: set anchor
    if (!rulerAnchor) {
      rulerAnchor = point
      rulerPreview = point
      rulerMeasure = null
      rulerDragging = false
      redrawRuler()
      return
    }

    // Second click: compute final measure
    if (rulerAnchor && !rulerMeasure) {
      rulerPreview = point
      rulerMeasure = computeMeasure(rulerAnchor, rulerPreview, lastLoadedData)
      rulerDragging = false
      redrawRuler()
      return
    }
  }

  function onRulerPointerMove(e: PointerEvent) {
    if (!rulerAnchor || rulerMeasure || !chart || !candleSeries) return
    const rect = container.getBoundingClientRect()
    const point = pointerToPoint(chart, candleSeries, e.clientX - rect.left, e.clientY - rect.top)
    if (!point) return
    rulerPreview = point
    redrawRuler()
  }

  function onDocumentPointerDown(e: PointerEvent) {
    // If a measure is visible, any click anywhere should clear it and notify parent to toggle icon off.
    if (rulerMeasure != null) {
      clearRuler()
      dispatch('rulerclear')
    }
  }

  onMount(() => {
    chart = createChart(container, {
      autoSize: true,
      layout: { background: { color: 'transparent' }, textColor: chartTextColor(), attributionLogo: false },
      grid: {
        vertLines: { color: chartGridColor() },
        horzLines: { color: chartGridColor() },
      },
      watermark: {
        visible: false,
      },
      crosshair: { mode: CrosshairMode.Normal, vertLine: { color: chartCrossColor() }, horzLine: { color: chartCrossColor() } },
      timeScale: { timeVisible: true, secondsVisible: false, rightOffset: 0 },
    })

    candleSeries = chart.addCandlestickSeries({
      upColor: candleUpColor(),
      downColor: candleDownColor(),
      borderUpColor: candleUpColor(),
      borderDownColor: candleDownColor(),
      wickUpColor: candleUpColor(),
      wickDownColor: candleDownColor(),
      // 4 знака после запятой на оси цены (по умолчанию библиотека
      // сжимает до 2, что неудобно для низкобюджетных пар).
      priceFormat: { type: 'price', precision: 4, minMove: 0.0001 },
    })

    onChartReady?.(chart, candleSeries)
    loadOnce(true)

    chart.timeScale().subscribeVisibleLogicalRangeChange(() => {
      updateScrollBtnVisibility()
      scheduleRangeSave()
      redrawRuler()
    })

    const ro = new ResizeObserver(() => {
      scheduleResizeFit()
      redrawRuler()
    })
    ro.observe(container)
    document.addEventListener('pointerdown', onDocumentPointerDown)
    document.addEventListener('themechange', reapplyChartTheme)

    return () => {
      ro.disconnect()
      document.removeEventListener('pointerdown', onDocumentPointerDown)
      document.removeEventListener('themechange', reapplyChartTheme)
      if (resizeDebounce) clearTimeout(resizeDebounce)
      if (rangeSaveDebounce) clearTimeout(rangeSaveDebounce)
      chart?.remove()
      chart = null
      candleSeries = null
      smaLineSeries = null
      tradeTriangles = null
    }
  })

  $effect(() => {
    symbol
    timeframe
    startTime
    endTime
    showMarkers
    tradeMarkers.length
    smaFilter?.enabled
    smaFilter?.length
    smaFilter?.shift_pct
    if (candleSeries) loadOnce(true)
  })

  $effect(() => {
    smaFilter
    if (lastLoadedData.length > 0) {
      applySmaLine(lastLoadedData)
    }
  })

  $effect(() => {
    showMarkers
    tradeMarkers
    exchangeMarkers
    refreshTriangles()
  })

  // Подвести график к сделке, когда меняется focusSec и свечи уже загружены
  // (повторный клик по другой строке без перезагрузки графика).
  $effect(() => {
    const ts = focusSec
    if (ts == null || !chart || lastLoadedData.length === 0) return
    try {
      chart.timeScale().setVisibleRange({
        from: (ts - 3 * 24 * 3600) as UTCTimestamp,
        to: (ts + 3 * 24 * 3600) as UTCTimestamp,
      })
    } catch (e) {
      console.warn('Не удалось подвести график к сделке:', e)
    }
  })

  $effect(() => {
    setRulerChartInteraction(rulerActive)
    if (!rulerActive) {
      clearRuler()
      return
    }
    queueMicrotask(() => redrawRuler())
  })

  $effect(() => {
    rulerMeasure
    rulerPreview
    rulerAnchor
    redrawRuler()
  })
</script>

<div class="chart-wrap">
  <div class="chart-container" bind:this={container}></div>
  {#if rulerActive}
    <canvas
      class="ruler-overlay"
      bind:this={rulerCanvas}
      aria-hidden="true"
      onpointerup={onRulerPointerUp}
      onpointermove={onRulerPointerMove}
      onpointercancel={onRulerPointerUp}
    ></canvas>
  {/if}
  <div class="chart-toolbar">
    <button
      type="button"
      class="chart-tool-btn"
      onclick={autoFitBars}
      aria-label="Auto scale"
      title="Auto (300 bars)"
    >A</button>
    {#if showScrollBtn}
      <button
        type="button"
        class="chart-tool-btn"
        onclick={scrollToLatestBar}
        aria-label="Go to latest bar"
        title="To latest bar"
      >
        <svg viewBox="0 0 24 24" width="14" height="14" aria-hidden="true">
          <path fill="currentColor" d="M8 5v14l11-7z" />
          <path fill="currentColor" d="M4 5v14h2V5z" />
        </svg>
      </button>
    {/if}
  </div>
  {#if loadError}
    <div class="chart-hint">{loadError}</div>
  {:else if !hasData}
    <div class="chart-hint">Loading candles...</div>
  {/if}
</div>

<style>
  .chart-wrap {
    position: relative;
    width: 100%;
    height: 100%;
    min-height: 0;
  }

  .chart-container {
    width: 100%;
    height: 100%;
    min-height: 0;
  }

  .chart-hint {
    position: absolute;
    inset: 0;
    display: flex;
    align-items: center;
    justify-content: center;
    font-size: 13px;
    color: var(--c-ink-faint);
    pointer-events: none;
  }

  .chart-toolbar {
    position: absolute;
    right: 62px;
    bottom: 36px;
    z-index: 5;
    display: flex;
    gap: 4px;
  }

  .chart-tool-btn {
    width: 28px;
    height: 28px;
    display: flex;
    align-items: center;
    justify-content: center;
    border: 1px solid var(--c-border);
    border-radius: var(--c-radius-xs);
    background: var(--c-panel);
    color: var(--c-ink-soft);
    cursor: pointer;
    box-shadow: var(--c-shadow-sm);
    transition: background 0.15s, color 0.15s;
    font-size: 12px;
    font-weight: 600;
    padding: 0;
  }

  .chart-tool-btn:hover {
    background: var(--c-card-hover);
    color: var(--c-ink);
  }

  .ruler-overlay {
    position: absolute;
    inset: 0;
    z-index: 4;
    cursor: crosshair;
    touch-action: none;
  }
</style>
