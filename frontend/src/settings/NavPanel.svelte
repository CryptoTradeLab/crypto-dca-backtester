<script lang="ts">
  export type SettingsSection = 'data'

  interface Props {
    section?: SettingsSection
  }

  let { section = $bindable('data' as SettingsSection) }: Props = $props()

  const mainItems: { key: SettingsSection; label: string; icon: string }[] = [
    { key: 'data', label: 'Data', icon: 'database' },
  ]
</script>

<nav class="nav-panel">
  <div class="nav-section">Settings</div>

  {#each mainItems as item}
    <button
      type="button"
      class="nav-item"
      class:active={section === item.key}
      onclick={() => (section = item.key)}
    >
      <span class="nav-icon" aria-hidden="true">
        {#if item.icon === 'database'}
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75">
            <ellipse cx="12" cy="5" rx="9" ry="3" />
            <path d="M3 5v14c0 1.66 4.03 3 9 3s9-1.34 9-3V5" />
            <path d="M3 12c0 1.66 4.03 3 9 3s9-1.34 9-3" />
          </svg>
        {/if}
      </span>
      {item.label}
    </button>
  {/each}
</nav>
