<script lang="ts">
  import { onMount } from 'svelte';
  import MonitorSmartphone from '@lucide/svelte/icons/monitor-smartphone';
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

  onMount(() => {
    void read();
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
{/if}
