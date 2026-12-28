<script lang="ts">
  // Sidebar — общая левая панель. Ширина фиксирована (var(--sidebar-w)),
  // содержимое меняется по режиму: параметры стратегии / оптимизатора /
  // вселенной, либо навигация настроек.

  import GridBotParams from './forms/GridBotParams.svelte'
  import OptimizerParams from './optimizer/OptimizerParams.svelte'
  import UniverseParams from './universe/UniverseParams.svelte'
  import NavPanel, { type SettingsSection } from './settings/NavPanel.svelte'

  import type { GridBotConfig } from './services/core_client'

  interface Props {
    mode: 'backtest' | 'optimizer' | 'universe' | 'settings'
    symbol: string
    backtestRunning: boolean
    backtestSeed?: GridBotConfig
    backtestError?: string | null
    lastBacktestElapsedMs?: number | null
    optimizerRunning: boolean
    universeRunning: boolean
    optimizerProgress: unknown
    optimizerResult?: { elapsed_ms?: number; total_runs?: number } | null
    universeProgress: unknown
    optimizerSeed?: import('./optimizer/optimizer_client').OptimizerConfig | null
    onrun?: (config: GridBotConfig) => void
    onoptimize?: () => void
    onoptimizeUniverse?: () => void
    onrunstrategy?: (config: GridBotConfig) => void
  }

  let {
    mode,
    symbol,
    backtestRunning,
    backtestSeed,
    backtestError,
    lastBacktestElapsedMs,
    optimizerRunning,
    universeRunning,
    optimizerProgress,
    optimizerResult,
    universeProgress,
    optimizerSeed = null,
    section = $bindable('data' as SettingsSection),
    onrun,
    onoptimize,
    onoptimizeUniverse,
    onrunstrategy,
  }: Props = $props()
</script>

<aside class="sidebar-slot">
  <div class="brand">

    <div class="brand-mark">Q</div>
    <div class="brand-text">
      <div class="brand-name">Quantis Lab</div>
      <div class="brand-sub">Backtesting Engine</div>
    </div>
  </div>

  {#if mode === 'settings'}
    <NavPanel bind:section />
  {:else if mode === 'backtest'}
    <GridBotParams
      symbol={symbol}
      running={backtestRunning}
      error={backtestError ?? null}
      seed={backtestSeed}
      lastElapsedMs={lastBacktestElapsedMs}
      onrun={onrun}
    />
  {:else if mode === 'optimizer'}
    <OptimizerParams
      bind:symbol={symbol}
      running={optimizerRunning}
      disabled={universeRunning}
      progress={optimizerProgress}
      lastElapsedMs={optimizerResult?.elapsed_ms ?? null}
      lastRunCount={optimizerResult?.total_runs ?? null}
      seedConfig={optimizerSeed}
      onrun={onoptimize}
    />
    {:else if mode === 'universe'}
    <UniverseParams
      running={universeRunning}
      optimizerBusy={optimizerRunning}
      progress={universeProgress}
      seedConfig={optimizerSeed}
      onrun={onoptimizeUniverse}
    />
  {/if}
</aside>

<style>
  .sidebar-slot {
    display: flex;
    flex-direction: column;
    height: 100%;
    background: var(--c-chrome);
    border-right: 1px solid var(--c-border);
    padding: 0 18px 18px;
  }

  .brand {
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 10px;
    height: 52px;
    padding: 0 2px;
    border-bottom: 1px solid var(--c-border-soft);
    margin-bottom: 12px;
  }

  .brand-mark {
    width: 30px;
    height: 30px;
    border-radius: var(--c-radius-sm);
    background: var(--c-accent);
    display: flex;
    align-items: center;
    justify-content: center;
    color: var(--c-accent-ink);
    font-family: var(--c-font-disp);
    font-weight: 700;
    font-size: 13px;
    flex: 0 0 auto;
  }

  .brand-text { display: flex; flex-direction: column; line-height: 1.2; }

  .brand-name {
    font-family: var(--c-font-disp);
    font-weight: 700;
    font-size: 15px;
    letter-spacing: -0.01em;
    color: var(--c-ink);
  }

  .brand-sub { font-size: 10.5px; color: var(--c-ink-faint); margin-top: 1px; }
</style>
