<script lang="ts">
  import { dateToTs } from '../services/core_client'
  import {
    countCombinations,
    stopOptimizer,
    type OptimizationTarget,
    type OptimizerConfig,
    type OptimizerProgress,
  } from './optimizer_client'

  interface Props {
    symbol: string
    running: boolean
    disabled?: boolean
    progress: OptimizerProgress | null
    onrun: (config: OptimizerConfig) => void | Promise<void>
    lastElapsedMs?: number | null
    lastRunCount?: number | null
    /** Последний запущенный конфиг — восстанавливает поля при возврате в оптимизатор. */
    seedConfig?: OptimizerConfig | null
  }

  let {
    symbol = $bindable(),
    running,
    disabled = false,
    progress,
    onrun,
    lastElapsedMs = null,
    lastRunCount = null,
    seedConfig = null,
  }: Props = $props()

  // Извлечь значение диапазона [from, to, step] из сид-конфига или вернуть fallback.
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
  let save_full_result = $state(maybe(seed?.save_full_result, false))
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

  function parseNum(raw: string | number | null | undefined): number | null {
    const v = String(raw ?? '').trim().replace(',', '.')
    if (v === '') return null
    const n = Number(v)
    return Number.isFinite(n) && n > 0 ? n : null
  }

  function runMaxDdLimit(): number | null {
    return parseNum(max_dd_input)
  }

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

  function formatElapsed(ms: number): string {
    if (ms < 1000) return `${ms} ms`
    const sec = ms / 1000
    return sec < 60 ? `${sec.toFixed(1)} s` : `${Math.floor(sec / 60)} min ${(sec % 60).toFixed(0)} s`
  }

  async function handleRun() {
    if (running || disabled || paramsInvalid) {
      return
    }

    let config: OptimizerConfig
    try {
      config = {
        symbol,
        initial_balance,
        commission_pct,
        leverage,
        start_time: dateToTs(date_from),
        end_time: dateToTs(date_to) + 86_400_000 - 1,
        target,
        max_dd_limit: runMaxDdLimit(),
        top_k_cache: 5,
        save_full_result,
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
    } catch (e) {
      console.error('Ошибка сборки конфига оптимизатора:', e)
      return
    }
    await onrun(config)
  }
</script>

<aside class="sidebar">

  <header class="sb-head">
    <input
      class="ticker-input"
      bind:value={symbol}
      placeholder="Ticker"
      spellcheck="false"
      autocomplete="off"
      aria-label="Ticker"
    />
  </header>

  <div class="params">

    <section class="group-body">
      <div class="group-label">strategy</div>
      <select class="select-input" bind:value={strategy_type}>
        <option value="original">DCA</option>
        <option value="with_filters">DCA + Filters</option>
      </select>
    </section>

    <section class="group-body">
      <div class="group-label">take profit %</div>
      <div class="param-range">
        <input type="number" class="input" bind:value={tp_from} placeholder="from" step="0.1" />
        <span>—</span>
        <input type="number" class="input" bind:value={tp_to} placeholder="to" step="0.1" />
        <input type="number" class="input step-in" bind:value={tp_step} placeholder="step" step="0.1" />
      </div>
    </section>

    <section class="group-body">
      <div class="group-label">base order %</div>
      <div class="param-range">
        <input type="number" class="input" bind:value={bo_from} placeholder="from" step="0.1" />
        <span>—</span>
        <input type="number" class="input" bind:value={bo_to} placeholder="to" step="0.1" />
        <input type="number" class="input step-in" bind:value={bo_step} placeholder="step" step="0.1" />
      </div>
    </section>

    <section class="group-body">
      <div class="group-label">max safety orders</div>
      <div class="param-range">
        <input type="number" class="input" bind:value={so_from} placeholder="from" step="1" />
        <span>—</span>
        <input type="number" class="input" bind:value={so_to} placeholder="to" step="1" />
        <input type="number" class="input step-in" bind:value={so_step} placeholder="step" step="1" />
      </div>
    </section>

    <section class="group-body">
      <div class="group-label">so step %</div>
      <div class="param-range">
        <input type="number" class="input" bind:value={step_from} placeholder="from" step="0.1" />
        <span>—</span>
        <input type="number" class="input" bind:value={step_to} placeholder="to" step="0.1" />
        <input type="number" class="input step-in" bind:value={step_step} placeholder="step" step="0.1" />
      </div>
    </section>

    <section class="group-body">
      <div class="group-label">volume scale</div>
      <div class="param-range">
        <input type="number" class="input" bind:value={vscale_from} placeholder="from" step="0.1" />
        <span>—</span>
        <input type="number" class="input" bind:value={vscale_to} placeholder="to" step="0.1" />
        <input type="number" class="input step-in" bind:value={vscale_step} placeholder="step" step="0.1" />
      </div>
    </section>

    <section class="group-body">
      <div class="group-label">step scale</div>
      <div class="param-range">
        <input type="number" class="input" bind:value={sscale_from} placeholder="from" step="0.1" />
        <span>—</span>
        <input type="number" class="input" bind:value={sscale_to} placeholder="to" step="0.1" />
        <input type="number" class="input step-in" bind:value={sscale_step} placeholder="step" step="0.1" />
      </div>
    </section>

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
            <input type="number" class="input" bind:value={rsi_length} min="2" step="1" />
          </label>
          <label class="field" style="margin-top:6px">
            <span>Source</span>
            <select class="select-input" bind:value={rsi_source}>
              <option value="close">Close</option>
              <option value="ohlc4">OHLC4</option>
            </select>
          </label>
          <div class="row2" style="margin-top:6px">
            <label class="field">
              <span>Long threshold</span>
              <input type="number" class="input" bind:value={rsi_long_threshold} min="0" max="100" step="1" />
            </label>
            <label class="field">
              <span>Short threshold</span>
              <input type="number" class="input" bind:value={rsi_short_threshold} min="0" max="100" step="1" />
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
              <input type="number" class="input" bind:value={sma_length} min="1" step="1" />
            </label>
            <label class="field">
              <span>Shift %</span>
              <input type="number" class="input" bind:value={sma_shift_pct} step="0.1" />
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
            <input type="number" class="input" bind:value={pump_window_hours} min="1" step="1" />
          </label>
          <div class="row2" style="margin-top:6px">
            <label class="field">
              <span>Threshold (%)</span>
              <input type="number" class="input" bind:value={pump_threshold_pct} min="1" step="1" />
            </label>
            <label class="field">
              <span>Pause (hours)</span>
              <input type="number" class="input" bind:value={pump_pause_hours} min="1" step="1" />
            </label>
          </div>
        {/if}
      </section>
    {/if}

    <section class="group-body">
      <div class="group-label">period</div>
      <div class="row2">
        <label class="field">
          <span>From date</span>
          <input type="date" class="input" bind:value={date_from} />
        </label>
        <label class="field">
          <span>To date</span>
          <input type="date" class="input" bind:value={date_to} />
        </label>
      </div>
    </section>

    <section class="group-body">
      <div class="group-label">capital and commission</div>
      <div class="row2">
        <label class="field">
          <span>Balance (USDT)</span>
          <input type="number" class="input" bind:value={initial_balance} min="10" step="100" />
        </label>
        <label class="field">
          <span>Commission %</span>
          <input type="number" class="input" bind:value={commission_pct} min="0" step="0.01" />
        </label>
      </div>
      <div class="row2">
        <label class="field">
          <span>Leverage</span>
          <input type="number" class="input" bind:value={leverage} min="1" max="125" step="1" />
        </label>
      </div>
    </section>

  </div>

  <div class="footer">
    <div class="combo-row" class:warn={tooMany || totalCombinations === 0}>
      Combinations: {totalCombinations.toLocaleString()}
      {#if tooMany}
        <span class="combo-warn">(max. 50,000)</span>
      {:else if totalCombinations === 0}
        <span class="combo-warn">(check ranges)</span>
      {/if}
    </div>

    <label class="field target-field">
      <span>Criterion</span>
      <select bind:value={target}>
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
      />
    </label>

    <label class="toggle full-result-toggle">
      <input type="checkbox" bind:checked={save_full_result} />
      <span>Save full result</span>
    </label>

    <button
      type="button"
      class="btn-accent run-btn"
      class:loading={running}
      onclick={() => void handleRun()}
      disabled={running || disabled || paramsInvalid}
      aria-busy={running}
    >
      {#if running}
        ⏳ Calculating...
      {:else}
        ▶ Run optimization
      {/if}
    </button>

    {#if running && progress}
      <div class="progress-block">
        <div class="progress-label">
          Run {progress.completed} / {progress.total}
          ({Math.round((progress.completed / progress.total) * 100)}%)
        </div>
        <div class="progress-track">
          <div
            class="progress-fill"
            style="width: {(progress.completed / progress.total) * 100}%"
          ></div>
        </div>
      </div>
      <button type="button" class="stop-btn" onclick={() => stopOptimizer()}>
        ■ Stop
      </button>
    {/if}

    {#if !running && lastElapsedMs != null && lastRunCount != null}
      <div class="last-run">
        Last run: {lastRunCount.toLocaleString()} combinations in {formatElapsed(lastElapsedMs)}
      </div>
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
    position: relative;
    z-index: 2;
    overflow-y: auto;
  }

  .sb-head {
    padding: 10px 14px;
    border-bottom: 0.5px solid var(--c-border);
  }

  .ticker-input {
    width: 100%;
    background: var(--c-input-bg);
    border: 1px solid var(--c-border);
    border-radius: var(--c-radius-sm);
    color: var(--c-ink);
    font-size: 13px;
    font-weight: 600;
    letter-spacing: 0.3px;
    padding: 6px 10px;
    text-transform: uppercase;
    outline: none;
  }
  .ticker-input:focus { border-color: var(--c-accent); }

  .params {
    padding: 10px 14px;
    flex: 0 0 auto;
    min-height: 0;
    overflow-x: hidden;
    overflow-y: visible;
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  .params section {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  .select-input {
    width: 100%;
    padding: 6px 8px;
    font-size: 12px;
    border: 1px solid var(--c-border);
    border-radius: 7px;
    background: var(--c-input-bg);
  }

  .select-input:focus {
    outline: none;
    border-color: var(--c-accent);
    box-shadow: 0 0 0 3px var(--c-accent-soft);
  }

  .param-range {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .param-range input {
    flex: 0 0 auto;
    width: 5ch;
    min-width: 0;
    padding: 6px 4px;
    font-size: 12px;
    border: 1px solid var(--c-border);
    border-radius: 7px;
    background: var(--c-input-bg);
    box-sizing: content-box;
  }

  .param-range input:focus {
    outline: none;
    border-color: var(--c-accent);
    box-shadow: 0 0 0 3px var(--c-accent-soft);
  }

  .param-range .step-in {
    width: 5ch;
  }

  .param-range span {
    font-size: 11px;
    color: var(--c-ink-faint);
  }

  .row2 {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 6px;
  }

  .field {
    display: flex;
    flex-direction: column;
    gap: 6px;
    font-size: 12px;
    color: var(--c-ink-soft);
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
  .field select {
    padding: 6px 8px;
    font-size: 12px;
    border: 1px solid var(--c-border);
    border-radius: 7px;
    background: var(--c-input-bg);
  }

  .field input:focus,
  .field select:focus {
    outline: none;
    border-color: var(--c-accent);
    box-shadow: 0 0 0 3px var(--c-accent-soft);
  }

  .field input[type='number'] {
    width: 100%;
    box-sizing: border-box;
    padding: 6px 8px;
  }

  .field input[type='date'] {
    width: 100%;
    box-sizing: border-box;
    padding: 5px 8px;
    font-size: 11px;
    text-align: left;
    accent-color: var(--c-accent);
  }

  .footer {
    flex: 0 0 auto;
    position: static;
    padding: 10px 14px;
    border-top: 0.5px solid var(--c-border);
    display: flex;
    flex-direction: column;
    gap: 8px;
    background: var(--c-input-bg);
  }

  .combo-row {
    font-size: 11px;
    color: var(--c-ink-soft);
  }

  .combo-row.warn { color: var(--c-neg); }

  .combo-warn { font-size: 10px; }

  .target-field select { width: 100%; }

  .filter-field input { width: 100%; }

  .full-result-toggle {
    display: flex;
    align-items: center;
    gap: 7px;
    font-size: 11px;
    color: var(--c-ink-soft);
    cursor: pointer;
  }

  .full-result-toggle input {
    margin: 0;
    accent-color: var(--c-accent);
  }

  .last-run {
    font-size: 11px;
    color: var(--c-ink-soft);
    line-height: 1.4;
  }

  .stop-btn {
    width: 100%;
    padding: 7px;
    font-size: 11px;
    font-weight: 500;
    border: 0.5px solid var(--c-border);
    border-radius: 8px;
    background: var(--c-input-bg);
    color: var(--c-neg);
    cursor: pointer;
  }

  .stop-btn:hover {
    background: var(--c-neg-soft);
  }

  .progress-block {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .progress-label {
    font-size: 11px;
    color: var(--c-ink-soft);
  }

  .progress-track {
    height: 6px;
    background: var(--c-border);
    border-radius: 3px;
    overflow: hidden;
  }

  .progress-fill {
    height: 100%;
    background: var(--c-accent);
    border-radius: 3px;
    transition: width 0.2s ease;
  }
</style>
