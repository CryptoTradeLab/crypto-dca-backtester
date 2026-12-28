<script lang="ts" module>
  // Сортировка и фильтры таблицы живут дольше компонента: при двойном клике
  // открывается бэктестер (таблица размонтируется), а при возврате таблица
  // должна выглядеть так же — иначе выбранная строка уезжает/пропадает.
  const persisted = {
    sortCol: 'return' as string,
    sortAsc: false,
    maxDd: ['', null] as [string, number | null],
    tp: ['', null] as [string, number | null],
    bo: ['', null] as [string, number | null],
    soStep: ['', null] as [string, number | null],
    vscale: ['', null] as [string, number | null],
    sscale: ['', null] as [string, number | null],
  }
</script>

<script lang="ts">
  import type { OptimizationPoint, OptimizationPointConfig } from './optimizer_client'
  import { exportLiveConfig } from './optimizer_client'

  type SortCol =
    | 'return'
    | 'maxdd'
    | 'ddd'
    | 'trades'
    | 'avgtime'
    | 'maxtime'
    | 'sharpe'
    | 'winrate'
    | 'profit_factor'
    | 'qs'
    | 'tp'
    | 'bo'
    | 'maxso'
    | 'so_step'
    | 'volume_scale'
    | 'step_scale'

  interface Props {
    points: OptimizationPoint[]
    selected?: OptimizationPoint | null
    symbol?: string
    leverage?: number
    onselect?: (point: OptimizationPoint | null) => void
    onopenbacktest?: (point: OptimizationPoint) => void
  }

  let {
    points,
    selected = $bindable(null),
    symbol = '',
    leverage = 10,
    onselect,
    onopenbacktest,
  }: Props = $props()

  let exportingRank: string | null = $state(null)
  let exportError: string | null = $state(null)

  async function exportPoint(p: OptimizationPoint) {
    const key = p.rank + '-' + p.config.max_so
    exportingRank = key
    exportError = null
    try {
      const msg = await exportLiveConfig({
        strategy: 'grid',
        symbol,
        leverage,
        take_profit_pct: p.config.take_profit_pct,
        so_step_pct: p.config.so_step_pct,
        so_volume_scale: p.config.so_volume_scale,
        so_step_scale: p.config.so_step_scale,
        max_so: p.config.max_so,
        base_order_pct: p.config.base_order_pct,
      })
      exportError = msg
    } catch (e) {
      exportError = String(e)
    } finally {
      exportingRank = null
    }
  }

  let sortCol: SortCol = $state(persisted.sortCol as SortCol)
  let sortAsc = $state(persisted.sortAsc)
  let maxDdFilterInput = $state(persisted.maxDd[0])
  let maxDdFilterApplied: number | null = $state(persisted.maxDd[1])
  let tpFilterInput = $state(persisted.tp[0])
  let tpFilterApplied: number | null = $state(persisted.tp[1])
  let boFilterInput = $state(persisted.bo[0])
  let boFilterApplied: number | null = $state(persisted.bo[1])
  let soStepFilterInput = $state(persisted.soStep[0])
  let soStepFilterApplied: number | null = $state(persisted.soStep[1])
  let vscaleFilterInput = $state(persisted.vscale[0])
  let vscaleFilterApplied: number | null = $state(persisted.vscale[1])
  let sscaleFilterInput = $state(persisted.sscale[0])
  let sscaleFilterApplied: number | null = $state(persisted.sscale[1])

  $effect(() => {
    persisted.sortCol = sortCol
    persisted.sortAsc = sortAsc
    persisted.maxDd = [maxDdFilterInput, maxDdFilterApplied]
    persisted.tp = [tpFilterInput, tpFilterApplied]
    persisted.bo = [boFilterInput, boFilterApplied]
    persisted.soStep = [soStepFilterInput, soStepFilterApplied]
    persisted.vscale = [vscaleFilterInput, vscaleFilterApplied]
    persisted.sscale = [sscaleFilterInput, sscaleFilterApplied]
  })

  let scrollEl: HTMLDivElement | null = $state(null)

  // При открытии таблицы (в т.ч. возврате из бэктестера) показать выбранную строку.
  $effect(() => {
    void selected
    void sorted
    if (!scrollEl) return
    queueMicrotask(() => {
      scrollEl?.querySelector<HTMLElement>('tr.selected')?.scrollIntoView({ block: 'nearest' })
    })
  })

  function parseNum(raw: string): number | null {
    const v = raw.trim().replace(',', '.')
    if (v === '') return null
    const n = Number(v)
    return Number.isFinite(n) && n > 0 ? n : null
  }

  function applyMaxDdFilter() {
    maxDdFilterApplied = parseNum(maxDdFilterInput)
    if (maxDdFilterApplied != null) {
      sortCol = 'maxdd'
      sortAsc = true
    }
  }

  function clearMaxDdFilter() {
    maxDdFilterInput = ''
    maxDdFilterApplied = null
  }
  function applyEqFilter(field: 'tp' | 'bo' | 'so_step' | 'vscale' | 'sscale') {
    if (field === 'tp') {
      tpFilterApplied = parseNum(tpFilterInput)
      if (tpFilterApplied != null) { sortCol = 'tp'; sortAsc = false }
    }
    if (field === 'bo') {
      boFilterApplied = parseNum(boFilterInput)
      if (boFilterApplied != null) { sortCol = 'bo'; sortAsc = false }
    }
    if (field === 'so_step') {
      soStepFilterApplied = parseNum(soStepFilterInput)
      if (soStepFilterApplied != null) { sortCol = 'so_step'; sortAsc = false }
    }
    if (field === 'vscale') {
      vscaleFilterApplied = parseNum(vscaleFilterInput)
      if (vscaleFilterApplied != null) { sortCol = 'volume_scale'; sortAsc = false }
    }
    if (field === 'sscale') {
      sscaleFilterApplied = parseNum(sscaleFilterInput)
      if (sscaleFilterApplied != null) { sortCol = 'step_scale'; sortAsc = false }
    }
  }

  function clearEqFilter(field: 'tp' | 'bo' | 'so_step' | 'vscale' | 'sscale') {
    if (field === 'tp') { tpFilterInput = ''; tpFilterApplied = null }
    if (field === 'bo') { boFilterInput = ''; boFilterApplied = null }
    if (field === 'so_step') { soStepFilterInput = ''; soStepFilterApplied = null }
    if (field === 'vscale') { vscaleFilterInput = ''; vscaleFilterApplied = null }
    if (field === 'sscale') { sscaleFilterInput = ''; sscaleFilterApplied = null }
  }

  function metricValue(p: OptimizationPoint, col: SortCol): number {
    const c = p.config ?? ({} as OptimizationPointConfig)
    switch (col) {
      case 'return': return p.metrics.total_return_pct
      case 'maxdd': return p.metrics.max_drawdown_pct
      case 'ddd': return p.metrics.max_dd_duration_ms ?? -1
      case 'trades': return p.metrics.total_trades
      case 'sharpe': return p.metrics.sharpe_ratio
      case 'avgtime': return p.metrics.avg_trade_duration_min
      case 'maxtime': return p.metrics.max_trade_duration_min
      case 'tp': return num(c.take_profit_pct)
      case 'bo': return num(c.base_order_pct)
      case 'maxso': return num(c.max_so)
      case 'so_step': return num(c.so_step_pct)
      case 'volume_scale': return num(c.so_volume_scale)
      case 'step_scale': return num(c.so_step_scale)
      case 'winrate': return p.metrics.win_rate_pct
      case 'profit_factor': return p.metrics.profit_factor
      case 'qs': return p.quality_score ?? -1
    }
  }

  const filtered = $derived.by(() => {
    const eps = 1e-6
    return points.filter((p) => {
      if (maxDdFilterApplied != null && !(p.metrics.max_drawdown_pct <= maxDdFilterApplied!)) return false
      const c = p.config ?? ({} as OptimizationPointConfig)
      if (tpFilterApplied != null && !(Math.abs(num(c.take_profit_pct) - tpFilterApplied) <= eps)) return false
      if (boFilterApplied != null && !(Math.abs(num(c.base_order_pct) - boFilterApplied) <= eps)) return false
      if (soStepFilterApplied != null && !(Math.abs(num(c.so_step_pct) - soStepFilterApplied) <= eps)) return false
      if (vscaleFilterApplied != null && !(Math.abs(num(c.so_volume_scale) - vscaleFilterApplied) <= eps)) return false
      if (sscaleFilterApplied != null && !(Math.abs(num(c.so_step_scale) - sscaleFilterApplied) <= eps)) return false
      return true
    })
  })

  const sorted = $derived.by(() => {
    const list = [...filtered]
    list.sort((a, b) => {
      const va = metricValue(a, sortCol)
      const vb = metricValue(b, sortCol)
      return sortAsc ? va - vb : vb - va
    })
    return list
  })

  function toggleSort(col: SortCol) {
    if (sortCol === col) {
      sortAsc = !sortAsc
    } else {
      sortCol = col
      sortAsc = col === 'maxdd'
    }
  }

  function sortArrow(col: SortCol): string {
    if (sortCol !== col) return ''
    return sortAsc ? '↑' : '↓'
  }

  // Старые записи истории могут не содержать поля точки (было до добавления TP).
  // Защищаем рендер: любое отсутствующее число трактуем как 0, а не бросаем.
  function num(v: number | undefined | null): number {
    return typeof v === 'number' && Number.isFinite(v) ? v : 0
  }

  function fmtReturn(v: number): string {
    return `${v >= 0 ? '+' : ''}${v.toFixed(1)}%`
  }

  function fmtMaxDd(v: number): string {
    return `-${v.toFixed(1)}%`
  }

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

  function fmtAvgTimeHours(v: number): string {
    // v is in minutes; convert to hours with 2 decimals
    return `${(v / 60).toFixed(2)}h`
  }

  function fmtMaxTimeDays(v: number): string {
    // v is in minutes; convert to days with 2 decimals
    return `${(v / 60 / 24).toFixed(2)}d`
  }

  function selectRow(p: OptimizationPoint) {
    selected = p
    onselect?.(p)
  }
