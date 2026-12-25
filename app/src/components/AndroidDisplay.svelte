<script lang="ts">
  import Select from '@3pino/ui-kit-web/Select.svelte';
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

  async function choose(displayOrientation: DisplayOrientation) {
    if (!settings.value) return;
    await settings.save({ ...settings.value, displayOrientation }, { quiet: true });
  }
</script>

{#if settings.value}
  {@const value = settings.value}
  <SettingRow name="向き">
    {#snippet control()}
      <Select
        class="orientation"
        label="拡張画面の向き"
        options={ORIENTATIONS}
        value={value.displayOrientation}
        disabled={settings.saving}
        onchange={(v) => void choose(v)}
      />
    {/snippet}
  </SettingRow>
{/if}

<style>
  :global(.setting-row .orientation) {
    width: auto;
    min-width: 12em;
  }
</style>
