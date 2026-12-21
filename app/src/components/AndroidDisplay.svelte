<script lang="ts">
  import SettingRow from '@3pino/ui-kit-web/SettingRow.svelte';
  import { settings } from '../lib/settings.svelte';
  import type { DisplayOrientation } from '../lib/native';

  // An Android device used as a PC's extra screen: the way up it is held in. It is read when the screen opens
  // (development/display.md).
  const ORIENTATIONS: { value: DisplayOrientation; label: string }[] = [
    { value: 'device', label: 'デバイスの設定に従う' },
    { value: 'auto', label: '自動回転' },
    { value: 'portrait', label: '縦長' },
    { value: 'landscape', label: '横長' },
  ];

  async function choose(select: HTMLSelectElement) {
    if (!settings.value) return;
    const before = settings.value.displayOrientation;
    const saved = await settings.save(
      { ...settings.value, displayOrientation: select.value as DisplayOrientation },
      { quiet: true },
    );
    // The list shows what is saved
    if (!saved) select.value = before;
  }
</script>

{#if settings.value}
  {@const value = settings.value}
  <SettingRow name="向き">
    {#snippet control()}
      <select
        class="select orientation"
        aria-label="拡張画面の向き"
        value={value.displayOrientation}
        disabled={settings.saving}
        onchange={(e) => void choose(e.currentTarget)}
      >
        {#each ORIENTATIONS as o (o.value)}
          <option value={o.value}>{o.label}</option>
        {/each}
      </select>
    {/snippet}
  </SettingRow>
{/if}

<style>
  .orientation {
    width: auto;
    min-width: 12em;
  }
</style>
