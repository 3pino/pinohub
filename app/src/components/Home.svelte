<script lang="ts">
  import CircleAlert from '@lucide/svelte/icons/circle-alert';
  import CircleCheck from '@lucide/svelte/icons/circle-check';
  import ClipboardCopy from '@lucide/svelte/icons/clipboard-copy';
  import Globe from '@lucide/svelte/icons/globe';
  import LogIn from '@lucide/svelte/icons/log-in';
  import LoginDialog from './LoginDialog.svelte';
  import PcLoginDialog from './PcLoginDialog.svelte';
  import PcOtherApps from './PcOtherApps.svelte';
  import Button from '@3pino/ui-kit-web/Button.svelte';
  import Section from '@3pino/ui-kit-web/Section.svelte';
  import SettingRow from '@3pino/ui-kit-web/SettingRow.svelte';
  import StatusLine from '@3pino/ui-kit-web/StatusLine.svelte';
  import { onMount } from 'svelte';
  import TailnetDevices from './TailnetDevices.svelte';
  import { devices } from '../lib/devices';
  import { pcTunnelLabel, serverLabel, tailnetLabel } from '../lib/checks';
  import { errorText } from '../lib/errors';
  import { showError } from '../lib/showError';
  import { hub } from '../lib/hub.svelte';
  import { isAndroid, native, type ReportProgress, type ServerStatus } from '../lib/native';
  import { onPcSettingsChanged } from '../lib/pcSettings';
  import { showProgress } from '../lib/reportProgress';
  import { ui } from '../lib/ui.svelte';
  import Page from '@3pino/ui-kit-web/Page.svelte';
  import ProgressBar from './ProgressBar.svelte';
  import ServiceStatus from './ServiceStatus.svelte';

  const status = $derived(hub.status);
  const server = $derived(hub.server);
  const running = $derived(status?.state === 'running');
  const ts = $derived(status?.tailscale ?? null);

  let busy = $state(false);
  let internet = $state<{ viaProxy: string; direct: string } | null>(null);
  let testing = $state(false);
  // A control server of the user's own (not Tailscale): there is no Tailscale console for it
  let controlUrl = $state<string | null>(null);
  onMount(() => {
    const load = () => {
      const read = isAndroid ? native.getSettings() : native.tunnelOptions();
      read.then((o) => (controlUrl = o.controlUrl.trim())).catch(() => {});
    };
    load();
    return onPcSettingsChanged(load);
  });
  let loginUrl = $state<string | null>(null);
  let pcLoginUrl = $state<string | null>(null);

  async function testInternet() {
    testing = true;
    try {
      internet = await native.testInternet();
    } catch (e) {
      ui.toast(errorText(e), 'error');
    } finally {
      testing = false;
    }
  }

  // The report takes a while when the connection is bad: show how far it is.
  let reportProgress = $state<ReportProgress | null>(null);

  async function copyReport() {
    busy = true;
    reportProgress = { running: true, done: 0, total: 1, percent: 0, label: '' };
    // An answer can arrive after the report is done: it must not bring the bar back
    let active = true;
    const timer = setInterval(() => {
      native
        .reportProgress()
        .then((p) => {
          if (showProgress(active, p)) reportProgress = p;
        })
        .catch(() => {});
    }, 250);
    try {
      const r = await native.copyReport();
      if (r.path) ui.toast(`コピーしました（${r.path} にも保存）`, 'info', { label: '開く', run: () => void native.openSaved() });
      else ui.toast('コピーしました');
    } catch (e) {
      showError(e);
    } finally {
      active = false;
      clearInterval(timer);
      reportProgress = null;
      busy = false;
    }
  }

  const isFailure = (text: string) => text.startsWith('failed');
</script>

