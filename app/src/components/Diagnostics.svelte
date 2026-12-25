<script lang="ts">
  import Activity from '@lucide/svelte/icons/activity';
  import Globe from '@lucide/svelte/icons/globe';
  import DiagnosticsPage from '@3pino/app-kit-web/diag/DiagnosticsPage.svelte';
  import Button from '@3pino/ui-kit-web/Button.svelte';
  import SettingRow from '@3pino/ui-kit-web/SettingRow.svelte';
  import { connectionSummary } from '../lib/checks';
  import { errorText } from '../lib/errors';
  import { hub } from '../lib/hub.svelte';
  import { isAndroid, native, type ConnectionResult } from '../lib/native';
  import { ui } from '../lib/ui.svelte';

  // 診断ログ: the shared page, plus Android's two checks of the connection. Each is a button of its own (they can take
  // long on a bad network, and the report must not wait for them); the report has their last results. One runs at a
  // time: the page does not rebuild the report while it is building it, so a second result would be left out.
  let { onback }: { onback: () => void } = $props();

  let page = $state<{ refresh: () => Promise<void> }>();
  const running = $derived(hub.status?.state === 'running');

  let internet = $state<{ viaProxy: string; direct: string } | null>(null);
  let checkingIp = $state(false);
  let connection = $state<ConnectionResult | null>(null);
  let testing = $state(false);
  const checking = $derived(testing || checkingIp);

  async function check(busy: (on: boolean) => void, work: () => Promise<unknown>) {
    busy(true);
    try {
      await work();
      // The report shown (and sent) has the new result
      await page?.refresh();
    } catch (e) {
      ui.toast(errorText(e), 'error');
    } finally {
      busy(false);
    }
  }

  const testConnection = () => check((on) => (testing = on), async () => (connection = await native.connectionTest()));
  const testInternet = () => check((on) => (checkingIp = on), async () => (internet = await native.testInternet()));

  const isFailure = (text: string) => text.startsWith('failed');
</script>

{#snippet checks()}
  <SettingRow
    name="通信テスト"
    description={connection ? connectionSummary(connection) : undefined}
    icon={Activity}
    class={connection && !connection.ok ? 'connection-failed check-bad' : ''}
  >
    {#snippet control()}
      <Button disabled={checking} onclick={testConnection}>{testing ? '確認中' : '確認'}</Button>
    {/snippet}
  </SettingRow>
  {#if running}
    <SettingRow name="外部 IP アドレス" icon={Globe}>
      {#snippet control()}
        <Button disabled={checking} onclick={testInternet}>{checkingIp ? '確認中' : '確認'}</Button>
      {/snippet}
    </SettingRow>
    {#if internet}
      <dl class="internet selectable">
        <dt>Pinohub 経由</dt>
        <dd class:error-text={isFailure(internet.viaProxy)}>{internet.viaProxy}</dd>
        <dt>直接接続</dt>
        <dd class:error-text={isFailure(internet.direct)}>{internet.direct}</dd>
      </dl>
    {/if}
  {/if}
{/snippet}

<DiagnosticsPage
  bind:this={page}
  {onback}
  notify={(text, kind, action) => ui.toast(text, kind, action)}
  extra={isAndroid ? checks : undefined}
/>

<style>
  :global(.connection-failed .setting-row-description) {
    color: var(--danger);
  }
  .internet {
    margin: 0;
    display: grid;
    grid-template-columns: auto 1fr;
    gap: var(--space-2) var(--space-5);
    font-size: var(--fs-sm);
  }
  .internet dd {
    margin: 0;
    overflow-wrap: anywhere;
  }
</style>
