<script lang="ts">
  import CircleAlert from '@lucide/svelte/icons/circle-alert';
  import CircleCheck from '@lucide/svelte/icons/circle-check';
  import CircleX from '@lucide/svelte/icons/circle-x';
  import ClipboardCopy from '@lucide/svelte/icons/clipboard-copy';
  import Globe from '@lucide/svelte/icons/globe';
  import LogIn from '@lucide/svelte/icons/log-in';
  import Play from '@lucide/svelte/icons/play';
  import RotateCw from '@lucide/svelte/icons/rotate-cw';
  import Square from '@lucide/svelte/icons/square';
  import Button from '@3pino/ui-kit-web/Button.svelte';
  import Section from '@3pino/ui-kit-web/Section.svelte';
  import SettingRow from '@3pino/ui-kit-web/SettingRow.svelte';
  import StatusLine from '@3pino/ui-kit-web/StatusLine.svelte';
  import { checkSummary, SERVICE_LABEL, sortChecks, tailnetLabel } from '../lib/checks';
  import { errorText } from '../lib/errors';
  import { hub } from '../lib/hub.svelte';
  import { isAndroid, native, type CheckItem } from '../lib/native';
  import { ui } from '../lib/ui.svelte';
  import Page from './Page.svelte';

  const status = $derived(hub.status);
  const running = $derived(status?.state === 'running');
  const ts = $derived(status?.tailscale ?? null);
  const checks = $derived(sortChecks(status?.checks ?? []));
  const summary = $derived(checkSummary(status?.checks ?? []));

  let busy = $state(false);
  let internet = $state<{ viaProxy: string; direct: string } | null>(null);
  let testing = $state(false);
  let showPeers = $state(false);

  async function run(task: () => Promise<unknown>, done?: string) {
    busy = true;
    try {
      await task();
      if (done) ui.toast(done);
    } catch (e) {
      ui.toast(errorText(e), 'error');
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
      title: '常駐サービスを止めますか？',
      body: 'tailnet とプロキシが止まります。AdGuard がプロキシに pinohub を使っていると、その間は通信できません。',
      okLabel: '止める',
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
      ui.toast(r.path ? 'レポートをコピーしました（ファイルにも保存しました）' : 'レポートをコピーしました');
    });
  }

  async function signIn(url: string) {
    const { openUrl } = await import('@tauri-apps/plugin-opener');
    await openUrl(url);
  }

  async function runAction(c: CheckItem) {
    await run(async () => {
      const { ok } = await native.runAction(c.action);
      if (!ok) {
        ui.toast('AdGuard の「オートメーション」のパスワードが要ります', 'error', {
          label: '入れる',
          run: () => ui.openSettings('adguard'),
        });
      }
    });
  }

  const levelIcon = (c: CheckItem) => (c.level === 'ok' ? CircleCheck : c.level === 'warn' ? CircleAlert : CircleX);
  const isFailure = (text: string) => text.startsWith('failed');
</script>

<Page title="ホーム" header={false}>
  {#if !isAndroid}
    <Section title="pinohub">
      <p class="empty">
        デスクトップ版は準備中です。いまの pinohub は、Android で tailnet と AdGuard・AdGuard VPN を同時に使うためのアプリです。
      </p>
    </Section>
  {:else if !status}
    {#if hub.error}
      <StatusLine kind="error">{hub.error}</StatusLine>
    {:else}
      <StatusLine busy>読み込んでいます</StatusLine>
    {/if}
  {:else}
    <Section title="常駐サービス">
      <SettingRow name={SERVICE_LABEL[status.state]} description={running ? `プロキシ 127.0.0.1:${status.proxyPort}` : status.lastError}>
        {#snippet control()}
          <div class="row">
            {#if status.state === 'stopped'}
              <Button variant="primary" icon={Play} disabled={busy} onclick={start}>始める</Button>
            {:else}
              <Button icon={RotateCw} disabled={busy} onclick={() => run(native.restart)}>やり直す</Button>
              <Button icon={Square} disabled={busy} onclick={stop}>止める</Button>
            {/if}
          </div>
        {/snippet}
      </SettingRow>
    </Section>

    {#if running}
      <Section title="tailnet">
        <SettingRow name={tailnetLabel(ts)} description={ts && ts.selfIps.length ? `${ts.selfName}  ${ts.selfIps[0]}` : undefined}>
          {#snippet control()}
            {#if ts?.authUrl}
              {@const url = ts.authUrl}
              <Button variant="primary" icon={LogIn} onclick={() => signIn(url)}>ログインのリンクを開く</Button>
            {/if}
          {/snippet}
        </SettingRow>
        {#each ts?.health ?? [] as h (h)}
          <StatusLine kind="warn">{h}</StatusLine>
        {/each}
        {#if ts && ts.peers.length > 0}
          <SettingRow
            name="ほかのデバイス"
            description={`${ts.peers.filter((p) => p.online).length} / ${ts.peers.length} 台がオンライン`}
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

      <Section title="つながりの確認">
        <StatusLine kind={summary.kind}>{summary.text}</StatusLine>
        {#each checks as c (c.what)}
          <SettingRow name={c.what} description={c.fix || undefined} icon={levelIcon(c)}>
            {#snippet control()}
              {#if c.action}
                <Button variant={c.level === 'ok' ? 'default' : 'primary'} disabled={busy} onclick={() => runAction(c)}>{c.actionLabel}</Button>
              {/if}
            {/snippet}
          </SettingRow>
        {/each}
      </Section>
    {/if}

    <Section title="調べる">
      {#if running}
        <SettingRow name="インターネットの確認" description="pinohub を通したときと、通さないときの、外から見えるアドレス" icon={Globe}>
          {#snippet control()}
            <Button disabled={testing} onclick={testInternet}>{testing ? '確認しています' : '確かめる'}</Button>
          {/snippet}
        </SettingRow>
        {#if internet}
          <dl class="internet selectable">
            <dt>pinohub を通す</dt>
            <dd class:error-text={isFailure(internet.viaProxy)}>{internet.viaProxy}</dd>
            <dt>通さない</dt>
            <dd class:error-text={isFailure(internet.direct)}>{internet.direct}</dd>
          </dl>
        {/if}
      {/if}
      <SettingRow name="レポートをコピー" description="状態・設定（秘密は伏せる）・ログをまとめて、クリップボードへ" icon={ClipboardCopy}>
        {#snippet control()}
          <Button disabled={busy} onclick={copyReport}>コピー</Button>
        {/snippet}
      </SettingRow>
      <p class="small muted">pinohub v{status.version} ・ コア {status.coreVersion}</p>
    </Section>
  {/if}
</Page>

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
  .internet dd {
    margin: 0;
    overflow-wrap: anywhere;
  }
</style>
