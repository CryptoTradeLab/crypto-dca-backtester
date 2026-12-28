<script lang="ts">
  import { tsToDate } from '../services/core_client'
  import type { OptimizationHistoryEntry } from './optimization_history'
  import { formatLiquidity } from '../universe/universe_client'

  interface Props {
    entries: OptimizationHistoryEntry[]
    selectedId?: string | null
    onselect?: (entry: OptimizationHistoryEntry) => void
    ondelete?: (id: string) => void
  }

  let {
    entries,
    selectedId = null,
    onselect,
    ondelete,
  }: Props = $props()

  // Фильтр по тикеру: оставляем прогоны, чей тикер начинается с введённого
  // текста (MAG → MAGICUSDT). Пустое поле — вся история.
  let tickerQuery = $state('')
  const tickerPrefix = $derived(tickerQuery.trim().toUpperCase())
  const tickerOptions = $derived(
    [...new Set(entries.map((e) => e.symbol))].sort(),
  )

  // Собственный выпадающий список (системный datalist не стилизуется).
  let dropOpen = $state(false)
  let activeIdx = $state(-1)
  const suggestions = $derived(
    tickerOptions.filter((t) => !tickerPrefix || t.toUpperCase().startsWith(tickerPrefix)),
  )

  function pickTicker(t: string) {
    tickerQuery = t
    dropOpen = false
    activeIdx = -1
  }

  function onTickerKey(e: KeyboardEvent) {
    if (e.key === 'Escape') {
      if (dropOpen) dropOpen = false
      else tickerQuery = ''
    } else if (e.key === 'ArrowDown') {
      e.preventDefault()
      dropOpen = true
      activeIdx = Math.min(activeIdx + 1, suggestions.length - 1)
    } else if (e.key === 'ArrowUp') {
      e.preventDefault()
      activeIdx = Math.max(activeIdx - 1, 0)
    } else if (e.key === 'Enter' && activeIdx >= 0 && suggestions[activeIdx]) {
      e.preventDefault()
      pickTicker(suggestions[activeIdx])
    }
  }

  $effect(() => {
    void activeIdx
    listboxEl?.querySelector<HTMLElement>('.opt.active')?.scrollIntoView({ block: 'nearest' })
  })
  let listboxEl: HTMLDivElement | null = $state(null)

  const visible = $derived(
    entries.filter(
      (e) => !tickerPrefix || e.symbol.toUpperCase().startsWith(tickerPrefix),
    ),
  )

  let listEl: HTMLDivElement | null = $state(null)

  $effect(() => {
    // track selectedId so the effect re-runs when the selection changes
    void selectedId
    if (listEl) {
      const active = listEl.querySelector<HTMLElement>('.history-row.active')
      active?.scrollIntoView({ block: 'nearest' })
    }
  })

  function formatRunDate(ts: number): string {
    return new Date(ts).toLocaleString('en-GB', {
      day: '2-digit',
      month: '2-digit',
      year: 'numeric',
      hour: '2-digit',
      minute: '2-digit',
    })
  }

  function formatPeriod(start: number, end: number): string {
    return `${tsToDate(start)} — ${tsToDate(end)}`
  }
</script>

