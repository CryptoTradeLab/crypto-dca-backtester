<script lang="ts">
  import DataSettings from './data/DataSettings.svelte'
  import type { SettingsSection } from './NavPanel.svelte'

  interface Props {
    section?: SettingsSection
  }

  let { section = $bindable('data' as SettingsSection) }: Props = $props()

  const sectionTitles: Record<SettingsSection, string> = {
    data: 'Bar Database',
  }
</script>

<div class="settings-page">
  <div class="settings-content">
    <header class="content-header">
      <h1>{sectionTitles[section]}</h1>
    </header>
    <div class="content-body">
      {#if section === 'data'}
        <DataSettings />
      {/if}
    </div>
  </div>
</div>

<style>
  .settings-page {
    display: flex;
    flex-direction: column;
    flex: 1;
    min-height: 0;
    overflow: hidden;
  }

  .settings-content {
    display: flex;
    flex-direction: column;
    flex: 1;
    overflow: hidden;
    min-width: 0;
    background: var(--c-panel);
  }

  .content-header {
    flex: 0 0 auto;
    padding: 16px 20px 12px;
    border-bottom: 1px solid var(--c-border-soft);
  }

  .content-header h1 {
    font-family: var(--c-font-disp);
    font-size: 21px;
    font-weight: 700;
    letter-spacing: -0.01em;
    color: var(--c-ink);
  }

  .content-body {
    flex: 1;
    min-height: 0;
    overflow: auto;
  }
</style>
