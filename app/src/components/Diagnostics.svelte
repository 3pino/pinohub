<script lang="ts">
  import Activity from '@lucide/svelte/icons/activity';
  import Globe from '@lucide/svelte/icons/globe';
  import Monitor from '@lucide/svelte/icons/monitor';
  import DiagnosticsPage from '@3pino/app-kit-web/diag/DiagnosticsPage.svelte';
  import Button from '@3pino/ui-kit-web/Button.svelte';
  import SettingRow from '@3pino/ui-kit-web/SettingRow.svelte';
  import { onMount } from 'svelte';
  import { connectionSummary } from '../lib/checks';
  import { errorText } from '../lib/errors';
  import { hub } from '../lib/hub.svelte';
  import { isAndroid, native, type ConnectionResult, type DisplayStatus } from '../lib/native';
  import { ui } from '../lib/ui.svelte';

  // 診断ログ: the shared page, plus Android's two checks of the connection and a Windows PC's diagnosis of the extra
  // screen's delay. Each is a button of its own (they can take long, and the report must not wait for them); the report
  // has their last results. One check of the connection runs at a time: the page does not rebuild the report while it
  // is building it, so a second result would be left out.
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

  let display = $state<DisplayStatus | null>(null);
  const diagnosis = $derived(display?.diagnosis ?? 'off');
  const goes = (state: DisplayStatus['diagnosis']) => state === 'preparing' || state === 'running';
  const diagnosing = $derived(goes(diagnosis));
  const diagnosisText = $derived.by(() => {
    switch (diagnosis) {
      case 'preparing':
        return display?.state === 'preparing' ? display.message : '準備中';
      case 'running':
        return '診断中';
      case 'done':
        return '完了';
      case 'error':
        return display?.diagnosisError;
      default:
        return undefined;
    }
  });

  async function readDisplay() {
    try {
      const now = await native.displayStatus();
      const ended = diagnosing && !goes(now.diagnosis);
      display = now;
      // The report shown (and sent) has what was found
      if (ended) await page?.refresh();
    } catch {
      // The next read tries again
    }
  }

  async function diagnose() {
    try {
      await (diagnosing ? native.displayDiagnoseStop() : native.displayDiagnose());
      await readDisplay();
    } catch (e) {
      ui.toast(errorText(e), 'error');
    }
  }

  onMount(() => {
    if (isAndroid) return;
    void readDisplay();
    const timer = setInterval(() => void readDisplay(), 500);
    return () => clearInterval(timer);
  });
</script>

{#snippet extraScreen()}
  <SettingRow
    name="拡張画面の診断"
    description={diagnosisText}
    icon={Monitor}
    busy={diagnosing}
    class="screen-diagnosis {diagnosis === 'error' ? 'connection-failed check-bad' : ''}"
  >
    {#snippet control()}
      <Button onclick={diagnose}>{diagnosing ? '中止' : '開始'}</Button>
    {/snippet}
  </SettingRow>
{/snippet}

{#snippet checks()}
  <SettingRow
    name="通信テスト"
    description={connection ? connectionSummary(connection) : undefined}
    icon={Activity}
    class={connection && !connection.ok ? 'connection-failed check-bad' : ''}
  >
    {#snippet control()}
      <Button busy={testing} disabled={checking} onclick={testConnection}>確認</Button>
    {/snippet}
  </SettingRow>
  {#if running}
    <SettingRow name="外部 IP アドレス" icon={Globe}>
      {#snippet control()}
        <Button busy={checkingIp} disabled={checking} onclick={testInternet}>確認</Button>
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
  extra={isAndroid ? checks : display?.diagnosable ? extraScreen : undefined}
/>

<style>
  /* 診断中の loader は、アイコンと入れ替わるので、直後から出す（200ms の遅れの間、アイコンの場所を空けない） */
  :global(.screen-diagnosis) {
    --loader-delay: 0ms;
  }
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
