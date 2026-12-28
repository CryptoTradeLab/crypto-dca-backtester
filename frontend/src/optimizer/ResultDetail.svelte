<script lang="ts">
  import type { OptimizerConfig } from './optimizer_client'

  interface Props {
    config: OptimizerConfig | null
    elapsedMs?: number | null
    totalCombinations?: number | null
    cancelled?: boolean
  }

  let {
    config,
    elapsedMs = null,
    totalCombinations = null,
    cancelled = false,
  }: Props = $props()

  function fmtRange(from: number, to: number, step: number, suffix = '', decimals = 1): string {
    const f = (n: number) => n.toFixed(decimals)
    if (Math.abs(from - to) < 1e-9) return `${f(from)}${suffix}`
    return `${f(from)}–${f(to)}${suffix} ×${f(step)}`
  }

  function formatElapsed(ms: number): string {
    if (ms < 1000) return `${ms} ms`
    const sec = ms / 1000
    return sec < 60 ? `${sec.toFixed(1)} s` : `${Math.floor(sec / 60)} min ${(sec % 60).toFixed(0)} s`
  }

  const fmtM = (v: number): string => {
    const m = v / 1_000_000
    return `${m >= 100 ? Math.round(m) : m.toFixed(1)}M`
  }

  // Третья строка — рыночный фильтр (только для групповой Multi-оптимизации).
  const line3 = $derived.by<{ label: string; value: string }[]>(() => {
    const f = config?.market_filter
    if (!f) return []
    const modeLabel =
      f.mode === 'copy' ? 'copy' : f.mode === 'both' ? 'both' : 'standard'
    return [
      { label: 'MinVol', value: fmtM(f.min_volume) },
      { label: 'MaxVol', value: fmtM(f.max_volume) },
      { label: 'TopN', value: String(f.top_n) },
      { label: 'Mode', value: modeLabel },
    ]
  })

  // Каждая запись: метка (обычным) + значение (жирным).
  const line1 = $derived.by<{ label: string; value: string }[]>(() => {
    if (!config) return []
    const g = config.param_grid
    return [
      { label: 'TP', value: fmtRange(g.take_profit_pct[0], g.take_profit_pct[1], g.take_profit_pct[2], '%') },
      { label: 'BO', value: fmtRange(g.base_order_pct[0], g.base_order_pct[1], g.base_order_pct[2], '%') },
      { label: 'MaxSO', value: fmtRange(g.max_so[0], g.max_so[1], g.max_so[2], '', 0) },
    ]
  })

  const line2 = $derived.by<{ label: string; value: string }[]>(() => {
    if (!config) return []
    const g = config.param_grid
    const ranges = [
      { label: 'Step', value: fmtRange(g.so_step_pct[0], g.so_step_pct[1], g.so_step_pct[2], '%') },
      { label: 'VolScale', value: fmtRange(g.so_volume_scale[0], g.so_volume_scale[1], g.so_volume_scale[2]) },
      { label: 'StepScale', value: fmtRange(g.so_step_scale[0], g.so_step_scale[1], g.so_step_scale[2]) },
    ]

    const parts = [...ranges]
    if (totalCombinations != null) {
      parts.push({ label: 'comb', value: totalCombinations.toLocaleString() })
    }
    if (elapsedMs != null) {
      parts.push({ label: 'in', value: formatElapsed(elapsedMs) })
    }
    if (cancelled) {
      parts.push({ label: '', value: '(stopped)' })
    }
    return parts
  })
</script>

<div class="summary-banner">
  {#if config}
    <div class="summary-line">
      {#each line1 as seg, i (i)}
        <span class="param"><span class="p-label">{seg.label}:</span> <b>{seg.value}</b></span>
      {/each}
    </div>
    <div class="summary-line">
      {#each line2 as seg, i (i)}
        <span class="param"><span class="p-label">{seg.label}:</span> <b>{seg.value}</b></span>
      {/each}
    </div>
    {#if line3.length > 0}
      <div class="summary-line">
        {#each line3 as seg, i (i)}
          <span class="param"><span class="p-label">{seg.label}:</span> <b>{seg.value}</b></span>
        {/each}
      </div>
    {/if}
  {:else}
    <p class="empty">Run optimization — parameter ranges will appear here</p>
  {/if}
</div>

<style>
  .summary-banner {
    flex: 0 0 auto;
    margin: 12px 16px;
    padding: 12px 16px;
    background: var(--c-accent-soft);
    border: 1px solid var(--c-accent);
    border-radius: var(--c-radius);
    color: var(--c-ink);
    box-shadow: none;
  }

  .summary-line {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 18px;
    font-family: var(--c-font-mono);
    font-size: 11.5px;
    line-height: 1.7;
  }

  .summary-line + .summary-line { margin-top: 2px; }

  .param { white-space: nowrap; }

  .p-label { opacity: 0.7; font-weight: 500; }

  .param b { font-weight: 700; color: var(--c-ink); }

  .empty {
    margin: 0;
    font-size: 11px;
    opacity: 0.85;
  }
</style>
