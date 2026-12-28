<script lang="ts">
  import type { MonthlyReturnYear } from '../services/core_client'

  interface Props {
    equityCurve?: { timestamp: number; equity: number }[]
    visible?: boolean
    /** Серверные помесячные доходности (по ПОЛНОЙ кривой). Приоритетнее пересчёта. */
    monthlyReturns?: MonthlyReturnYear[]
  }

  let { equityCurve = [], visible = false, monthlyReturns }: Props = $props()

  type YearRow = {
    year: number
    months: Array<number | null> // percent (1 decimal) or null
    yearTotal: number | null
  }

  // Помесячная доходность: берём серверные данные (считаются по ПОЛНОЙ кривой
  // эквити, без сжатия для UI). Иначе — пересчёт из кривой на клиенте (fallback
  // для старых результатов; может давать пустые/нулевые месяцы на сжатой кривой).
  const monthlyRows = $derived.by((): YearRow[] => {
    if (monthlyReturns && monthlyReturns.length > 0) {
      return monthlyReturns.map((r) => ({ year: r.year, months: r.months, yearTotal: r.year_total }))
    }
    if (!equityCurve || equityCurve.length === 0) return []
    const byMonth = new Map<number, { first?: number; last?: number }[]>()
    for (const pt of equityCurve) {
      const d = new Date(pt.timestamp)
      const y = d.getUTCFullYear()
      const m = d.getUTCMonth()
      if (!byMonth.has(y)) {
        byMonth.set(y, Array.from({ length: 12 }, () => ({} as { first?: number; last?: number })))
      }
      const arr = byMonth.get(y)!
      const cell = arr[m]
      if (cell.first === undefined) cell.first = pt.equity
      cell.last = pt.equity
    }

    const rows: YearRow[] = []
    for (const [year, arr] of Array.from(byMonth.entries()).sort((a, b) => a[0] - b[0])) {
      const months: Array<number | null> = []
      let yearStart: number | null = null
      let yearEnd: number | null = null
      for (let i = 0; i < 12; i++) {
        const cell = arr[i]
        if (cell.first !== undefined && cell.last !== undefined && cell.first > 0) {
          const pct = ((cell.last - cell.first) / cell.first) * 100
          months.push(Math.round(pct * 10) / 10)
          if (yearStart === null) yearStart = cell.first
          yearEnd = cell.last
        } else {
          months.push(null)
        }
      }
      const yearTotal = yearStart !== null && yearEnd !== null && yearStart > 0 ? Math.round(((yearEnd - yearStart) / yearStart) * 100 * 10) / 10 : null
      rows.push({ year, months, yearTotal })
    }
    return rows
  })
</script>

{#if visible && monthlyRows.length > 0}
  <div class="monthly-returns">
    <table class="data-table">
      <thead>
        <tr>
          <th class="year-col">Year</th>
          {#each ['Jan','Feb','Mar','Apr','May','Jun','Jul','Aug','Sep','Oct','Nov','Dec'] as m}
            <th>{m}</th>
          {/each}
          <th class="year-total">Year</th>
        </tr>
      </thead>
      <tbody>
        {#each monthlyRows as row}
          <tr>
            <td class="year-col">{row.year}</td>
            {#each row.months as v}
              <td class={v == null ? 'empty' : (v > 0 ? 'pos' : (v < 0 ? 'neg' : 'zero'))}>
                {#if v != null}{v.toFixed(1)}{/if}
              </td>
            {/each}
            <td class="year-total {row.yearTotal == null ? '' : (row.yearTotal > 0 ? 'pos' : (row.yearTotal < 0 ? 'neg' : 'zero'))}">
              {#if row.yearTotal != null}{row.yearTotal.toFixed(1)}{/if}
            </td>
          </tr>
        {/each}
      </tbody>
    </table>
  </div>
{/if}

<style>
  .monthly-returns {
    position: absolute;
    left: 10px;
    top: 10px;
    z-index: 8;
    background: var(--c-panel);
    border: 1px solid var(--c-border-soft);
    box-shadow: 0 6px 18px rgba(0,0,0,0.18);
    padding: 8px;
    border-radius: 6px;
    font-size: 12px;
    max-width: calc(100% - 20px);
    overflow: auto;
  }
  table { border-collapse: collapse; }
  .year-col { font-weight: 600; padding-right: 8px; text-align: left; min-width: 48px; }
  .year-total { font-weight: 600; padding-left: 8px; }
  td.empty { color: var(--c-ink-faint); }
  td.pos { color: var(--c-pos); font-weight: 600; }
  td.neg { color: var(--c-neg); font-weight: 600; }
  td.zero { color: var(--c-ink-soft); }
</style>

