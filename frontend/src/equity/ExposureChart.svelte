<script lang="ts">
  import { onMount } from 'svelte'
  import {
    createChart,
    type IChartApi,
    type ISeriesApi,
    type UTCTimestamp,
  } from 'lightweight-charts'
  import type { EquityPoint } from '../services/core_client'
  import { fitTimeRange, toChartTime } from '../chart/chart_time'
  import { baseEquityChartOptions } from './chart_options'
  import { exposureHoverAtTime, formatExposureValue } from './format'
  import { cssVar } from '../theme'

  interface Props {
    equityCurve?: EquityPoint[]
    crosshairTime?: number | null
    onChartReady?: (chart: IChartApi, series: ISeriesApi) => void
    onTimeClick?: (timeSec: number) => void
  }

  let { equityCurve = [], crosshairTime = null, onChartReady, onTimeClick }: Props = $props()

  let container: HTMLDivElement
  let chart: IChartApi | null = null
  let series: ISeriesApi<'Area'> | null = null
  let lastData: { time: UTCTimestamp; value: number }[] = []
  let hoverInfo = $state<{ date: string; value: string } | null>(null)
  let exposureScaleMax = 1

  function toSeriesData(curve: EquityPoint[]) {
    const byTime = new Map<number, { time: UTCTimestamp; value: number }>()
    for (const p of curve) {
      const time = toChartTime(p.timestamp) as number
      byTime.set(time, {
        time: time as UTCTimestamp,
        value: p.exposure_pct ?? 0,
      })
    }
    return [...byTime.values()].sort((a, b) => (a.time as number) - (b.time as number))
  }

  function applyData(curve: EquityPoint[]) {
    if (!series || !chart) return
    const data = toSeriesData(curve)
    lastData = data
    exposureScaleMax = Math.max(1, data.reduce((max, point) => Math.max(max, point.value), 0))
    if (data.length > 0) {
      series.setData(data)
      fitTimeRange(chart, data)
    } else {
      series.setData([])
    }
  }

  onMount(() => {
    chart = createChart(container, {
      autoSize: true,
      ...baseEquityChartOptions(false),
      watermark: {
        visible: false,
      },
    })

    series = chart.addAreaSeries({
      lineColor: cssVar('--c-accent') || '#966F20',
      topColor: cssVar('--c-accent-soft') || 'rgba(150,111,32,0.3)',
      bottomColor: 'rgba(0,0,0,0)',
      lineWidth: 1,
      priceLineVisible: false,
      autoscaleInfoProvider: () => ({
        priceRange: {
          minValue: 0,
          maxValue: exposureScaleMax,
        },
      }),
      priceFormat: {
        type: 'custom',
        formatter: (price: number) => formatExposureValue(price),
      },
    })

    applyData(equityCurve)
    onChartReady?.(chart, series)

    chart.subscribeClick((param) => {
      if (!param.time || !onTimeClick) return
      onTimeClick(param.time as number)
    })

    const ro = new ResizeObserver(() => {
      if (chart && lastData.length > 0) fitTimeRange(chart, lastData)
    })
    ro.observe(container)

    const onTheme = () => {
      if (!chart) return
      try {
        chart.applyOptions(baseEquityChartOptions(false))
        series?.applyOptions({
          lineColor: cssVar('--c-accent') || '#966F20',
          topColor: cssVar('--c-accent-soft') || 'rgba(150,111,32,0.3)',
          bottomColor: 'rgba(0,0,0,0)',
        })
      } catch (e) {
        console.warn('Не удалось обновить тему графика:', e)
      }
    }
    document.addEventListener('themechange', onTheme)

    return () => {
      ro.disconnect()
      document.removeEventListener('themechange', onTheme)
      chart?.remove()
      chart = null
      series = null
    }
  })

  $effect(() => {
    equityCurve
    if (series) applyData(equityCurve)
  })

  $effect(() => {
    crosshairTime
    equityCurve
    hoverInfo = exposureHoverAtTime(equityCurve, crosshairTime)
  })
</script>

<div class="chart-wrap">
  {#if hoverInfo}
    <div class="hover-tip">
      <span>{hoverInfo.date}</span>
      <span class="tip-value">{hoverInfo.value}</span>
    </div>
  {/if}
  <div class="chart-container" bind:this={container}></div>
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

  .hover-tip {
    position: absolute;
    top: 4px;
    right: 58px;
    z-index: 2;
    display: flex;
    gap: 8px;
    font-size: 10px;
    color: var(--c-ink-soft);
    pointer-events: none;
    background: var(--c-panel);
    padding: 2px 6px;
    border-radius: 4px;
  }

  .tip-value {
    color: var(--c-accent);
    font-weight: 500;
  }
</style>