{#snippet serverRow(s: ServerStatus, serviceRunning: boolean)}
  {#if !s.url}
    <SettingRow name="サーバーを設定してください" icon={CircleAlert} class="check-warn">
      {#snippet control()}
        <Button variant="primary" onclick={() => ui.openSettings('server')}>設定</Button>
      {/snippet}
    </SettingRow>
  {:else}
    <SettingRow
      name={serverLabel(s, serviceRunning)}
      description={s.state === 'connected' ? undefined : s.error || undefined}
      icon={s.state === 'connected' ? CircleCheck : undefined}
      class={s.state === 'connected' ? 'check-ok' : ''}
      onclick={() => ui.openSettings('server')}
    />
  {/if}
{/snippet}

{#snippet reportRow()}
  <SettingRow name="レポート" icon={ClipboardCopy}>
    {#snippet control()}
      <Button disabled={busy} onclick={copyReport}>コピー</Button>
    {/snippet}
  </SettingRow>
  {#if reportProgress}
    <div class="report-progress">
      <div class="row">
        <span class="grow">レポートの作成中</span>
        <span class="small muted">{reportProgress.percent}%</span>
      </div>
      <ProgressBar percent={reportProgress.percent} label="レポートの作成中" />
      {#if reportProgress.label}<span class="small muted">{reportProgress.label}</span>{/if}
    </div>
  {/if}
{/snippet}

<Page title="ホーム" header={false}>
  {#if !isAndroid}
    <Section title="サーバー">
      {#if !server}
        <StatusLine busy>読み込み中</StatusLine>
      {:else}
        {@render serverRow(server, true)}
      {/if}
    </Section>
    {#if hub.pcTunnel && hub.pcTunnel.state !== 'missing'}
      {@const t = hub.pcTunnel}
      {@const list = t.state === 'running' ? devices(t.hostname, t.selfIp, t.selfDns, t.peers) : []}
      <Section title="tailnet">
        <PcOtherApps problemsOnly />
        {#if list.length > 0}
          <TailnetDevices devices={list} console={controlUrl === ''} />
        {:else}
          <SettingRow
            name={pcTunnelLabel(t)}
            description={t.state === 'off' ? undefined : [t.hostname, t.selfIp, t.network].filter(Boolean).join('  ')}
            icon={t.state === 'running' ? CircleCheck : undefined}
            class={t.state === 'running' ? 'check-ok' : ''}
            onclick={t.state === 'login' && t.authUrl ? undefined : () => ui.openSettings('tunnel')}
          >
            {#snippet control()}
              {#if t.state === 'login' && t.authUrl}
                {@const url = t.authUrl}
                <Button variant="primary" icon={LogIn} onclick={() => (pcLoginUrl = url)}>ログイン</Button>
              {/if}
            {/snippet}
          </SettingRow>
        {/if}
      </Section>
    {/if}
    <Section title="診断">
      {@render reportRow()}
    </Section>
  {:else if !status}
    {#if hub.error}
      <StatusLine kind="error">{hub.error}</StatusLine>
    {:else}
      <StatusLine busy>読み込み中</StatusLine>
    {/if}
  {:else}
    <Section title="常駐サービス">
      <ServiceStatus {status} />
    </Section>

    <Section title="サーバー">
      {@render serverRow(status.server, running)}
    </Section>

    {#if running}
      {@const list = ts?.state === 'Running' && !ts.error ? devices(ts.selfName, ts.selfIps[0] ?? '', ts.selfDns, ts.peers) : []}
      <Section title="tailnet">
        {#if list.length === 0}
          <SettingRow name={tailnetLabel(ts)} description={ts && ts.selfIps.length ? `${ts.selfName}  ${ts.selfIps[0]}` : undefined}>
            {#snippet control()}
              {#if ts?.authUrl}
                {@const url = ts.authUrl}
                <Button variant="primary" icon={LogIn} onclick={() => (loginUrl = url)}>ログイン</Button>
              {/if}
            {/snippet}
          </SettingRow>
        {/if}
        {#each ts?.health ?? [] as h (h)}
          <StatusLine kind="warn">{h}</StatusLine>
        {/each}
        {#if list.length > 0}
          <TailnetDevices devices={list} console={controlUrl === ''} />
        {/if}
      </Section>
    {/if}

    <Section title="診断">
      {#if running}
        <SettingRow name="外部 IP アドレス" icon={Globe}>
          {#snippet control()}
            <Button disabled={testing} onclick={testInternet}>{testing ? '確認中' : '確認'}</Button>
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
      {@render reportRow()}
    </Section>
  {/if}
</Page>

{#if pcLoginUrl && hub.pcTunnel}
  <PcLoginDialog authUrl={pcLoginUrl} hostname={hub.pcTunnel.hostname} onclose={() => (pcLoginUrl = null)} />
{/if}

{#if loginUrl && status}
  <LoginDialog authUrl={loginUrl} hostname={status.hostname} onclose={() => (loginUrl = null)} />
{/if}

<style>
  .report-progress {
    display: flex;
    flex-direction: column;
    gap: var(--space-2);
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
