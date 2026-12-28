// TradeMarkers.ts — треугольники входа/выхода на точной цене исполнения

import type { TradeMarker } from '../services/core_client'
import { alignMarkerToBar, type ChartTimeframe } from './data_provider'
import type {
  ISeriesPrimitive,
  ISeriesPrimitivePaneRenderer,
  ISeriesPrimitivePaneView,
  SeriesAttachedParameter,
  ISeriesApi,
  UTCTimestamp,
} from 'lightweight-charts'

const COLOR_ENTRY = '#3B82F6'
const COLOR_EXIT = '#9333EA'
const COLOR_LIQ = '#DC2626'
const COLOR_EXCHANGE_BUY = '#000000' // чёрный — вход (BUY), ниже на лонге
const COLOR_EXCHANGE_SELL = '#F59E0B' // жёлтый — выход (SELL), выше на лонге
const COLOR_EXCHANGE_RING = '#F5F5F5' // светлый ободок, чтобы чёрный был виден на тёмном графике
const TRI_SIZE = 7

interface TrianglePoint {
  time: UTCTimestamp
  price: number
  kind: 'entry' | 'exit' | 'liquidation' | 'exchange'
  side?: 'Buy' | 'Sell'
}

function isEntryLabel(label: string | null | undefined): boolean {
  if (!label) return false
  return label === 'BO' || label.startsWith('SO') || label === 'L0' || label.startsWith('LSO')
}

function isExitLabel(label: string | null | undefined): boolean {
  if (!label) return false
  // GridBot: "TP +1.0%" — все take-profit метки начинаются с "TP"
  return label.startsWith('TP')
}

function isLiqLabel(label: string | null | undefined): boolean {
  return label?.toLowerCase() === 'liq'
}

function tradesToTriangles(trades: TradeMarker[], timeframe: ChartTimeframe, exchange = false): TrianglePoint[] {
  if (exchange) {
    return trades.map((t) => ({
      time: alignMarkerToBar(t.timestamp, timeframe),
      price: t.price,
      kind: 'exchange' as const,
      side: t.side === 'Sell' ? 'Sell' : 'Buy',
    }))
  }
  const out: TrianglePoint[] = []
  for (const t of trades) {
    const time = alignMarkerToBar(t.timestamp, timeframe)
    if (isEntryLabel(t.label)) {
      out.push({ time, price: t.price, kind: 'entry' })
    } else if (isExitLabel(t.label)) {
      out.push({ time, price: t.price, kind: 'exit' })
    } else if (isLiqLabel(t.label)) {
      out.push({ time, price: t.price, kind: 'liquidation' })
    }
  }
  return out
}

function drawFilledTriangle(
  ctx: CanvasRenderingContext2D,
  tipX: number,
  tipY: number,
  size: number,
  kind: 'entry' | 'exit' | 'liquidation' | 'exchange',
  color: string,
): void {
  const h = size * 0.55
  const w = size
  ctx.fillStyle = color
  if (kind === 'exchange') {
    // ● кружок — маркер реальной сделки с биржи.
    // Вход (BUY) — чёрный, выход (SELL) — жёлтый (со светлым ободком).
    const isBlack = color === COLOR_EXCHANGE_BUY
    ctx.beginPath()
    ctx.arc(tipX, tipY, size * 0.5, 0, Math.PI * 2)
    ctx.fill()
    if (isBlack) {
      ctx.lineWidth = Math.max(1, size * 0.18)
      ctx.strokeStyle = COLOR_EXCHANGE_RING
      ctx.stroke()
    }
    return
  }
  ctx.beginPath()
  if (kind === 'entry') {
    // ▶ острие вправо, у левого края свечи
    ctx.moveTo(tipX, tipY)
    ctx.lineTo(tipX - w, tipY - h)
    ctx.lineTo(tipX - w, tipY + h)
  } else if (kind === 'exit') {
    // ◀ острие влево, у правого края свечи
    ctx.moveTo(tipX, tipY)
    ctx.lineTo(tipX + w, tipY - h)
    ctx.lineTo(tipX + w, tipY + h)
  } else {
    // ▼ острие вниз, по центру свечи
    ctx.moveTo(tipX, tipY)
    ctx.lineTo(tipX - w * 0.55, tipY - h)
    ctx.lineTo(tipX + w * 0.55, tipY - h)
  }
  ctx.closePath()
  ctx.fill()
}

class TrianglesRenderer implements ISeriesPrimitivePaneRenderer {
  private _points: TrianglePoint[] = []
  private _barHalf = 3

  update(points: TrianglePoint[], barHalf: number) {
    this._points = points
    this._barHalf = barHalf
  }

