<script lang="ts">
  import { onMount } from 'svelte';
  import MonitorSmartphone from '@lucide/svelte/icons/monitor-smartphone';
  import SegmentedButton from '@3pino/ui-kit-web/SegmentedButton.svelte';
  import SettingRow from '@3pino/ui-kit-web/SettingRow.svelte';
  import Toggle from '@3pino/ui-kit-web/Toggle.svelte';
  import { errorText } from '../lib/errors';
  import { native, type DisplayStatus } from '../lib/native';
  import { ui } from '../lib/ui.svelte';

  // A PC: a device on USB as an extra screen. The switch acts when it is turned (docs/display.md).
  let status = $state<DisplayStatus | null>(null);

  async function read() {
    try {
      status = await native.displayStatus();
    } catch {
      // The next read tries again
    }
  }

  // The size and the rate of the picture. They are read when a use starts, so they are fixed while it goes.
  const SCALES = [
    { value: '100', label: '100%' },
    { value: '75', label: '75%' },
    { value: '50', label: '50%' },
  ];
  const RATES = [
    { value: '60', label: '60 fps' },
    { value: '30', label: '30 fps' },
  ];
  let scale = $state('100');
  let fps = $state('60');

  async function readOptions() {
    try {
      const options = await native.displayOptions();
      scale = String(options.scale);
      fps = String(options.fps);
    } catch (e) {
      ui.toast(errorText(e), 'error');
    }
  }

  async function saveOptions(next: { scale: string; fps: string }) {
    try {
      await native.setDisplayOptions({ scale: Number(next.scale), fps: Number(next.fps) });
    } catch (e) {
      ui.toast(errorText(e), 'error');
    }
  }

  onMount(() => {
    void read();
    void readOptions();
    const timer = setInterval(() => void read(), 1000);
    return () => clearInterval(timer);
  });

  const on = $derived(status?.state === 'preparing' || status?.state === 'running');
  const description = $derived.by(() => {
    if (!status) return undefined;
    if (status.state === 'running') return '動作中';
    if (status.state === 'preparing' || status.state === 'error') return status.message;
    return undefined;
  });

  async function change(next: boolean) {
    try {
      await (next ? native.displayStart() : native.displayStop());
    } catch (e) {
      ui.toast(errorText(e), 'error');
    }
    await read();
  }
</script>

{#if status?.supported}
  <SettingRow name="Android デバイスを拡張画面にする" icon={MonitorSmartphone} {description}>
    {#snippet control()}
      <Toggle label="Android デバイスを拡張画面にする" checked={on} onchange={change} />
    {/snippet}
  </SettingRow>
  <SettingRow name="拡張画面の解像度">
    {#snippet control()}
      <div class="options" class:locked={on} inert={on}>
        <SegmentedButton
          label="拡張画面の解像度"
          options={SCALES}
          bind:value={scale}
          onchange={(value) => saveOptions({ scale: value, fps })}
        />
      </div>
    {/snippet}
  </SettingRow>
  <SettingRow name="拡張画面のフレームレート">
    {#snippet control()}
      <div class="options" class:locked={on} inert={on}>
        <SegmentedButton
          label="拡張画面のフレームレート"
          options={RATES}
          bind:value={fps}
          onchange={(value) => saveOptions({ scale, fps: value })}
        />
      </div>
    {/snippet}
  </SettingRow>
{/if}

<style>
  .locked {
    opacity: 0.5;
  }
</style>