<div class="history-panel">
  <div class="history-head">
    <span class="history-title">Optimization history</span>
    {#if entries.length > 0}
      <span class="history-count">
        {visible.length !== entries.length ? `${visible.length} / ${entries.length}` : entries.length}
      </span>
    {/if}
    <div class="ticker-filter">
      <input
        type="text"
        class="ticker-input"
        placeholder="ticker…"
        bind:value={tickerQuery}
        spellcheck="false"
        autocomplete="off"
        role="combobox"
        aria-expanded={dropOpen}
        aria-controls="history-ticker-list"
        onfocus={() => (dropOpen = true)}
        onblur={() => (dropOpen = false)}
        oninput={() => {
          dropOpen = true
          activeIdx = -1
        }}
        onkeydown={onTickerKey}
      />
      {#if tickerQuery}
        <button
          type="button"
          class="ticker-clear"
          aria-label="Clear ticker filter"
          onmousedown={(e) => e.preventDefault()}
          onclick={() => (tickerQuery = '')}
        >×</button>
      {/if}
      {#if dropOpen && suggestions.length > 0}
        <div class="ticker-list" id="history-ticker-list" role="listbox" bind:this={listboxEl}>
          {#each suggestions as t, i (t)}
            <div
              class="opt"
              class:active={i === activeIdx}
              role="option"
              aria-selected={t === tickerQuery}
              tabindex="-1"
              onmousedown={(e) => {
                e.preventDefault()
                pickTicker(t)
              }}
              onmouseenter={() => (activeIdx = i)}
            >{t}</div>
          {/each}
        </div>
      {/if}
    </div>
  </div>

  <div class="history-list" bind:this={listEl}>
    {#if visible.length === 0}
      <p class="history-empty">
        {entries.length > 0 ? 'No runs match the filter' : 'Run optimization — results will be saved here'}
      </p>
    {:else}
      {#each visible as entry (entry.id)}
        <div class="history-row" class:active={selectedId === entry.id}>
          <button
            type="button"
            class="history-item"
            onclick={() => onselect?.(entry)}
          >
            <span class="item-symbol">{entry.symbol}</span>
            <span class="item-combo">
              {entry.tableCount.toLocaleString()} / {entry.totalCombinations.toLocaleString()}
            </span>
            <span class="item-period">{formatPeriod(entry.startTime, entry.endTime)}</span>
            <span class="item-date">{formatRunDate(entry.runAt)}</span>
            {#if entry.config.liquidity}
              <span class="item-liq" title="Market cap rank / median daily volume (30d)">{formatLiquidity(entry.config.liquidity)}</span>
            {/if}
            {#if entry.cancelled}
              <span class="item-cancelled">stopped</span>
            {/if}
            <span class="item-saved">{entry.savedFullResult ? 'full' : 'top 100'}</span>
          </button>
          <button
            type="button"
            class="delete-btn"
            aria-label="Remove from history"
            onclick={(e) => {
              e.stopPropagation()
              ondelete?.(entry.id)
            }}
          >×</button>
        </div>
      {/each}
    {/if}
  </div>
</div>

<style>
  .history-panel {
    display: flex;
    flex-direction: column;
    height: 100%;
    min-height: 0;
    background: var(--c-panel-2);
  }

  .history-head {
    flex: 0 0 auto;
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 8px 12px;
    border-bottom: 0.5px solid var(--c-border-soft);
    background: var(--c-panel-2);
  }

  .history-title {
    font-size: 11px;
    font-weight: 500;
    color: var(--c-ink-soft);
    text-transform: uppercase;
    letter-spacing: 0.04em;
  }

  .history-count {
    font-size: 10px;
    color: var(--c-ink-faint);
    background: var(--c-panel);
    padding: 0 6px;
    border-radius: 8px;
  }

  .ticker-filter {
    position: relative;
    display: flex;
    align-items: center;
    flex: 0 1 150px;
    min-width: 90px;
    margin-left: 6px;
  }

  .ticker-input {
    width: 100%;
    font-family: var(--c-font-mono);
    font-size: 10px;
    text-transform: uppercase;
    color: var(--c-ink);
    background: var(--c-panel);
    border: 0.5px solid var(--c-border-soft);
    border-radius: 999px;
    padding: 2px 20px 2px 8px;
    outline: none;
  }

  .ticker-input::placeholder { text-transform: none; color: var(--c-ink-faint); }

  .ticker-input:focus {
    border-color: var(--c-accent);
    box-shadow: 0 0 0 2px var(--c-accent-soft);
  }

  .ticker-clear {
    position: absolute;
    right: 4px;
    width: 14px;
    height: 14px;
    padding: 0;
    border: none;
    border-radius: 50%;
    background: transparent;
    color: var(--c-ink-faint);
    font-size: 12px;
    line-height: 1;
    cursor: pointer;
  }

  .ticker-clear:hover { color: var(--c-neg); }

  .ticker-list {
    position: absolute;
    top: calc(100% + 4px);
    left: 0;
    min-width: 100%;
    width: max-content;
    max-width: 220px;
    max-height: 180px;
    overflow-y: auto;
    z-index: 20;
    padding: 3px;
    background: var(--c-panel);
    border: 0.5px solid var(--c-border);
    border-radius: 8px;
    box-shadow: var(--c-shadow-sm);
  }

  .ticker-list .opt {
    font-family: var(--c-font-mono);
    font-size: 10px;
    color: var(--c-ink);
    padding: 3px 8px;
    border-radius: 5px;
    cursor: pointer;
    white-space: nowrap;
  }

  .ticker-list .opt.active {
    background: var(--c-accent-soft);
    color: var(--c-accent);
  }

  .history-list {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: 6px;
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .history-empty {
    margin: 0;
    padding: 12px 8px;
    font-size: 11px;
    color: var(--c-ink-faint);
    line-height: 1.45;
    text-align: center;
  }

  .history-row {
    display: flex;
    align-items: stretch;
    gap: 4px;
    min-width: 0;
  }

  .history-row.active .history-item {
    border-color: var(--c-accent);
    background: var(--c-accent-soft);
  }

  .history-item {
    display: flex;
    align-items: center;
    gap: 8px;
    flex: 1;
    min-width: 0;
    text-align: left;
    padding: 6px 10px;
    border: 0.5px solid var(--c-border-soft);
    border-radius: 8px;
    background: var(--c-panel);
    cursor: pointer;
    transition: border-color 0.12s, background 0.12s;
    overflow: hidden;
  }

  .history-item:hover {
    border-color: var(--c-border);
    background: var(--c-panel-2);
  }

  .delete-btn {
    flex: 0 0 28px;
    width: 28px;
    padding: 0;
    border: 0.5px solid var(--c-border-soft);
    border-radius: 8px;
    background: var(--c-panel);
    color: var(--c-ink-faint);
    font-size: 16px;
    line-height: 1;
    cursor: pointer;
    transition: border-color 0.12s, background 0.12s, color 0.12s;
  }

  .delete-btn:hover {
    border-color: var(--c-neg);
    background: var(--c-neg-soft);
    color: var(--c-neg);
  }

  .item-symbol {
    font-size: 11px;
    font-weight: 600;
    color: var(--c-ink);
    flex-shrink: 0;
  }

  .item-combo {
    font-size: 11px;
    color: var(--c-ink-soft);
    flex-shrink: 0;
  }

  .item-period {
    font-size: 10px;
    color: var(--c-ink-faint);
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .item-date {
    font-size: 10px;
    color: var(--c-ink-faint);
    flex-shrink: 0;
    white-space: nowrap;
  }

  .item-liq {
    font-family: var(--c-font-mono);
    font-size: 10px;
    font-weight: 600;
    color: var(--c-ink);
    flex-shrink: 0;
    white-space: nowrap;
  }

  .item-cancelled {
    font-size: 10px;
    color: var(--c-neg);
    font-weight: 500;
    flex-shrink: 0;
  }

  .item-saved {
    font-size: 10px;
    color: var(--c-ink-soft);
    background: var(--c-panel-2);
    border-radius: 999px;
    padding: 2px 6px;
    flex-shrink: 0;
  }
</style>
