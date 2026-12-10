<script lang="ts">
  import CircleAlert from '@lucide/svelte/icons/circle-alert';
  import CircleCheck from '@lucide/svelte/icons/circle-check';
  import CircleX from '@lucide/svelte/icons/circle-x';
  import ClipboardCopy from '@lucide/svelte/icons/clipboard-copy';
  import Globe from '@lucide/svelte/icons/globe';
  import LogIn from '@lucide/svelte/icons/log-in';
  import Play from '@lucide/svelte/icons/play';
  import Power from '@lucide/svelte/icons/power';
  import RotateCw from '@lucide/svelte/icons/rotate-cw';
  import LoginDialog from './LoginDialog.svelte';
  import Button from '@3pino/ui-kit-web/Button.svelte';
  import Section from '@3pino/ui-kit-web/Section.svelte';
  import SettingRow from '@3pino/ui-kit-web/SettingRow.svelte';
  import StatusLine from '@3pino/ui-kit-web/StatusLine.svelte';
  import { routeGroups, serviceLabel, serviceLevel, sortChecks, tailnetLabel } from '../lib/checks';
  import { errorText, isVpnProblem } from '../lib/errors';
  import { showError } from '../lib/showError';
  import { hub } from '../lib/hub.svelte';
  import { isAndroid, native, type CheckItem, type CheckLevel } from '../lib/native';
  import { ui } from '../lib/ui.svelte';
  import Page from './Page.svelte';

  const status = $derived(hub.status);
  const running = $derived(status?.state === 'running');
  const ts = $derived(status?.tailscale ?? null);
  // Only the problems are listed (under the service state); when there are none, the state has a check mark.
  const problems = $derived(sortChecks(status?.checks ?? []).filter((c) => c.level !== 'ok'));
  const level = $derived(status ? serviceLevel(status) : null);

  let busy = $state(false);
  let internet = $state<{ viaProxy: string; direct: string } | null>(null);
  let testing = $state(false);
  let showPeers = $state(false);
  let loginUrl = $state<string | null>(null);

  async function run(task: () => Promise<unknown>, done?: string) {
    busy = true;
    try {
      await task();
      if (done) ui.toast(done);
    } catch (e) {
      showError(e);
    } finally {
      busy = false;
      void hub.refresh();
    }
  }

  async function start() {
    if (status && !status.notifications) await native.requestNotifications().catch(() => {});
    await run(native.start);
  }

  async function stop() {
    const ok = await ui.confirm({
      title: '常駐サービスを停止しますか？',
      body: status?.routing.adguard ? '停止している間は、AdGuard 経由の通信も停止します。' : '停止している間は、tailnet に接続できません。',
      okLabel: '停止',
      danger: true,
    });
    if (ok) await run(native.stop);
  }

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

  async function copyReport() {
    await run(async () => {
      const r = await native.copyReport();
      if (r.path) ui.toast(`コピーしました（${r.path} にも保存）`, 'info', { label: '開く', run: () => void native.openSaved() });
      else ui.toast('コピーしました');
    });
  }

  async function runAction(c: CheckItem) {
    if (c.action === 'settings_tunnel') return ui.openSettings('tunnel');
    await runNative(c.action);
  }

  /** A HubPlugin action; those that drive AdGuard need its Automation password. */
  async function runNative(action: string) {
    await run(async () => {
      const { ok } = await native.runAction(action);
      if (!ok) {
        ui.toast('オートメーションのパスワードが必要です', 'error', {
          label: '設定する',
          run: () => ui.openSettings('adguard'),
        });
      }
    });
  }

  const levelIcon = (l: CheckLevel) => (l === 'ok' ? CircleCheck : l === 'warn' ? CircleAlert : CircleX);
  const isFailure = (text: string) => text.startsWith('failed');
</script>

