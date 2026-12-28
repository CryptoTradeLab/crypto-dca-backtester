<script lang="ts">
  import {
    dateToTs,
    tsToDate,
    getTickerStatuses,
    type GridBotConfig,
    downloadSymbol,
  } from '../services/core_client'
  import { listen } from '@tauri-apps/api/event'

  interface Props {
    symbol: string
    running: boolean
    onrun: (config: GridBotConfig) => void
    /** Ошибка бэктеста (напр. нет баров) — показываем в сайдбаре под кнопкой */
    error?: string | null
    seed?: GridBotConfig | null
    lastElapsedMs?: number | null
  }

  let { symbol, running, onrun, error = null, seed = null, lastElapsedMs = null }: Props = $props()

  let direction: 'Long' | 'Short' = $state('Long')
  let base_order_pct = $state(2.0)
  let take_profit_pct = $state(1.0)
  let max_so = $state(20)
  let so_step_pct = $state(1.0)
  let so_step_scale = $state(1.1)
  let so_volume_scale = $state(1.3)
  let date_from = $state('2025-12-12')
  let date_to = $state('2026-07-10')
  let initial_balance = $state(1000)
  let commission_pct = $state(0.1)
  let leverage = $state(10)

  let strategy_type: 'original' | 'with_filters' = $state('original')
  let rsi_enabled = $state(false)
  let rsi_length = $state(7)
  let rsi_source: 'close' | 'ohlc4' = $state('close')
  let rsi_long_threshold = $state(30)
  let rsi_short_threshold = $state(70)
  let sma_enabled = $state(false)
  let sma_length = $state(6)
  let sma_shift_pct = $state(0)
  let pump_enabled = $state(false)
  let pump_window_hours = $state(24)
  let pump_threshold_pct = $state(30)
  let pump_pause_hours = $state(24)

  const showFilters = $derived(strategy_type === 'with_filters')

  function applyGridBotConfig(config: GridBotConfig) {
    direction = config.strategy.direction
    base_order_pct = config.strategy.base_order_pct
    take_profit_pct = config.strategy.take_profit_pct
    max_so = config.strategy.max_so
    so_step_pct = config.strategy.so_step_pct
    so_step_scale = config.strategy.so_step_scale
    so_volume_scale = config.strategy.so_volume_scale
    strategy_type = config.strategy_type ?? 'original'
    date_from = tsToDate(config.start_time)
    date_to = tsToDate(config.end_time)
    initial_balance = config.initial_balance
    commission_pct = config.commission_pct
    leverage = config.leverage
    rsi_enabled = config.rsi_filter?.enabled ?? false
    rsi_length = config.rsi_filter?.length ?? 7
    rsi_source = config.rsi_filter?.source ?? 'close'
    rsi_long_threshold = config.rsi_filter?.long_threshold ?? 30
    rsi_short_threshold = config.rsi_filter?.short_threshold ?? 70
    sma_enabled = config.sma_filter?.enabled ?? false
    sma_length = config.sma_filter?.length ?? 6
    sma_shift_pct = config.sma_filter?.shift_pct ?? 0
    pump_enabled = config.pump_filter?.enabled ?? false
    pump_window_hours = config.pump_filter?.pump_window_hours ?? 24
    pump_threshold_pct = config.pump_filter?.pump_threshold_pct ?? 30
    pump_pause_hours = config.pump_filter?.pause_hours ?? 24

    if (rsi_enabled && sma_enabled) {
      sma_enabled = false
    }
  }

  function setRsiEnabled(value: boolean) {
    rsi_enabled = value
    if (value) sma_enabled = false
  }

  function setSmaEnabled(value: boolean) {
    sma_enabled = value
    if (value) rsi_enabled = false
  }

  $effect(() => {
    if (!seed) return
    applyGridBotConfig(seed)
  })

  // Даты по умолчанию подстраиваются под реально скачанные данные тикера:
  // последние ~90 дней из того, что есть на диске. Если данных нет или
  // приложение запущено без Tauri (dev), остаются значения по умолчанию.
  let autoDatesFor: string | null = null
  $effect(() => {
    if (seed || autoDatesFor === symbol) return
    autoDatesFor = symbol
    void initDatesFromData()
  })

  async function initDatesFromData() {
    try {
      const status = (await getTickerStatuses()).find(
        (t) => t.symbol === symbol && t.status !== 'missing' && t.last_candle,
      )
      if (!status) return
      const last = status.last_candle
      const first = status.first_candle || last
      const lastTs = dateToTs(last)
      const firstTs = dateToTs(first)
      const from = Math.max(firstTs, lastTs - 90 * 86_400_000)
      date_from = tsToDate(from)
      date_to = last
    } catch {
      // dev без Tauri — оставляем значения по умолчанию
    }
  }

  function formatElapsed(ms: number): string {
    if (ms < 1000) return `${ms} ms`
    const sec = ms / 1000
    return sec < 60 ? `${sec.toFixed(1)} s` : `${Math.floor(sec / 60)} min ${(sec % 60).toFixed(0)} s`
  }

  function handleRun() {
    const common = {
      symbol,
      initial_balance,
      commission_pct,
      leverage,
      start_time: dateToTs(date_from),
      end_time: dateToTs(date_to) + 86_400_000 - 1,
      rsi_filter: {
        enabled: rsi_enabled,
        length: rsi_length,
        source: rsi_source,
        long_threshold: rsi_long_threshold,
        short_threshold: rsi_short_threshold,
      },
      pump_filter: {
        enabled: pump_enabled,
        pump_window_hours: pump_window_hours,
        pump_threshold_pct: pump_threshold_pct,
        pause_hours: pump_pause_hours,
      },
      sma_filter: {
        enabled: sma_enabled,
        length: sma_length,
        shift_pct: sma_shift_pct,
      },
    }

    const config: GridBotConfig = {
      ...common,
      strategy_type,
      strategy: {
        type: 'GridBot',
        direction,
        base_order_pct,
        take_profit_pct,
        max_so,
        so_step_pct,
        so_volume_scale,
        so_step_scale,
      },
    }
    onrun(config)
  }

  // ── Строка состояния бэктеста (докачка баров и т.п.) ──
  let runStatus = $state('')

  $effect(() => {
    if (!running) {
      runStatus = ''
      return
    }
    let unlisten: (() => void) | null = null
    let cancelled = false
    void listen<string>('backtest_status', (e) => {
      runStatus = e.payload ?? ''
    }).then((fn) => {
      if (cancelled) fn()
      else unlisten = fn
    })
    return () => {
      cancelled = true
      unlisten?.()
    }
  })

  // ── Загрузка отсутствующих баров прямо из сайдбара ──
  let downloading = $state(false)
  let downloadPct = $state(0)
  let downloadMsg = $state('')

  async function handleDownloadMissing() {
    if (downloading || running) return
    downloading = true
    downloadPct = 0
    downloadMsg = `Downloading ${symbol} bars…`
    const unlisten = await listen<string>('download_progress', (e) => {
      const line = e.payload ?? ''
      const m = line.match(/^PROGRESS\s+(\d+)/)
      if (m) downloadPct = Number(m[1])
      else if (line.startsWith('LOG ')) downloadMsg = line.slice(4)
    })
    try {
      await downloadSymbol(symbol, 'add', date_from)
    } catch (e: unknown) {
      downloadMsg = e instanceof Error ? e.message : String(e)
    } finally {
      unlisten()
      downloading = false
    }
  }
