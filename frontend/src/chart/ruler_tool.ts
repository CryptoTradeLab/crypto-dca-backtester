// ruler_tool.ts — инструмент «линейка» (измерение как в TradingView)

import type { IChartApi, ISeriesApi, UTCTimestamp } from 'lightweight-charts'

export interface RulerPoint {
  time: number
  price: number
}

export interface RulerMeasure {
  start: RulerPoint
  end: RulerPoint
  barCount: number
  durationSec: number
  priceDelta: number
  priceDeltaPct: number
}

const LINE_COLOR = 'rgba(54, 84, 244, 0.85)'
const FILL_COLOR = 'rgba(54, 84, 244, 0.08)'
const LABEL_BG = 'rgba(30, 41, 59, 0.92)'
const LABEL_TEXT = '#f8fafc'

function barIndex(data: { time: UTCTimestamp }[], timeSec: number): number {
  if (data.length === 0) return 0
  let lo = 0
  let hi = data.length - 1
  while (lo < hi) {
    const mid = Math.floor((lo + hi) / 2)
    const t = data[mid].time as number
    if (t < timeSec) lo = mid + 1
    else hi = mid
  }
  return lo
}

/// Вычислить метрики измерения между двумя точками.
export function computeMeasure(
  start: RulerPoint,
  end: RulerPoint,
  data: { time: UTCTimestamp }[],
): RulerMeasure {
  const i0 = barIndex(data, start.time)
  const i1 = barIndex(data, end.time)
  const barCount = Math.abs(i1 - i0)
  const durationSec = Math.abs(end.time - start.time)
  const priceDelta = end.price - start.price
  const priceDeltaPct = start.price !== 0 ? (priceDelta / start.price) * 100 : 0
  return { start, end, barCount, durationSec, priceDelta, priceDeltaPct }
}

function formatDuration(sec: number): string {
  if (sec < 3600) return `${Math.round(sec / 60)}m`
  if (sec < 86_400) return `${(sec / 3600).toFixed(1)}h`
  const days = sec / 86_400
  return days < 10 ? `${days.toFixed(1)}d` : `${Math.round(days)}d`
}

function formatPriceDelta(delta: number, pct: number): string {
  const sign = delta >= 0 ? '+' : ''
  return `${sign}${delta.toFixed(4)} (${sign}${pct.toFixed(2)}%)`
}

/// Текст метки линейки.
export function formatRulerLabel(m: RulerMeasure): string {
  return `${m.barCount} bars, ${formatDuration(m.durationSec)}, ${formatPriceDelta(m.priceDelta, m.priceDeltaPct)}`
}

function toCoord(
  chart: IChartApi,
  series: ISeriesApi,
  point: RulerPoint,
): { x: number; y: number } | null {
  const x = chart.timeScale().timeToCoordinate(point.time as UTCTimestamp)
  const y = series.priceToCoordinate(point.price)
  if (x === null || y === null) return null
  return { x, y }
}

function drawLabel(
  ctx: CanvasRenderingContext2D,
  x: number,
  y: number,
  text: string,
): void {
  ctx.font = '11px system-ui, sans-serif'
  const padX = 6
  const padY = 4
  const w = ctx.measureText(text).width + padX * 2
  const h = 18
  let lx = x + 8
  let ly = y - h - 8
  if (lx + w > ctx.canvas.width - 4) lx = ctx.canvas.width - w - 4
  if (ly < 4) ly = y + 8

  ctx.fillStyle = LABEL_BG
  ctx.beginPath()
  ctx.roundRect(lx, ly, w, h, 3)
  ctx.fill()

  ctx.fillStyle = LABEL_TEXT
  ctx.textBaseline = 'middle'
  ctx.fillText(text, lx + padX, ly + h / 2)
}

/// Отрисовать линейку на canvas-overlay.
export function drawRuler(
  ctx: CanvasRenderingContext2D,
  chart: IChartApi,
  series: ISeriesApi,
  data: { time: UTCTimestamp }[],
  measure: RulerMeasure | null,
  previewEnd: RulerPoint | null,
  anchor: RulerPoint | null,
): void {
  ctx.clearRect(0, 0, ctx.canvas.width, ctx.canvas.height)
  if (!anchor) return

  const end = measure?.end ?? previewEnd
  if (!end) return

  const p0 = toCoord(chart, series, anchor)
  const p1 = toCoord(chart, series, end)
  if (!p0 || !p1) return

  const left = Math.min(p0.x, p1.x)
  const right = Math.max(p0.x, p1.x)
  const top = Math.min(p0.y, p1.y)
  const bottom = Math.max(p0.y, p1.y)

  ctx.fillStyle = FILL_COLOR
  ctx.fillRect(left, top, right - left, bottom - top)

  ctx.strokeStyle = LINE_COLOR
  ctx.lineWidth = 1
  ctx.setLineDash([4, 3])

  ctx.beginPath()
  ctx.moveTo(p0.x, p0.y)
  ctx.lineTo(p1.x, p1.y)
  ctx.stroke()

  ctx.beginPath()
  ctx.moveTo(p0.x, p0.y)
  ctx.lineTo(p1.x, p0.y)
  ctx.stroke()

  ctx.beginPath()
  ctx.moveTo(p1.x, p0.y)
  ctx.lineTo(p1.x, p1.y)
  ctx.stroke()

  ctx.setLineDash([])

  for (const p of [p0, p1]) {
    ctx.fillStyle = LINE_COLOR
    ctx.beginPath()
    ctx.arc(p.x, p.y, 3.5, 0, Math.PI * 2)
    ctx.fill()
  }

  const m = measure ?? computeMeasure(anchor, end, data)
  drawLabel(ctx, p1.x, p1.y, formatRulerLabel(m))
}

/// Координаты клика → time/price на графике.
export function pointerToPoint(
  chart: IChartApi,
  series: ISeriesApi,
  x: number,
  y: number,
): RulerPoint | null {
  const time = chart.timeScale().coordinateToTime(x)
  const price = series.coordinateToPrice(y)
  if (time === null || price === null) return null
  return { time: time as number, price }
}