</script>

<div class="table-wrap">
  <div class="table-scroll" bind:this={scrollEl}>
    <table class="data-table">
      <thead>
        <tr>
          <th class="col-num">#</th>
          <th class="sortable" onclick={() => toggleSort('return')}>
            Return {sortArrow('return')}
          </th>
          <th class="sortable col-maxdd">
            <button type="button" class="th-btn" onclick={() => toggleSort('maxdd')}>
              MaxDD {sortArrow('maxdd')}
            </button>
            <input
              type="text"
              inputmode="decimal"
              class="col-filter"
              style="width:3ch"
              bind:value={maxDdFilterInput}
              placeholder="≤"
              title="Max DD ≤ % — Enter для фильтра и сортировки"
              onclick={(e) => e.stopPropagation()}
              onkeydown={(e) => {
                if (e.key === 'Enter') {
                  e.preventDefault()
                  applyMaxDdFilter()
                }
                if (e.key === 'Escape') {
                  e.preventDefault()
                  clearMaxDdFilter()
                }
              }}
            />
          </th>
          <th class="sortable" onclick={() => toggleSort('ddd')}>
            MaxDDDur {sortArrow('ddd')}
          </th>
          <th class="sortable" onclick={() => toggleSort('trades')}>
            Trades {sortArrow('trades')}
          </th>
          <th class="sortable" onclick={() => toggleSort('sharpe')}>Sharpe {sortArrow('sharpe')}</th>
          <th>AvgTime</th>
          <th>MaxTime</th>
          <th class="sortable">
            <button type="button" class="th-btn" onclick={() => toggleSort('tp')}>
              TP {sortArrow('tp')}
            </button>
            <input
              type="text"
              inputmode="decimal"
              class="col-filter"
              style="width:4ch"
              bind:value={tpFilterInput}
              placeholder="="
              title="TP = value — Enter для применения, Escape для очистки"
              onclick={(e) => e.stopPropagation()}
              onkeydown={(e) => {
                if (e.key === 'Enter') { e.preventDefault(); applyEqFilter('tp') }
                if (e.key === 'Escape') { e.preventDefault(); clearEqFilter('tp') }
              }}
            />
          </th>
          <th class="sortable">
            <button type="button" class="th-btn" onclick={() => toggleSort('bo')}>
              BO {sortArrow('bo')}
            </button>
            <input
              type="text"
              inputmode="decimal"
              class="col-filter"
              style="width:4ch"
              bind:value={boFilterInput}
              placeholder="="
              title="BO = value — Enter для применения, Escape для очистки"
              onclick={(e) => e.stopPropagation()}
              onkeydown={(e) => {
                if (e.key === 'Enter') { e.preventDefault(); applyEqFilter('bo') }
                if (e.key === 'Escape') { e.preventDefault(); clearEqFilter('bo') }
              }}
            />
          </th>
          <th class="sortable" onclick={() => toggleSort('maxso')}>
            MaxSO {sortArrow('maxso')}
          </th>
          <th class="sortable">
            <button type="button" class="th-btn" onclick={() => toggleSort('so_step')}>
              SO Step {sortArrow('so_step')}
            </button>
            <input
              type="text"
              inputmode="decimal"
              class="col-filter"
              style="width:4ch"
              bind:value={soStepFilterInput}
              placeholder="="
              title="SO Step = value — Enter для применения, Escape для очистки"
              onclick={(e) => e.stopPropagation()}
              onkeydown={(e) => {
                if (e.key === 'Enter') { e.preventDefault(); applyEqFilter('so_step') }
                if (e.key === 'Escape') { e.preventDefault(); clearEqFilter('so_step') }
              }}
            />
          </th>
          <th class="sortable">
            <button type="button" class="th-btn" onclick={() => toggleSort('volume_scale')}>
              Vol Scale {sortArrow('volume_scale')}
            </button>
            <input
              type="text"
              inputmode="decimal"
              class="col-filter"
              style="width:4ch"
              bind:value={vscaleFilterInput}
              placeholder="="
              title="Vol Scale = value — Enter для применения, Escape для очистки"
              onclick={(e) => e.stopPropagation()}
              onkeydown={(e) => {
                if (e.key === 'Enter') { e.preventDefault(); applyEqFilter('vscale') }
                if (e.key === 'Escape') { e.preventDefault(); clearEqFilter('vscale') }
              }}
            />
          </th>
          <th class="sortable">
            <button type="button" class="th-btn" onclick={() => toggleSort('step_scale')}>
              Step Scale {sortArrow('step_scale')}
            </button>
            <input
              type="text"
              inputmode="decimal"
              class="col-filter"
              style="width:4ch"
              bind:value={sscaleFilterInput}
              placeholder="="
              title="Step Scale = value — Enter для применения, Escape для очистки"
              onclick={(e) => e.stopPropagation()}
              onkeydown={(e) => {
                if (e.key === 'Enter') { e.preventDefault(); applyEqFilter('sscale') }
                if (e.key === 'Escape') { e.preventDefault(); clearEqFilter('sscale') }
              }}
            />
          </th>
          <th class="sortable" onclick={() => toggleSort('qs')}>QS {sortArrow('qs')}</th>
          <th class="col-export" title="Экспорт в config_export.yaml (LiveBot)">Exp</th>
        </tr>
      </thead>
      <tbody>
        {#each sorted as p, i (p.rank + '-' + p.config.max_so + '-' + i)}
          {@const isSelected = selected === p}
          <tr
            class:selected={isSelected}
            onclick={() => selectRow(p)}
            ondblclick={() => onopenbacktest?.(p)}
          >
            <td class="col-num">
              <span class="rank-badge" class:top={i === 0}>{i + 1}</span>
            </td>
            <td class="ret" class:neg={p.metrics.total_return_pct < 0}>{fmtReturn(p.metrics.total_return_pct)}</td>
            <td class="dd">{fmtMaxDd(p.metrics.max_drawdown_pct)}</td>
            <td class="dd-dur">{fmtDur(p.metrics.max_dd_duration_ms)}</td>
            <td class="trades">{num(p.metrics.total_trades)}</td>
            <td class:strong={i === 0 && sortCol === 'return'}>{p.metrics.sharpe_ratio.toFixed(2)}</td>
            <td>{fmtAvgTimeHours(p.metrics.avg_trade_duration_min)}</td>
            <td>{fmtMaxTimeDays(p.metrics.max_trade_duration_min)}</td>
            <td>{num(p.config?.take_profit_pct).toFixed(1)}</td>
            <td>{num(p.config?.base_order_pct).toFixed(1)}</td>
            <td>{num(p.config?.max_so)}</td>
            <td>{num(p.config?.so_step_pct).toFixed(1)}</td>
            <td>{num(p.config?.so_volume_scale).toFixed(1)}</td>
            <td>{num(p.config?.so_step_scale).toFixed(1)}</td>
            <td>{p.quality_score != null ? p.quality_score.toFixed(2) : '–'}</td>
            <td class="col-export">
              <button
                type="button"
                class="export-btn"
                title="Экспорт этой точки в config_export.yaml"
                disabled={exportingRank !== null || !symbol}
                onclick={(e) => { e.stopPropagation(); exportPoint(p) }}
              >
                {exportingRank === (p.rank + '-' + p.config.max_so) ? '…' : '⤓'}
              </button>
            </td>
          </tr>
        {/each}
        {#if sorted.length === 0}
          <tr>
            <td colspan={16} class="empty">
              {#if maxDdFilterApplied != null}
                No rows with MaxDD ≤ {maxDdFilterApplied}%
              {:else}
                No results
              {/if}
            </td>
          </tr>
        {/if}
      </tbody>
    </table>
  </div>
  {#if exportError}
    <div class="export-status" class:err={exportError.startsWith('ERR')}>
      {exportError}
    </div>
  {/if}
</div>

<style>
  .table-wrap {
    display: flex;
    flex-direction: column;
    height: 100%;
    min-height: 0;
    background: var(--c-panel);
    border-left: 0.5px solid var(--c-border-soft);
  }

  .table-scroll {
    flex: 1;
    min-height: 0;
    overflow: auto;
  }

  .th-btn {
    display: block;
    width: 100%;
    padding: 0;
    margin: 0 0 4px;
    border: none;
    background: transparent;
    font: inherit;
    color: inherit;
    text-align: left;
    cursor: pointer;
  }
  .th-btn:hover { color: var(--c-ink); }

  .col-filter {
    width: 100%;
    box-sizing: border-box;
    padding: 2px 4px;
    font-size: 10px;
    border: 0.5px solid var(--c-border-soft);
    border-radius: 4px;
    background: var(--c-panel-2);
  }

  .col-filter:focus {
    outline: none;
    border-color: var(--c-pos);
  }

  .col-num {
    width: 36px;
    text-align: center;
  }

  .col-export {
    width: 56px;
    text-align: center;
  }

  .export-btn {
    border: 0.5px solid var(--c-border-soft);
    background: var(--c-panel-2);
    color: var(--c-ink);
    border-radius: 4px;
    width: 26px;
    height: 22px;
    font-size: 12px;
    line-height: 1;
    cursor: pointer;
  }

  .export-btn:hover:not(:disabled) {
    border-color: var(--c-pos);
    color: var(--c-pos);
  }

  .export-btn:disabled {
    opacity: 0.4;
    cursor: default;
  }

  .export-status {
    padding: 6px 10px;
    font-size: 11px;
    color: var(--c-pos);
    border-top: 0.5px solid var(--c-border-soft);
    background: var(--c-panel-2);
  }

  .export-status.err {
    color: var(--c-neg);
  }

  .rank-badge {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 20px;
    height: 20px;
    border-radius: 50%;
    font-size: 10px;
    font-weight: 500;
    background: var(--c-panel-2);
    color: var(--c-ink-soft);
  }

  .rank-badge.top {
    background: var(--c-ink);
    color: var(--c-panel);
  }

  .ret {
    color: var(--c-pos);
    font-weight: 500;
  }

  .ret.neg {
    color: var(--c-neg);
  }

  .dd {
    color: var(--c-neg);
  }

  .trades {
    text-align: right;
    font-variant-numeric: tabular-nums;
    color: var(--c-ink-soft);
  }

  td.strong {
    font-weight: 600;
  }

  .empty {
    text-align: center;
    color: var(--c-ink-faint);
    padding: 24px;
  }
</style>