</script>

<aside class="sidebar">

  <div class="params">

    <!-- Direction -->
    <section class="group-body">
      <div class="group-label">direction</div>
      <div class="dir-row">
        <button
          class="dir-btn"
          class:active-long={direction === 'Long'}
          onclick={() => direction = 'Long'}
        >↑ Long</button>
        <button
          class="dir-btn"
          class:active-short={direction === 'Short'}
          onclick={() => direction = 'Short'}
        >↓ Short</button>
      </div>
    </section>

    <!-- Base order -->
    <section class="group-body">
      <div class="group-label">base order</div>
      <div class="row2">
        <label class="field">
          <span>Base Order %</span>
          <input type="number" class="input" bind:value={base_order_pct} min="0.1" step="0.1" />
        </label>
        <label class="field">
          <span>Take Profit %</span>
          <input type="number" class="input" bind:value={take_profit_pct} min="0.1" step="0.1" />
        </label>
      </div>
    </section>

    <!-- Safety Orders -->
    <section class="group-body">
      <div class="group-label">safety orders</div>
      <label class="field">
        <span>Max Safety Orders</span>
        <input type="number" class="input" bind:value={max_so} min="0" step="1" />
      </label>
      <div class="row2" style="margin-top:6px">
        <label class="field">
          <span>SO Step %</span>
          <input type="number" class="input" bind:value={so_step_pct} min="0.1" step="0.1" />
        </label>
        <label class="field">
          <span>Step Scale</span>
          <input type="number" class="input" bind:value={so_step_scale} min="1.0" step="0.1" />
        </label>
      </div>
      <label class="field" style="margin-top:6px">
        <span>Volume Scale</span>
        <input type="number" class="input" bind:value={so_volume_scale} min="1.0" step="0.1" />
      </label>
    </section>

    <!-- DCA type -->
    <section class="group-body">
      <div class="group-label">dca type</div>
      <div class="dir-row">
        <button
          class="dir-btn"
          class:active-long={strategy_type === 'original'}
          onclick={() => strategy_type = 'original'}
        >Original</button>
        <button
          class="dir-btn"
          class:active-short={strategy_type === 'with_filters'}
          onclick={() => strategy_type = 'with_filters'}
        >+ Filters</button>
      </div>
    </section>

    <!-- Period -->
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

    <!-- Capital and commission -->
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
      <label class="field" style="margin-top:6px">
        <span>Leverage (×)</span>
        <input type="number" class="input" bind:value={leverage} min="1" max="125" step="1" />
      </label>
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
              onchange={(e) => setRsiEnabled((e.currentTarget as HTMLInputElement).checked)}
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
              onchange={(e) => setSmaEnabled((e.currentTarget as HTMLInputElement).checked)}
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
            <input type="checkbox" bind:checked={pump_enabled} />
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

  </div>

  <div class="footer">
    <button class="btn-accent run-btn" onclick={handleRun} disabled={running}>
      {#if running}
        ⏳ Calculating...
      {:else}
        ▶ Run backtest
      {/if}
    </button>
    {#if running && runStatus}
      <div class="run-status">{runStatus}</div>
    {/if}
    {#if !running && lastElapsedMs != null}
      <div class="last-run">
        Last backtest: in {formatElapsed(lastElapsedMs)}
      </div>
    {/if}

    {#if error}
      <div class="data-error">
        <div class="data-error-title">Data loading error</div>
        <div class="data-error-msg">
          Bars are not found for <b>{symbol}</b> between
          <b>{date_from}</b> and <b>{date_to}</b>.
        </div>
        <div class="data-error-raw">{error}</div>
        <button
          type="button"
          class="download-btn"
          onclick={() => void handleDownloadMissing()}
          disabled={downloading || running}
        >
          {#if downloading}
            ⏳ {downloadPct}% — {downloadMsg}
          {:else}
            ↓ Download missing bars
          {/if}
        </button>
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
    overflow-y: auto;
  }

  .params {
    padding: 10px 14px;
    flex: 0 0 auto;
    min-height: 0;
    overflow-x: hidden;
    overflow-y: visible;
    display: flex;
    flex-direction: column;
    gap: 14px;
  }

  .dir-row { display: grid; grid-template-columns: 1fr 1fr; gap: 6px; }

  .dir-btn {
    padding: 5px 0;
    border: 0.5px solid var(--c-border);
    border-radius: 6px;
    font-size: 12px;
    background: var(--c-input-bg);
    color: var(--c-ink-soft);
    cursor: pointer;
    text-align: center;
    transition: .1s;
  }
  .dir-btn.active-long,
  .dir-btn.active-short {
    background: var(--c-accent-soft);
    color: var(--c-accent);
    border-color: var(--c-accent);
  }

  .row2 { display: grid; grid-template-columns: 1fr 1fr; gap: 6px; }

  .field {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .field span { font-size: 12px; color: var(--c-ink-soft); }
  .field input {
    width: 100%;
    border: 0.5px solid var(--c-border);
    border-radius: 6px;
    padding: 6px 8px;
    font-size: 12px;
    background: var(--c-input-bg);
    color: var(--c-ink);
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
  .field input:focus {
    outline: none;
    border-color: var(--c-accent);
    box-shadow: 0 0 0 3px var(--c-accent-soft);
  }

  .select-input {
    width: 100%;
    border: 0.5px solid var(--c-border);
    border-radius: 6px;
    padding: 6px 8px;
    font-size: 12px;
    background: var(--c-input-bg);
    color: var(--c-ink);
  }
  .select-input:focus {
    outline: none;
    border-color: var(--c-accent);
    box-shadow: 0 0 0 3px var(--c-accent-soft);
  }

  .filter-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    margin-bottom: 6px;
  }

  .toggle {
    display: flex;
    align-items: center;
    gap: 6px;
    font-size: 11px;
    color: var(--c-ink-soft);
    cursor: pointer;
  }
  .toggle input { margin: 0; accent-color: var(--c-accent); }

  .footer {
    flex: 0 0 auto;
    padding: 16px 14px 14px;
    border-top: 0.5px solid var(--c-border);
    background: transparent;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 10px;
  }

  .run-status {
    margin-top: 6px;
    font-size: 11px;
    color: var(--c-accent);
    line-height: 1.4;
    text-align: center;
    font-family: var(--c-font-mono);
    word-break: break-word;
  }

  .run-btn {
    width: 100%;
    justify-content: center;
  }

  .last-run {
    font-size: 11px;
    color: var(--c-accent);
    line-height: 1.4;
    text-align: center;
    font-family: var(--c-font-mono);
  }

  .data-error {
    margin-top: 8px;
    padding: 8px 10px;
    border: 1px solid var(--c-neg);
    border-radius: var(--c-radius-sm);
    background: var(--c-neg-soft);
    display: flex;
    flex-direction: column;
    gap: 5px;
    font-size: 11px;
    color: var(--c-ink);
  }

  .data-error-title {
    font-weight: 600;
    color: var(--c-neg);
    font-size: 11px;
    text-transform: uppercase;
    letter-spacing: 0.04em;
  }

  .data-error-msg { line-height: 1.4; }
  .data-error-msg b { font-family: var(--c-font-mono); color: var(--c-ink); }

  .data-error-raw {
    font-size: 10px;
    color: var(--c-ink-faint);
    font-family: var(--c-font-mono);
    word-break: break-word;
  }

  .download-btn {
    margin-top: 2px;
    width: 100%;
    padding: 7px;
    font-size: 11px;
    font-weight: 500;
    border: 1px solid var(--c-accent);
    border-radius: var(--c-radius-sm);
    background: var(--c-accent-soft);
    color: var(--c-accent);
    cursor: pointer;
  }
  .download-btn:hover:not(:disabled) { background: var(--c-accent); color: var(--c-accent-ink); }
  .download-btn:disabled { cursor: default; opacity: 0.85; }
</style>
