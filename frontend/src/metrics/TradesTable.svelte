<script lang="ts">
  import { fmt4, exportFillsCsv, type Fill } from '../services/core_client'

  interface Props {
    symbol: string
    fills?: Fill[]
    onTimeClick?: (timeSec: number) => void
  }

  let { symbol, fills = [], onTimeClick }: Props = $props()

  let exporting = $state(false)
  let exportMsg = $state<string | null>(null)

  function timeSec(ts: number): number {
    return ts < 1e12 ? ts : Math.floor(ts / 1000)
  }

  function formatTime(ts: number): string {
    return new Date(timeSec(ts) * 1000).toLocaleString('ru-RU', {
      day: '2-digit',
      month: '2-digit',
      year: '2-digit',
      hour: '2-digit',
      minute: '2-digit',
    })
  }

  function sideLabel(side: Fill['side']): string {
    return side === 'Buy' ? 'Buy' : 'Sell'
  }

  function handleRowClick(fill: Fill) {
    onTimeClick?.(timeSec(fill.filled_at))
  }

  async function handleExport() {
    if (fills.length === 0 || exporting) return
    exporting = true
    exportMsg = null
    try {
      const path = await exportFillsCsv(symbol, fills)
      exportMsg = `Saved: ${path}`
    } catch (e) {
      exportMsg = e instanceof Error ? e.message : String(e)
    } finally {
      exporting = false
    }
  }
</script>

<div class="trades-table-wrap">
  <div class="table-toolbar">
    <button
      type="button"
      class="export-btn btn-ghost"
      disabled={fills.length === 0 || exporting}
      onclick={handleExport}
      title="Export to CSV"
    >
      {exporting ? '…' : 'CSV'}
    </button>
  </div>

  {#if exportMsg}
    <div class="export-msg">{exportMsg}</div>
  {/if}

  {#if fills.length === 0}
    <div class="empty">Run a backtest — the list of executions will appear here</div>
  {:else}
    <table class="trades-table data-table">
      <colgroup>
        <col class="col-id" />
        <col class="col-time" />
        <col class="col-label" />
        <col class="col-side" />
        <col class="col-num" />
        <col class="col-num" />
        <col class="col-num" />
      </colgroup>
      <thead>
        <tr>
          <th>#</th>
          <th>Time</th>
          <th>Label</th>
          <th>Side</th>
          <th class="num">Price</th>
          <th class="num">Volume</th>
          <th class="num">Commission</th>
        </tr>
      </thead>
      <tbody>
        {#each fills as fill, i}
          <tr
            class="row"
            onclick={() => handleRowClick(fill)}
            title="Go to candle"
          >
            <td class="num">{i + 1}</td>
            <td class="time">{formatTime(fill.filled_at)}</td>
            <td class="label">{fill.label ?? '—'}</td>
            <td class="side-cell">
              <span class="side" class:buy={fill.side === 'Buy'} class:sell={fill.side === 'Sell'}>
                {sideLabel(fill.side)}
              </span>
            </td>
            <td class="num">{fmt4(fill.fill_price)}</td>
            <td class="num">{fill.quantity.toFixed(4)}</td>
            <td class="num">{fmt4(fill.commission)}</td>
          </tr>
        {/each}
      </tbody>
    </table>
  {/if}
</div>

<style>
  .trades-table-wrap {
    height: 100%;
    overflow: auto;
    min-height: 0;
    position: relative;
  }

  .table-toolbar {
    position: sticky;
    top: 0;
    z-index: 3;
    display: flex;
    justify-content: flex-end;
    padding: 4px 8px;
    background: linear-gradient(var(--c-panel-2) 70%, transparent);
  }

  .export-msg {
    position: sticky;
    top: 28px;
    z-index: 2;
    font-size: 10px;
    color: var(--c-ink-soft);
    padding: 2px 10px 4px;
    background: var(--c-panel-2);
    border-bottom: 0.5px solid var(--c-border-soft);
  }

  .empty {
    height: calc(100% - 32px);
    display: flex;
    align-items: center;
    justify-content: center;
    font-size: 12px;
    color: var(--c-ink-faint);
    padding: 12px;
  }

  .trades-table {
    width: 100%;
    border-collapse: collapse;
    table-layout: fixed;
    font-size: 11px;
  }

  .col-id { width: 36px; }
  .col-time { width: 118px; }
  .col-label { width: 88px; }
  .col-side { width: 64px; }
  .col-num { width: 72px; }

  .trades-table thead {
    position: sticky;
    top: 28px;
    background: var(--c-panel-2);
    z-index: 1;
  }

  .num {
    font-variant-numeric: tabular-nums;
    text-align: right;
  }

  th.num {
    text-align: right;
  }

  .time {
    font-variant-numeric: tabular-nums;
  }

  .label {
    color: var(--c-ink-soft);
  }

  .side-cell {
    text-align: left;
  }

  .row {
    cursor: pointer;
  }

  .row:hover {
    background: var(--c-panel-2);
  }

  .side {
    display: inline-block;
    font-size: 10px;
    font-weight: 500;
    padding: 1px 5px;
    border-radius: var(--c-radius-xs);
  }

  .side.buy {
    color: var(--c-pos);
    background: var(--c-pos-soft);
  }

  .side.sell {
    color: var(--c-neg);
    background: var(--c-neg-soft);
  }
</style>
