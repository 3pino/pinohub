<script lang="ts">
  import { onMount } from 'svelte';
  import Download from '@lucide/svelte/icons/download';
  import ExternalLink from '@lucide/svelte/icons/external-link';
  import Package from '@lucide/svelte/icons/package';
  import RefreshCw from '@lucide/svelte/icons/refresh-cw';
  import Button from '@3pino/ui-kit-web/Button.svelte';
  import Section from '@3pino/ui-kit-web/Section.svelte';
  import SettingRow from '@3pino/ui-kit-web/SettingRow.svelte';
  import StatusLine from '@3pino/ui-kit-web/StatusLine.svelte';
  import { appAction, installErrorText, SHIZUKU_SOURCES, shizukuLabel } from '../lib/apps';
  import { errorText } from '../lib/errors';
  import { openExternal } from '../lib/open';
  import { isAndroid, native, type CatalogApp, type ShizukuStatus } from '../lib/native';
  import { ui } from '../lib/ui.svelte';
  import Page from './Page.svelte';

  let shizuku = $state<ShizukuStatus | null>(null);
  let apps = $state<CatalogApp[]>([]);
  let checking = $state(false);
  /** The app being installed (one at a time). */
  let installing = $state<string | null>(null);

  async function loadShizuku() {
    try {
      shizuku = await native.shizukuStatus();
    } catch (e) {
      ui.toast(errorText(e), 'error');
    }
  }

  async function loadApps(checkLatest: boolean) {
    if (checkLatest) checking = true;
    try {
      apps = await native.catalog(checkLatest);
    } catch (e) {
      ui.toast(errorText(e), 'error');
    } finally {
      checking = false;
    }
  }

  onMount(() => {
    void loadShizuku();
    void loadApps(true);
    // Shizuku stops and starts outside pinohub (reboots, its own app): read it again now and then.
    const timer = setInterval(() => {
      if (document.visibilityState === 'visible') void loadShizuku();
    }, 3000);
    const onVisible = () => {
      if (document.visibilityState === 'visible') {
        void loadShizuku();
        void loadApps(false);
      }
    };
    document.addEventListener('visibilitychange', onVisible);
    return () => {
      clearInterval(timer);
      document.removeEventListener('visibilitychange', onVisible);
    };
  });

  async function requestShizuku() {
    try {
      shizuku = await native.shizukuRequest();
    } catch (e) {
      ui.toast(errorText(e), 'error');
    }
  }

  async function openShizuku() {
    try {
      await native.runAction('shizuku_open');
    } catch (e) {
      ui.toast(errorText(e), 'error');
    }
  }

  async function install(app: CatalogApp) {
    if (app.id === 'pinohub') {
      const ok = await ui.confirm({
        title: 'pinohub を更新しますか？',
        body: 'アプリが一度閉じます。',
        okLabel: '更新する',
      });
      if (!ok) return;
    }
    installing = app.id;
    try {
      const r = await native.installApp(app.id);
      if (r.ok) ui.toast(`${app.name} v${r.version} をインストールしました`);
      else ui.toast(installErrorText(r.code, r.message), 'error');
    } catch (e) {
      ui.toast(errorText(e), 'error');
    } finally {
      installing = null;
      await loadApps(false).then(() => loadApps(true));
    }
  }

  async function openApp(app: CatalogApp) {
    try {
      if (!(await native.openCatalogApp(app.id))) ui.toast(`${app.name} を開けませんでした`, 'error');
    } catch (e) {
      ui.toast(errorText(e), 'error');
    }
  }

  const openUrl = (url: string) => openExternal(url);

  const ready = $derived(shizuku?.state === 'ready');
  const actionLabel = { install: 'インストール', update: '更新', none: '' } as const;

  const describe = (app: CatalogApp, action: string) =>
    [
      app.installed ? `v${app.installed}` : '未導入',
      app.latest && action !== 'none' ? `→ v${app.latest}` : '',
      app.latestError ? '最新バージョンを取得できません' : '',
    ]
      .filter(Boolean)
      .join('・');
</script>

<Page title="アプリ" header={false}>
  {#if !isAndroid}
    <p class="empty">アプリの管理は Android だけです。</p>
  {:else}
    <Section title="Shizuku">
      {#if shizuku}
        <StatusLine kind={ready ? 'ok' : 'warn'}>{shizukuLabel(shizuku)}</StatusLine>
        {#if shizuku.state === 'no_permission'}
          <div class="row"><Button variant="primary" onclick={requestShizuku}>許可を求める</Button></div>
        {:else if shizuku.state === 'not_running' || shizuku.state === 'denied'}
          <div class="row"><Button icon={ExternalLink} onclick={openShizuku}>Shizuku を開く</Button></div>
        {/if}
        {#if shizuku.state === 'not_installed' || shizuku.state === 'too_old'}
          {#each SHIZUKU_SOURCES as s (s.name)}
            <SettingRow name={s.name} description={s.note || undefined}>
              {#snippet control()}
                <Button icon={ExternalLink} onclick={() => openUrl(s.url)}>GitHub</Button>
              {/snippet}
            </SettingRow>
          {/each}
        {/if}
      {:else}
        <StatusLine busy>確認中</StatusLine>
      {/if}
    </Section>

    <Section title="3pino のアプリ">
      <div class="row">
        <span class="grow"></span>
        <Button icon={RefreshCw} disabled={checking || installing !== null} onclick={() => loadApps(true)}>
          {checking ? '確認中' : '確認'}
        </Button>
      </div>
      {#each apps as app (app.id)}
        {@const action = appAction(app)}
        <div class="setting-row">
          <span class="app-icon" aria-hidden="true">
            {#if app.icon}
              <img src={`data:image/png;base64,${app.icon}`} alt="" width="36" height="36" />
            {:else}
              <Package size={22} />
            {/if}
          </span>
          <div class="setting-row-info">
            <div class="setting-row-name">{app.name}</div>
            <div class="setting-row-description">{describe(app, action)}</div>
          </div>
          <div class="setting-row-control">
            {#if installing === app.id}
              <StatusLine busy>インストール中</StatusLine>
            {:else if action !== 'none'}
              <Button variant="primary" icon={Download} disabled={!ready || installing !== null} onclick={() => install(app)}>
                {actionLabel[action]}
              </Button>
            {:else if app.installed && app.id !== 'pinohub'}
              <Button icon={ExternalLink} onclick={() => openApp(app)}>開く</Button>
            {:else if !app.latest}
              <Button icon={ExternalLink} onclick={() => openUrl(app.releasesUrl)}>リリース</Button>
            {:else}
              <span class="pill pill-ok">最新</span>
            {/if}
          </div>
        </div>
      {/each}
    </Section>
  {/if}
</Page>

<style>
  .app-icon {
    flex: none;
    width: 36px;
    height: 36px;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    border-radius: 22%;
    overflow: hidden;
    color: var(--text-muted);
    background: var(--surface-2, var(--bg));
  }
  .app-icon img {
    width: 100%;
    height: 100%;
    display: block;
  }
</style>
