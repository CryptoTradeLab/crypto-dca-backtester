<script lang="ts">
  // MetricsBar.svelte — строка метрик

  import { fmtPct, fmt2, fmtProfitFactor, type BacktestMetrics } from '../services/core_client'

  function fmtDur(ms?: number): string {
    if (ms == null || ms <= 0) return '–'
    const totalMin = Math.floor(ms / 60000)
    const days = Math.floor(totalMin / (60 * 24))
    const hours = Math.floor((totalMin % (60 * 24)) / 60)
    const mins = totalMin % 60
    if (days > 0) return `${days}d ${hours}h`
    if (hours > 0) return `${hours}h ${mins}m`
    return `${mins}m`
  }


  interface Props {
    metrics: BacktestMetrics | null
    liquidated?: boolean
    equityCurve?: { timestamp: number; equity: number }[]
  }

  let { metrics, liquidated = false, equityCurve = [] }: Props = $props()

  const DAY_MS = 86_400_000

  /** ROI (%) за последние `days` дней теста: рост эквити от точки «конец − days» до конца.
   *  Если тест короче окна — null (показываем «–»). */
  function roiLastDays(curve: { timestamp: number; equity: number }[], days: number): number | null {
    if (!curve || curve.length < 2) return null
    const last = curve[curve.length - 1]
    const from = last.timestamp - days * DAY_MS
    if (curve[0].timestamp > from) return null
    // последняя точка с timestamp <= from (кривая отсортирована по времени)
    let lo = 0
    let hi = curve.length - 1
    while (lo < hi) {
      const mid = (lo + hi + 1) >> 1
      if (curve[mid].timestamp <= from) lo = mid
      else hi = mid - 1
    }
    const base = curve[lo].equity
    if (!(base > 0)) return null
    return ((last.equity - base) / base) * 100
  }

  const roi180 = $derived(roiLastDays(equityCurve, 180))
  const roi90 = $derived(roiLastDays(equityCurve, 90))
</script>

<div class="metrics-bar" class:liquidated>
  {#if metrics}
    <div class="kpi hero-pos">
      <span class="kpi-label">Total ROI</span>
      <span class="kpi-value" class:pos={metrics.total_return_pct >= 0} class:neg={metrics.total_return_pct < 0}>
        {fmtPct(metrics.total_return_pct)}
      </span>
    </div>
    <div class="kpi">
      <span class="kpi-label">ROI 180d</span>
      <span class="kpi-value" class:pos={roi180 != null && roi180 >= 0} class:neg={roi180 != null && roi180 < 0}>
        {roi180 == null ? '–' : fmtPct(roi180)}
      </span>
    </div>
    <div class="kpi">
      <span class="kpi-label">ROI 90d</span>
      <span class="kpi-value" class:pos={roi90 != null && roi90 >= 0} class:neg={roi90 != null && roi90 < 0}>
        {roi90 == null ? '–' : fmtPct(roi90)}
      </span>
    </div>
    <div class="kpi hero-neg">
      <span class="kpi-label">Max Drawdown</span>
      <span class="kpi-value neg">-{fmt2(metrics.max_drawdown_pct)}%</span>
    </div>
    <div class="kpi">
      <span class="kpi-label">Max DD Dur</span>
      <span class="kpi-value">{fmtDur(metrics.max_dd_duration_ms)}</span>
    </div>
    <div class="kpi">
      <span class="kpi-label">Trades</span>
      <span class="kpi-value">{metrics.total_trades}</span>
    </div>
    <div class="kpi">
      <span class="kpi-label">Avg Time</span>
      <span class="kpi-value">{fmt2(metrics.avg_trade_duration_min / 60)} h</span>
    </div>
    <div class="kpi">
      <span class="kpi-label">Max Time</span>
      <span class="kpi-value">{fmt2(metrics.max_trade_duration_min / 60 / 24)} d</span>
    </div>
    <div class="kpi">
      <span class="kpi-label">Win Rate</span>
      <span class="kpi-value" class:pos={metrics.win_rate_pct >= 50}>
        {fmt2(metrics.win_rate_pct)}%
      </span>
    </div>
    <div class="kpi">
      <span class="kpi-label">Profit Factor</span>
      <span class="kpi-value" class:pos={metrics.profit_factor >= 1}>
        {fmtProfitFactor(metrics.profit_factor)}
      </span>
    </div>
    <div class="kpi">
      <span class="kpi-label">Commission</span>
      <span class="kpi-value neg">{fmt2(metrics.total_commission)}</span>
    </div>
    <div class="kpi">
      <span class="kpi-label">Funding</span>
      <span class="kpi-value neg">{fmt2(metrics.total_funding)}</span>
    </div>
  {:else}
    <div class="empty">Run a backtest to see metrics</div>
  {/if}
</div>

<style>
  .metrics-bar {
    display: grid;
    grid-template-columns: repeat(12, minmax(0, 1fr));
    gap: 8px;
    padding: 14px 22px;
    background: var(--c-panel);
    border-bottom: 1px solid var(--c-border);
  }

  .metrics-bar.liquidated {
    background: var(--c-neg-soft);
    border-bottom: 1px solid var(--c-neg);
  }

  .empty {
    grid-column: 1 / -1;
    font-size: 18px;
    color: var(--c-ink-faint);
    text-align: center;
  }

  /* Hero-карточки (Total ROI / Max Drawdown) с градиентной заливкой, как в макете. */
  .kpi.hero-pos {
    background: linear-gradient(180deg, var(--c-pos-soft), var(--c-panel) 65%);
    border: 1px solid var(--c-pos-border);
    border-radius: var(--c-radius-md);
    padding: 10px 12px;
  }
  .kpi.hero-neg {
    background: linear-gradient(180deg, var(--c-neg-soft), var(--c-panel) 65%);
    border: 1px solid var(--c-neg-border);
    border-radius: var(--c-radius-md);
    padding: 10px 12px;
  }
</style>
