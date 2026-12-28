// crosshair_sync.ts — синхронизация crosshair между графиками

import {
  MismatchDirection,
  type IChartApi,
  type ISeriesApi,
  type MouseEventParams,
  type Time,
} from 'lightweight-charts'

export interface ChartPeer {
  chart: IChartApi
  series: ISeriesApi
}

function readPrice(data: unknown): number | null {
  if (!data || typeof data !== 'object') return null
  const d = data as Record<string, unknown>
  if (typeof d.value === 'number') return d.value
  if (typeof d.close === 'number') return d.close
  return null
}

/// Цена серии в точке time (на графике-получателе)
function priceAtTime(chart: IChartApi, series: ISeriesApi, time: Time): number | null {
  const x = chart.timeScale().timeToCoordinate(time)
  if (x === null) return null
  const logical = chart.timeScale().coordinateToLogical(x)
  if (logical === null) return null
  const idx = Math.round(logical as number)
  for (const dir of [
    MismatchDirection.None,
    MismatchDirection.NearestLeft,
    MismatchDirection.NearestRight,
  ]) {
    const price = readPrice(series.dataByIndex(idx, dir))
    if (price !== null) return price
  }
  return null
}

/// Guard против петли обратной связи: программный set/clearCrosshairPosition
/// на графике-получателе синхронно триггерит его собственный
/// subscribeCrosshairMove. Без этого флага очистка перекрестия на свечном
/// графике (когда время вне его видимого диапазона, напр. на ТФ 1m) каскадом
/// стирала перекрестие на equity/drawdown. Флаг общий для всех подписок.
let syncing = false

/// Синхронизировать вертикальную линию crosshair между графиками
export function syncCrosshair(
  source: IChartApi,
  _sourceSeries: ISeriesApi,
  targets: ChartPeer[],
  onTime?: (timeSec: number | null) => void,
) {
  source.subscribeCrosshairMove((param: MouseEventParams) => {
    // Событие вызвано нашим же setCrosshairPosition/clearCrosshairPosition
    // на другом графике — игнорируем, чтобы не запустить каскадную очистку.
    if (syncing) return
    syncing = true
    try {
      if (!param.time) {
        targets.forEach(({ chart }) => chart.clearCrosshairPosition())
        onTime?.(null)
        return
      }
      const time = param.time as Time
      onTime?.(time as number)
      for (const { chart, series } of targets) {
        try {
          const price = priceAtTime(chart, series, time)
          if (price !== null) {
            chart.setCrosshairPosition(price, time, series)
          } else {
            chart.clearCrosshairPosition()
          }
        } catch {
          chart.clearCrosshairPosition()
        }
      }
    } finally {
      syncing = false
    }
  })
}
