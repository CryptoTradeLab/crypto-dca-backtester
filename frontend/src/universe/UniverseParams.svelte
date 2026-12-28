<script lang="ts">
  import { getExchange } from '../services/exchange'
  import { dateToTs } from '../services/core_client'
  import {
    countCombinations,
    stopOptimizer,
    type OptimizationTarget,
    type OptimizerConfig,
  } from '../optimizer/optimizer_client'
  import {
    getUniverse,
    type MultiOptimizerConfig,
    type SymbolMeta,
    formatLiquidity,
    type UniverseMode,
    type UniverseProgress,
    type UniverseReject,
  } from './universe_client'

  interface Props {
    running: boolean
    optimizerBusy: boolean
    progress: UniverseProgress | null
    onrun: (config: MultiOptimizerConfig) => void | Promise<void>
    /** Последний запущенный базовый конфиг — восстанавливает поля при возврате. */
    seedConfig?: OptimizerConfig | null
  }

  let { running, optimizerBusy, progress, onrun, seedConfig = null }: Props = $props()

  function rng(
    grid: [number, number, number] | undefined,
    fb: [number, number, number],
  ): [number, number, number] {
    if (!grid) return fb
    const [a, b, c] = grid
    if (a == null || b == null || c == null) return fb
    return [a, b, c]
  }
  function maybe<T>(v: T | undefined | null, fb: T): T {
    return v == null ? fb : v
  }
  function tsToDateStr(ts: number | undefined, fb: string): string {
    if (!ts) return fb
    return new Date(ts).toISOString().split('T')[0]
  }

  const seed = seedConfig
  const g = seed?.param_grid
  const rf = seed?.rsi_filter
  const smf = seed?.sma_filter
  const pf = seed?.pump_filter

  // Объём вводится в миллионах USDT/24h (0.2 = 200k, 1 = 1 млн, 1000 = 1 млрд)
  let min_volume_m = $state(1)
  let max_volume_m = $state(1000)
  let top_n = $state(20)
  let mode: UniverseMode = $state('standard')

  let previewSymbols: string[] = $state([])
  let symbolMeta: Record<string, SymbolMeta> = $state({})
  let rejected: UniverseReject[] = $state([])
  let listLoading = $state(false)
  let listError: string | null = $state(null)
  let sidebarTab: 'market' | 'config' = $state('market')

  let tp_from = $state(rng(g?.take_profit_pct, [0.5, 3.0, 0.5])[0])
  let tp_to = $state(rng(g?.take_profit_pct, [0.5, 3.0, 0.5])[1])
  let tp_step = $state(rng(g?.take_profit_pct, [0.5, 3.0, 0.5])[2])
  let bo_from = $state(rng(g?.base_order_pct, [5.0, 10.0, 1.0])[0])
  let bo_to = $state(rng(g?.base_order_pct, [5.0, 10.0, 1.0])[1])
  let bo_step = $state(rng(g?.base_order_pct, [5.0, 10.0, 1.0])[2])
  let so_from = $state(rng(g?.max_so, [20, 20, 5])[0])
  let so_to = $state(rng(g?.max_so, [20, 20, 5])[1])
  let so_step = $state(rng(g?.max_so, [20, 20, 5])[2])
  let step_from = $state(rng(g?.so_step_pct, [1.0, 1.0, 0.5])[0])
  let step_to = $state(rng(g?.so_step_pct, [1.0, 1.0, 0.5])[1])
  let step_step = $state(rng(g?.so_step_pct, [1.0, 1.0, 0.5])[2])
  let vscale_from = $state(rng(g?.so_volume_scale, [1.2, 1.5, 0.1])[0])
  let vscale_to = $state(rng(g?.so_volume_scale, [1.2, 1.5, 0.1])[1])
  let vscale_step = $state(rng(g?.so_volume_scale, [1.2, 1.5, 0.1])[2])
  let sscale_from = $state(rng(g?.so_step_scale, [1.0, 1.1, 0.1])[0])
  let sscale_to = $state(rng(g?.so_step_scale, [1.0, 1.1, 0.1])[1])
  let sscale_step = $state(rng(g?.so_step_scale, [1.0, 1.1, 0.1])[2])

  let date_from = $state(tsToDateStr(seed?.start_time, '2025-10-12'))
  let date_to = $state(tsToDateStr(seed?.end_time, '2026-06-20'))
  let initial_balance = $state(maybe(seed?.initial_balance, 1000))
  let commission_pct = $state(maybe(seed?.commission_pct, 0.1))
  let leverage = $state(maybe(seed?.leverage, 10))
  let target: OptimizationTarget = $state(maybe(seed?.target, 'Balanced'))
  let max_dd_input = $state(
    seed?.max_dd_limit != null && seed?.max_dd_limit != undefined && seed?.max_dd_limit > 0
      ? String(seed.max_dd_limit)
      : '',
  )
  let strategy_type: 'original' | 'with_filters' = $state(
    maybe(seed?.strategy_type, 'original'),
  )

  // Фильтры (GRID + Filters)
  const showFilters = $derived(strategy_type === 'with_filters')
  let rsi_enabled = $state(maybe(rf?.enabled, false))
  let rsi_length = $state(maybe(rf?.length, 7))
  let rsi_source: 'close' | 'ohlc4' = $state(maybe(rf?.source, 'close'))
  let rsi_long_threshold = $state(maybe(rf?.long_threshold, 30))
  let rsi_short_threshold = $state(maybe(rf?.short_threshold, 70))
  let sma_enabled = $state(maybe(smf?.enabled, false))
  let sma_length = $state(maybe(smf?.length, 6))
  let sma_shift_pct = $state(maybe(smf?.shift_pct, 0))
  let pump_enabled = $state(maybe(pf?.enabled, false))
  let pump_window_hours = $state(maybe(pf?.window_hours, 24))
  let pump_threshold_pct = $state(maybe(pf?.threshold_pct, 30))
  let pump_pause_hours = $state(maybe(pf?.pause_hours, 24))

  const totalCombinations = $derived(
    countCombinations(tp_from, tp_to, tp_step) *
      countCombinations(bo_from, bo_to, bo_step) *
      countCombinations(so_from, so_to, so_step) *
      countCombinations(step_from, step_to, step_step) *
      countCombinations(vscale_from, vscale_to, vscale_step) *
      countCombinations(sscale_from, sscale_to, sscale_step),
  )

  const tooMany = $derived(totalCombinations > 50_000)
  const paramsInvalid = $derived(totalCombinations === 0 || tooMany)
  const totalWork = $derived(previewSymbols.length * totalCombinations)
  const runDisabled = $derived(
    running || optimizerBusy || listLoading || previewSymbols.length === 0 || paramsInvalid,
  )

  // Объём в USDT (миллионы × 1e6)
  const min_volume = $derived(Math.max(0, min_volume_m) * 1_000_000)
  const max_volume = $derived(Math.max(0, max_volume_m) * 1_000_000)

  function parseNum(raw: string | number | null | undefined): number | null {
    const v = String(raw ?? '').trim().replace(',', '.')
    if (v === '') return null
    const n = Number(v)
    return Number.isFinite(n) && n > 0 ? n : null
  }

  function runMaxDdLimit(): number | null {
    return parseNum(max_dd_input)
  }

  function buildBaseConfig(): OptimizerConfig {
    return {
      symbol: previewSymbols[0] ?? 'BTCUSDT',
      initial_balance,
      commission_pct,
      leverage,
      start_time: dateToTs(date_from),
      end_time: dateToTs(date_to) + 86_400_000 - 1,
      target,
      max_dd_limit: runMaxDdLimit(),
      top_k_cache: 5,
      save_full_result: false,
      strategy_type,
      rsi_filter: {
        enabled: rsi_enabled,
        length: Number(rsi_length) || 7,
        source: rsi_source,
        long_threshold: Number(rsi_long_threshold) || 30,
        short_threshold: Number(rsi_short_threshold) || 70,
      },
      sma_filter: {
        enabled: sma_enabled,
        length: Number(sma_length) || 6,
        shift_pct: Number(sma_shift_pct) || 0,
      },
      pump_filter: {
        enabled: pump_enabled,
        pump_window_hours: Number(pump_window_hours) || 24,
        pump_threshold_pct: Number(pump_threshold_pct) || 30,
        pause_hours: Number(pump_pause_hours) || 24,
      },
      param_grid: {
        take_profit_pct: [tp_from, tp_to, tp_step],
        base_order_pct: [bo_from, bo_to, bo_step],
        max_so: [so_from, so_to, so_step],
        so_step_pct: [step_from, step_to, step_step],
        so_volume_scale: [vscale_from, vscale_to, vscale_step],
        so_step_scale: [sscale_from, sscale_to, sscale_step],
      },
    }
  }

  function removePreviewSymbol(sym: string) {
    if (running) return
    previewSymbols = previewSymbols.filter((s) => s !== sym)
    if (previewSymbols.length === 0) {
      listError = 'List is empty — refresh the filter or add tickers'
    } else {
      listError = null
    }
  }

  async function handleRefresh() {
    if (listLoading || running) return
    listLoading = true
    listError = null
    try {
      const result = await getUniverse({
        min_volume,
        max_volume,
        top_n,
        mode,
      })
      previewSymbols = result.symbols
      symbolMeta = result.meta ?? {}
      rejected = result.rejected
      if (previewSymbols.length === 0) {
        listError = 'List is empty — loosen the filter or increase top-N'
      }
    } catch (e: unknown) {
      listError = e instanceof Error ? e.message : String(e)
      previewSymbols = []
      rejected = []
    } finally {
      listLoading = false
    }
  }

  async function handleRun() {
    if (runDisabled) return
    const config: MultiOptimizerConfig = {
      symbols: [...previewSymbols],
      universe_run_id: crypto.randomUUID(),
      base: buildBaseConfig(),
      market_filter: { min_volume, max_volume, top_n, mode },
      symbol_meta: symbolMeta,
    }
    await onrun(config)
  }

  function phaseLabel(phase: UniverseProgress['phase']): string {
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
</script>

<aside class="sidebar">
  <header class="sb-head">
    <span class="sb-title">Multi</span>
  </header>

  <div class="tab-bar">
    <button type="button" class="tab-btn" class:active={sidebarTab === 'market'} onclick={() => (sidebarTab = 'market')}>Market</button>
    <button type="button" class="tab-btn" class:active={sidebarTab === 'config'} onclick={() => (sidebarTab = 'config')}>Parameters</button>
  </div>

  <div class="params">
    {#if sidebarTab === 'market'}
    <section class="group-body">
      <div class="group-label">market filter</div>
<label class="field">
        <span>Min volume (m USDT, median 30d)</span>
        <input type="number" class="input" bind:value={min_volume_m} min="0" step="0.1" disabled={running} />
      </label>
      <label class="field">
        <span>Max volume (m USDT, median 30d)</span>
        <input type="number" class="input" bind:value={max_volume_m} min="0" step="0.1" disabled={running} />
      </label>
      <label class="field">
        <span>Top-N (CoinGecko rank, 0 = all)</span>
        <input type="number" class="input" bind:value={top_n} min="0" max="1000" step="1" disabled={running} />
      </label>
      <label class="field">
        <span>Copy trading</span>
        <select class="select-input" bind:value={mode} disabled={running}>
          <option value="standard">Standard (all)</option>
          {#if getExchange() === 'bybit'}<option value="copy">Copy-trading only</option>{/if}
        </select>
      </label>
      <button
        type="button"
        class="refresh-btn"
        onclick={() => void handleRefresh()}
        disabled={listLoading || running}
        aria-busy={listLoading}
      >
        {#if listLoading}
          ⏳ Refreshing…
        {:else}
          ↻ Refresh list
        {/if}
      </button>
      {#if listError}
        <p class="hint warn">{listError}</p>
      {/if}
    </section>

    {#if previewSymbols.length > 0}
      <section class="group-body preview">
        <div class="group-label">preview ({previewSymbols.length})</div>
        <div class="symbol-list">
          {#each previewSymbols as sym, i}
            <span class="sym-chip">
              <button
                type="button"
                class="sym-remove"
                aria-label="Remove {sym}"
                disabled={running}
                onclick={() => removePreviewSymbol(sym)}
              >×</button>
              <span class="sym-label" title="Market cap rank / median daily volume">{i + 1}. {sym}{#if symbolMeta[sym]} <span class="sym-liq">{formatLiquidity(symbolMeta[sym])}</span>{/if}</span>
            </span>
          {/each}
        </div>
      </section>

      {#if rejected.length > 0}
        <section class="group-body rejected-section">
          <details class="rejected" open>
            <summary>Rejected ({rejected.length})</summary>
            <ul>
              {#each rejected as item}
                <li>{item.reason}</li>
              {/each}
            </ul>
          </details>
        </section>
      {/if}
    {/if}
    {/if}

    {#if sidebarTab === 'config'}
    <section class="group-body">
      <div class="group-label">strategy</div>
      <select class="select-input" bind:value={strategy_type} disabled={running}>
        <option value="original">DCA</option>
        <option value="with_filters">DCA + Filters</option>
      </select>
    </section>

      <section class="group-body">
        <div class="group-label">take profit %</div>
        <div class="param-range">
          <input type="number" class="input" bind:value={tp_from} step="0.1" disabled={running} />
          <span>—</span>
          <input type="number" class="input" bind:value={tp_to} step="0.1" disabled={running} />
          <input type="number" class="input step-in" bind:value={tp_step} step="0.1" disabled={running} />
        </div>
      </section>
      <section class="group-body">
        <div class="group-label">base order %</div>
        <div class="param-range">
          <input type="number" class="input" bind:value={bo_from} step="0.1" disabled={running} />
          <span>—</span>
          <input type="number" class="input" bind:value={bo_to} step="0.1" disabled={running} />
          <input type="number" class="input step-in" bind:value={bo_step} step="0.1" disabled={running} />
        </div>
      </section>
      <section class="group-body">
        <div class="group-label">max safety orders</div>
        <div class="param-range">
          <input type="number" class="input" bind:value={so_from} step="1" disabled={running} />
          <span>—</span>
          <input type="number" class="input" bind:value={so_to} step="1" disabled={running} />
          <input type="number" class="input step-in" bind:value={so_step} step="1" disabled={running} />
        </div>
      </section>
      <section class="group-body">
        <div class="group-label">so step %</div>
        <div class="param-range">
          <input type="number" class="input" bind:value={step_from} step="0.1" disabled={running} />
          <span>—</span>
          <input type="number" class="input" bind:value={step_to} step="0.1" disabled={running} />
          <input type="number" class="input step-in" bind:value={step_step} step="0.1" disabled={running} />
        </div>
      </section>
      <section class="group-body">
        <div class="group-label">volume scale</div>
        <div class="param-range">
          <input type="number" class="input" bind:value={vscale_from} step="0.1" disabled={running} />
          <span>—</span>
          <input type="number" class="input" bind:value={vscale_to} step="0.1" disabled={running} />
          <input type="number" class="input step-in" bind:value={vscale_step} step="0.1" disabled={running} />
        </div>
      </section>
      <section class="group-body">
        <div class="group-label">step scale</div>
        <div class="param-range">
          <input type="number" class="input" bind:value={sscale_from} step="0.1" disabled={running} />
          <span>—</span>
          <input type="number" class="input" bind:value={sscale_to} step="0.1" disabled={running} />
          <input type="number" class="input step-in" bind:value={sscale_step} step="0.1" disabled={running} />
        </div>
      </section>
    {/if}

    {#if sidebarTab === 'config'}
      {#if showFilters}
        <!-- RSI filter -->
        <section class="group-body">
          <div class="filter-head">
            <div class="group-label" style="margin:0">RSI filter</div>
            <label class="toggle">
              <input
                type="checkbox"
                checked={rsi_enabled}
                onchange={(e) => (rsi_enabled = (e.currentTarget as HTMLInputElement).checked)}
              />
              <span>{rsi_enabled ? 'on' : 'off'}</span>
            </label>
          </div>
          {#if rsi_enabled}
            <label class="field" style="margin-top:6px">
              <span>Length</span>
              <input type="number" class="input" bind:value={rsi_length} min="2" step="1" disabled={running} />
            </label>
            <label class="field" style="margin-top:6px">
              <span>Source</span>
              <select class="select-input" bind:value={rsi_source} disabled={running}>
                <option value="close">Close</option>
                <option value="ohlc4">OHLC4</option>
              </select>
            </label>
            <div class="row2" style="margin-top:6px">
              <label class="field">
                <span>Long threshold</span>
                <input type="number" class="input" bind:value={rsi_long_threshold} min="0" max="100" step="1" disabled={running} />
              </label>
              <label class="field">
                <span>Short threshold</span>
                <input type="number" class="input" bind:value={rsi_short_threshold} min="0" max="100" step="1" disabled={running} />
              </label>
            </div>
          {/if}
        </section>

        <!-- SMA filter -->
        <section class="group-body">
          <div class="filter-head">
            <div class="group-label" style="margin:0">SMA OHLC4 filter</div>
            <label class="toggle">
              <input
                type="checkbox"
                checked={sma_enabled}
                onchange={(e) => (sma_enabled = (e.currentTarget as HTMLInputElement).checked)}
              />
              <span>{sma_enabled ? 'on' : 'off'}</span>
            </label>
          </div>
          {#if sma_enabled}
            <div class="row2" style="margin-top:6px">
              <label class="field">
                <span>Length</span>
                <input type="number" class="input" bind:value={sma_length} min="1" step="1" disabled={running} />
              </label>
              <label class="field">
                <span>Shift %</span>
                <input type="number" class="input" bind:value={sma_shift_pct} step="0.1" disabled={running} />
              </label>
            </div>
          {/if}
        </section>

        <!-- Pump filter -->
        <section class="group-body">
          <div class="filter-head">
            <div class="group-label" style="margin:0">Pump filter</div>
            <label class="toggle">
              <input
                type="checkbox"
                checked={pump_enabled}
                onchange={(e) => (pump_enabled = (e.currentTarget as HTMLInputElement).checked)}
              />
              <span>{pump_enabled ? 'on' : 'off'}</span>
            </label>
          </div>
          {#if pump_enabled}
            <label class="field" style="margin-top:6px">
              <span>Window (hours)</span>
              <input type="number" class="input" bind:value={pump_window_hours} min="1" step="1" disabled={running} />
            </label>
            <div class="row2" style="margin-top:6px">
              <label class="field">
                <span>Threshold (%)</span>
                <input type="number" class="input" bind:value={pump_threshold_pct} min="1" step="1" disabled={running} />
              </label>
              <label class="field">
                <span>Pause (hours)</span>
                <input type="number" class="input" bind:value={pump_pause_hours} min="1" step="1" disabled={running} />
              </label>
            </div>
          {/if}
        </section>
      {/if}
    {/if}

    {#if sidebarTab === 'config'}
    <section class="group-body">
      <div class="group-label">period</div>
      <div class="row2">
        <label class="field">
          <span>From date</span>
          <input type="date" class="input" bind:value={date_from} disabled={running} />
        </label>
        <label class="field">
          <span>To date</span>
          <input type="date" class="input" bind:value={date_to} disabled={running} />
        </label>
      </div>
    </section>

    <section class="group-body">
      <div class="group-label">capital and commission</div>
      <div class="row2">
        <label class="field">
          <span>Balance (USDT)</span>
          <input type="number" class="input" bind:value={initial_balance} min="10" step="100" disabled={running} />
        </label>
        <label class="field">
          <span>Commission %</span>
          <input type="number" class="input" bind:value={commission_pct} min="0" step="0.01" disabled={running} />
        </label>
      </div>
      <div class="row2">
        <label class="field">
          <span>Leverage</span>
          <input type="number" class="input" bind:value={leverage} min="1" max="125" step="1" disabled={running} />
        </label>
      </div>
    </section>

    <label class="field target-field">
      <span>Criterion</span>
      <select bind:value={target} disabled={running}>
        <option value="MaxSharpe">Sharpe</option>
        <option value="MaxReturn">Return</option>
        <option value="MinDrawdown">Drawdown</option>
        <option value="Balanced">Balanced</option>
      </select>
    </label>

    <label class="field filter-field">
      <span>Max DD ≤ % (run)</span>
      <input
        type="number"
        class="input"
        bind:value={max_dd_input}
        placeholder="no limit"
        min="0"
        step="0.1"
        disabled={running}
      />
    </label>
    {/if}

    {#if sidebarTab === 'config' && previewSymbols.length > 0}
      <div class="run-summary">
        <div class="combo-row" class:warn={tooMany || totalCombinations === 0}>
          Combinations: {totalCombinations.toLocaleString()}
          {#if tooMany}
            <span class="combo-warn">(max. 50,000)</span>
          {:else if totalCombinations === 0}
            <span class="combo-warn">(check ranges)</span>
          {/if}
        </div>
        <div class="combo-row">
          Estimate: {previewSymbols.length} × {totalCombinations.toLocaleString()} =
          {totalWork.toLocaleString()} runs
        </div>
        {#if optimizerBusy}
          <p class="hint warn">Single optimizer is busy</p>
        {/if}
        <button
          type="button"
          class="btn-accent run-btn"
          class:loading={running}
          onclick={() => void handleRun()}
          disabled={runDisabled}
          aria-busy={running}
        >
          {#if running}
            ⏳ Group run…
          {:else}
            ▶ Run multi
          {/if}
        </button>
      </div>
    {/if}
  </div>

  <div class="footer">
    {#if running && progress}
      <div class="progress-lines">
        <div class="progress-line">
          {progress.symbol} {progress.symbol_index}/{progress.symbol_total}
        </div>
        <div class="progress-line">
          {phaseLabel(progress.phase)}
          {#if progress.phase === 'downloading' && progress.total > 0}
            {progress.completed}%
          {/if}
        </div>
        {#if progress.phase === 'optimizing'}
          <div class="progress-line">
            Combinations {progress.completed}/{progress.total}
          </div>
        {/if}
      </div>
      <button type="button" class="stop-btn" onclick={() => stopOptimizer()}>
        ■ Stop
      </button>
    {/if}
  </div>
</aside>

<style>
  .sidebar {
    width: 100%;
    min-width: 0;
    display: flex;
    flex-direction: column;
    background: var(--c-chrome);
    flex: 1;
    min-height: 0;
    overflow: hidden;
  }

  .sb-head {
    padding: 8px 14px;
    border-bottom: 0.5px solid var(--c-border);
  }

  .sb-title { font-size: 13px; font-weight: 500; }

  .tab-bar {
    display: flex;
    gap: 4px;
    padding: 6px 10px;
    border-bottom: 0.5px solid var(--c-border);
    background: var(--c-input-bg);
  }

  .tab-btn {
    flex: 1;
    padding: 5px 6px;
    font-size: 11px;
    border: 0.5px solid var(--c-border);
    border-radius: 6px;
    background: var(--c-input-bg);
    color: var(--c-ink-soft);
    cursor: pointer;
  }

  .tab-btn.active {
    background: var(--c-accent);
    color: #fff;
    border-color: var(--c-accent);
  }

  .params {
    padding: 8px 12px;
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  .params section {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  .field {
    display: flex;
    flex-direction: column;
    gap: 4px;
    font-size: 12px;
    color: var(--c-ink-soft);
    margin-bottom: 6px;
  }

  .filter-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }

  .toggle {
    display: flex;
    align-items: center;
    gap: 6px;
    font-size: 11px;
    color: var(--c-ink-soft);
    cursor: pointer;
  }

  .field input,
  .select-input {
    padding: 6px 8px;
    font-size: 12px;
    border: 1px solid var(--c-border);
    border-radius: 7px;
    background: var(--c-input-bg);
  }

  .field input:focus,
  .select-input:focus {
    outline: none;
    border-color: var(--c-accent);
    box-shadow: 0 0 0 3px var(--c-accent-soft);
  }

  .field input[type='date'] {
    width: 100%;
    box-sizing: border-box;
    padding: 5px 4px;
    font-size: 11px;
    accent-color: var(--c-accent);
  }

  .refresh-btn {
    width: 100%;
    margin-top: 4px;
    padding: 7px;
    font-size: 12px;
    border: 0.5px solid var(--c-border);
    border-radius: 8px;
    background: var(--c-input-bg);
    cursor: pointer;
  }

  .refresh-btn:disabled { opacity: 0.6; cursor: not-allowed; }

  .hint { font-size: 11px; color: var(--c-ink-soft); margin-top: 4px; }
  .hint.warn { color: var(--c-neg); }

  .preview {
    display: flex;
    flex-direction: column;
    flex: 1 1 auto;
    min-height: 60px;
  }

  .preview .symbol-list {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
    overflow-y: auto;
    flex: 1 1 auto;
    min-height: 40px;
    align-content: flex-start;
  }

  .sym-chip {
    position: relative;
    display: inline-flex;
    align-items: flex-start;
    font-size: 10px;
    padding: 4px 18px 4px 6px;
    background: var(--c-border-soft);
    border-radius: 4px;
    color: var(--c-ink);
  }

  .sym-label { line-height: 1.3; }
  .sym-liq { color: var(--c-ink-faint); }

  .sym-remove {
    position: absolute;
    top: 1px;
    right: 2px;
    width: 14px;
    height: 14px;
    padding: 0;
    border: none;
    border-radius: 3px;
    background: transparent;
    color: var(--c-ink-faint);
    font-size: 11px;
    line-height: 1;
    cursor: pointer;
  }

  .sym-remove:hover:not(:disabled) {
    background: var(--c-neg-soft);
    color: var(--c-neg);
  }

  .sym-remove:disabled {
    opacity: 0.4;
    cursor: not-allowed;
  }

  .rejected {
    margin-top: 8px;
    font-size: 11px;
    color: var(--c-ink-soft);
  }

  .rejected ul {
    margin: 6px 0 0;
    padding-left: 16px;
    max-height: 100px;
    overflow-y: auto;
  }

  .param-range {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .param-range input {
    flex: 1 1 0;
    min-width: 0;
    width: 100%;
    padding: 6px 6px;
    font-size: 12px;
    border: 1px solid var(--c-border);
    border-radius: 7px;
    background: var(--c-input-bg);
    box-sizing: border-box;
  }

  .param-range input:focus {
    outline: none;
    border-color: var(--c-accent);
    box-shadow: 0 0 0 3px var(--c-accent-soft);
  }

  .param-range .step-in {
    flex: 0 0 52px;
    max-width: 52px;
  }
  .param-range span { font-size: 11px; color: var(--c-ink-faint); }

  .row2 {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 6px;
  }

  .footer {
    padding: 10px 14px;
    border-top: 0.5px solid var(--c-border);
    display: flex;
    flex-direction: column;
    gap: 8px;
    background: var(--c-input-bg);
  }

  .run-summary {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding-top: 4px;
    border-top: 0.5px solid var(--c-border);
  }

  .combo-row { font-size: 11px; color: var(--c-ink-soft); }
  .combo-row.warn { color: var(--c-neg); }
  .combo-warn { font-size: 10px; }

  .target-field select,
  .filter-field input {
    width: 100%;
    padding: 6px 8px;
    font-size: 12px;
    border: 1px solid var(--c-border);
    border-radius: 7px;
    background: var(--c-input-bg);
  }

  .target-field select:focus,
  .filter-field input:focus {
    outline: none;
    border-color: var(--c-accent);
    box-shadow: 0 0 0 3px var(--c-accent-soft);
  }

  .stop-btn {
    width: 100%;
    padding: 7px;
    font-size: 11px;
    border: 0.5px solid var(--c-border);
    border-radius: 8px;
    background: var(--c-input-bg);
    color: var(--c-neg);
    cursor: pointer;
  }

  .progress-lines {
    display: flex;
    flex-direction: column;
    gap: 2px;
    font-size: 11px;
    color: var(--c-ink);
  }

  .progress-line { line-height: 1.4; }
</style>