<Page title="ホーム" header={false}>
  {#if !isAndroid}
    <Section title="pinohub">
      <p class="empty">デスクトップ版は準備中です。</p>
    </Section>
  {:else if !status}
    {#if hub.error}
      <StatusLine kind="error">{hub.error}</StatusLine>
    {:else}
      <StatusLine busy>読み込み中</StatusLine>
    {/if}
  {:else}
    <Section title="常駐サービス">
      <SettingRow
        name={serviceLabel(status)}
        description={running ? undefined : status.lastError}
        icon={level ? levelIcon(level) : undefined}
        class={level ? `service-${level}` : ''}
      >
        {#snippet control()}
          <div class="row">
            {#if status.state === 'stopped'}
              {#if isVpnProblem(status.lastError)}
                <Button disabled={busy} onclick={() => runNative('vpn_settings')}>VPN の設定</Button>
              {/if}
              <Button variant="primary" icon={Play} disabled={busy} onclick={start}>起動</Button>
            {:else}
              <Button icon={RotateCw} disabled={busy} onclick={() => run(native.restart)}>再起動</Button>
              <Button icon={Power} disabled={busy} onclick={stop}>停止</Button>
            {/if}
          </div>
        {/snippet}
      </SettingRow>
      {#each level ? problems : [] as c (c.what)}
        <SettingRow name={c.what} description={c.fix || undefined} icon={levelIcon(c.level)} class={`check-${c.level}`}>
          {#snippet control()}
            {#if c.action}
              <Button variant="primary" disabled={busy} onclick={() => runAction(c)}>{c.actionLabel}</Button>
            {/if}
          {/snippet}
        </SettingRow>
      {/each}
      {#if running}
        <dl class="route">
          {#each routeGroups(status.routing) as g (g.name)}
            <dt>{g.name}</dt>
            <dd>
              <ol>
                {#each g.steps as s (s)}
                  <li>{s}</li>
                {/each}
              </ol>
            </dd>
          {/each}
        </dl>
      {/if}
    </Section>

    {#if running}
      <Section title="tailnet">
        <SettingRow name={tailnetLabel(ts)} description={ts && ts.selfIps.length ? `${ts.selfName}  ${ts.selfIps[0]}` : undefined}>
          {#snippet control()}
            {#if ts?.authUrl}
              {@const url = ts.authUrl}
              <Button variant="primary" icon={LogIn} onclick={() => (loginUrl = url)}>ログイン</Button>
            {/if}
          {/snippet}
        </SettingRow>
        {#each ts?.health ?? [] as h (h)}
          <StatusLine kind="warn">{h}</StatusLine>
        {/each}
        {#if ts && ts.peers.length > 0}
          <SettingRow
            name="他のデバイス"
            description={`オンライン ${ts.peers.filter((p) => p.online).length} / ${ts.peers.length}`}
            onclick={() => (showPeers = !showPeers)}
          />
          {#if showPeers}
            <ul class="peers selectable">
              {#each ts.peers as p (p.name + p.ip)}
                <li class:muted={!p.online}>
                  <span class="grow">{p.name}</span>
                  <span class="small muted">{p.path}</span>
                  <span class="small mono">{p.ip}</span>
                </li>
              {/each}
            </ul>
          {/if}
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
            <dt>pinohub 経由</dt>
            <dd class:error-text={isFailure(internet.viaProxy)}>{internet.viaProxy}</dd>
            <dt>直接接続</dt>
            <dd class:error-text={isFailure(internet.direct)}>{internet.direct}</dd>
          </dl>
        {/if}
      {/if}
      <SettingRow name="レポート" icon={ClipboardCopy}>
        {#snippet control()}
          <Button disabled={busy} onclick={copyReport}>コピー</Button>
        {/snippet}
      </SettingRow>
    </Section>
  {/if}
</Page>

{#if loginUrl && status}
  <LoginDialog authUrl={loginUrl} hostname={status.hostname} onclose={() => (loginUrl = null)} />
{/if}

<style>
  .peers {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: var(--space-2);
  }
  .peers li {
    display: flex;
    align-items: baseline;
    gap: var(--space-4);
  }
  .mono {
    font-family: var(--font-mono, monospace);
  }
  .internet {
    margin: 0;
    display: grid;
    grid-template-columns: auto 1fr;
    gap: var(--space-2) var(--space-5);
    font-size: var(--fs-sm);
  }
  .route {
    margin: 0;
    display: grid;
    grid-template-columns: auto 1fr;
    gap: var(--space-4) var(--space-5);
    font-size: var(--fs-sm);
  }
  .route dt {
    color: var(--text-muted);
  }
  .route dd {
    margin: 0;
  }
  .route ol {
    margin: 0;
    padding-left: 1.4em;
    display: flex;
    flex-direction: column;
    gap: var(--space-1);
  }
  .internet dd {
    margin: 0;
    overflow-wrap: anywhere;
  }
</style>
