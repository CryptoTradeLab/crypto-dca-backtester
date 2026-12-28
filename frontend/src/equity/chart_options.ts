import { CrosshairMode, type DeepPartial, type ChartOptions } from 'lightweight-charts'
import { cssVar } from '../theme'

const SCALE_WIDTH = 54

/// Цвета графиков (текст осей, сетка, crosshair) зависят от темы и заданы
/// CSS-переменными в tokens.css (обе темы), т.к. Lightweight Charts читает
/// их из JS-опций, а не из CSS. Читаем актуальные значения через getComputedStyle.
function chartColors() {
  const text = cssVar('--c-chart-text') || '#888'
  const grid = cssVar('--c-chart-grid') || 'rgba(0,0,0,0.06)'
  const cross = cssVar('--c-chart-crosshair') || 'rgba(120,120,120,0.5)'
  return { text, grid, cross }
}

export function baseEquityChartOptions(showTimeScale: boolean): DeepPartial<ChartOptions> {
  const { text, grid, cross } = chartColors()
  return {
    layout: { background: { color: 'transparent' }, textColor: text, attributionLogo: false },
    grid: {
      vertLines: { color: grid },
      horzLines: { color: grid },
    },
    rightPriceScale: {
      visible: true,
      borderVisible: false,
      minimumWidth: SCALE_WIDTH,
      scaleMargins: { top: 0.12, bottom: showTimeScale ? 0.05 : 0.08 },
    },
    leftPriceScale: { visible: false },
    timeScale: {
      visible: showTimeScale,
      timeVisible: showTimeScale,
      secondsVisible: false,
      borderVisible: false,
      rightOffset: 0,
    },
    crosshair: {
      mode: CrosshairMode.Normal,
      vertLine: { labelVisible: showTimeScale, width: 1, color: cross },
      horzLine: { labelVisible: true, width: 1, color: cross },
    },
    handleScroll: false,
    handleScale: false,
    localization: {
      dateFormat: 'dd.MM.yyyy',
    },
  }
}

/// Dual-axis risk panel: exposure (left) + drawdown inverted (right)
export function riskPanelChartOptions(showTimeScale: boolean): DeepPartial<ChartOptions> {
  const { text, grid, cross } = chartColors()
  const margins = { top: 0.12, bottom: showTimeScale ? 0.05 : 0.08 }
  return {
    layout: { background: { color: 'transparent' }, textColor: text, attributionLogo: false },
    grid: {
      vertLines: { color: grid },
      horzLines: { color: grid },
    },
    rightPriceScale: {
      visible: true,
      borderVisible: false,
      minimumWidth: SCALE_WIDTH,
      invertScale: true,
      scaleMargins: margins,
    },
    leftPriceScale: {
      visible: true,
      borderVisible: false,
      minimumWidth: SCALE_WIDTH,
      scaleMargins: margins,
    },
    timeScale: {
      visible: showTimeScale,
      timeVisible: showTimeScale,
      secondsVisible: false,
      borderVisible: false,
      rightOffset: 0,
    },
    crosshair: {
      mode: CrosshairMode.Normal,
      vertLine: { labelVisible: showTimeScale, width: 1, color: cross },
      horzLine: { labelVisible: true, width: 1, color: cross },
    },
    handleScroll: false,
    handleScale: false,
    localization: {
      dateFormat: 'dd.MM.yyyy',
    },
  }
}