  draw(
    target: Parameters<ISeriesPrimitivePaneRenderer['draw']>[0],
    priceToY: (price: number) => number | null,
    timeToX: (time: UTCTimestamp) => number | null,
  ): void {
    target.useBitmapCoordinateSpace((scope) => {
      const ctx = scope.context
      const hr = scope.horizontalPixelRatio
      const vr = scope.verticalPixelRatio
      const size = TRI_SIZE * hr

      for (const p of this._points) {
        const cx = timeToX(p.time)
        const cy = priceToY(p.price)
        if (cx === null || cy === null) continue

        const tipX = (
          p.kind === 'entry' ? cx - this._barHalf
          : p.kind === 'exit' ? cx + this._barHalf
          : cx
        ) * hr
        const tipY = cy * vr
        const color =
          p.kind === 'entry' ? COLOR_ENTRY
          : p.kind === 'exit' ? COLOR_EXIT
          : p.kind === 'exchange' ? (p.side === 'Sell' ? COLOR_EXCHANGE_SELL : COLOR_EXCHANGE_BUY)
          : COLOR_LIQ
        drawFilledTriangle(ctx, tipX, tipY, size, p.kind, color)
      }
    })
  }
}

class TrianglesPaneView implements ISeriesPrimitivePaneView {
  private _renderer = new TrianglesRenderer()

  constructor(private _source: TradeTrianglesPrimitive) {}

  update(): void {
    const chart = this._source.chart()
    const barSpacing = chart?.options().timeScale?.barSpacing ?? 6
    this._renderer.update(this._source.points(), barSpacing / 2)
  }

  renderer(): ISeriesPrimitivePaneRenderer {
    const source = this._source
    const inner = this._renderer
    return {
      draw(target: Parameters<ISeriesPrimitivePaneRenderer['draw']>[0]) {
        const chart = source.chart()
        const series = source.series()
        if (!chart || !series) return
        inner.draw(
          target,
          (price) => series.priceToCoordinate(price),
          (time) => chart.timeScale().timeToCoordinate(time),
        )
      },
    }
  }

  zOrder(): 'top' {
    return 'top'
  }
}

export class TradeTrianglesPrimitive implements ISeriesPrimitive<UTCTimestamp> {
  private _points: TrianglePoint[]
  private _paneViews: TrianglesPaneView[]
  private _chart: ReturnType<SeriesAttachedParameter['chart']> | null = null
  private _series: ISeriesApi<'Candlestick'> | null = null
  private _requestUpdate: (() => void) | null = null

  constructor(trades: TradeMarker[], timeframe: ChartTimeframe, exchange = false) {
    this._points = tradesToTriangles(trades, timeframe, exchange)
    this._paneViews = [new TrianglesPaneView(this)]
  }

  points(): TrianglePoint[] {
    return this._points
  }

  chart() {
    return this._chart
  }

  series() {
    return this._series
  }

  attached(param: SeriesAttachedParameter<UTCTimestamp, 'Candlestick'>): void {
    this._chart = param.chart
    this._series = param.series
    this._requestUpdate = param.requestUpdate
    this.updateAllViews()
  }

  detached(): void {
    this._chart = null
    this._series = null
    this._requestUpdate = null
  }

  updateAllViews(): void {
    this._paneViews.forEach((v) => v.update())
    this._requestUpdate?.()
  }

  paneViews(): readonly TrianglesPaneView[] {
    return this._paneViews
  }
}

/// Подключить треугольники к свечной серии; возвращает новый primitive
export function attachTradeTriangles(
  series: ISeriesApi<'Candlestick'>,
  current: TradeTrianglesPrimitive | null,
  trades: TradeMarker[],
  show: boolean,
  timeframe: ChartTimeframe,
): TradeTrianglesPrimitive | null {
  if (current) {
    series.detachPrimitive(current)
  }
  series.setMarkers([])
  if (!show || trades.length === 0) return null
  const primitive = new TradeTrianglesPrimitive(trades, timeframe)
  series.attachPrimitive(primitive)
  return primitive
}

/// Подключить маркеры реальной торговли (биржи) поверх свечей бэктеста.
/// Отдельный цвет (оранжевый кружок), чтобы визуально отличать от
/// треугольников бэктеста. Возвращает primitive или null.
export function attachExchangeTriangles(
  series: ISeriesApi<'Candlestick'>,
  current: TradeTrianglesPrimitive | null,
  trades: TradeMarker[],
  show: boolean,
  timeframe: ChartTimeframe,
): TradeTrianglesPrimitive | null {
  if (current) {
    series.detachPrimitive(current)
  }
  if (!show || trades.length === 0) return null
  const primitive = new TradeTrianglesPrimitive(trades, timeframe, true)
  series.attachPrimitive(primitive)
  return primitive
}
