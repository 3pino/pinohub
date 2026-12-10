<script lang="ts">
  import { onMount } from 'svelte';
  import Download from '@lucide/svelte/icons/download';
  import ExternalLink from '@lucide/svelte/icons/external-link';
  import RefreshCw from '@lucide/svelte/icons/refresh-cw';
  import Button from '@3pino/ui-kit-web/Button.svelte';
  import Section from '@3pino/ui-kit-web/Section.svelte';
  import SettingRow from '@3pino/ui-kit-web/SettingRow.svelte';
  import StatusLine from '@3pino/ui-kit-web/StatusLine.svelte';
  import {
    appAction,
    installErrorText,
    isPrerelease,
    keepLatest,
    SHIZUKU_SOURCES,
    SHIZUKU_TEXT,
    WORKS_LOGOS,
  } from '../lib/apps';
  import Toggle from '@3pino/ui-kit-web/Toggle.svelte';
  import AppIcon from './AppIcon.svelte';
  import OpenAppButton from './OpenAppButton.svelte';
  import { errorText } from '../lib/errors';
  import { openExternal } from '../lib/open';
  import { hub } from '../lib/hub.svelte';
  import { isAndroid, native, type CatalogApp, type CompanionApp, type ShizukuStatus } from '../lib/native';
  import { ui } from '../lib/ui.svelte';
  import Page from './Page.svelte';

  let shizuku = $state<ShizukuStatus | null>(null);
  let apps = $state<CatalogApp[]>([]);
  /** Pre-releases count as the latest too. */
  let beta = $state(false);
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
      const r = await native.catalog(checkLatest);
      beta = r.beta;
      apps = checkLatest ? r.apps : keepLatest(r.apps, apps);
    } catch (e) {
      ui.toast(errorText(e), 'error');
    } finally {
      checking = false;
    }
  }

  onMount(() => {
    void loadShizuku();
    void loadApps(true);
    void hub.refresh();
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

  async function setBeta(on: boolean) {
    try {
      await native.setBeta(on);
      await loadApps(true);
    } catch (e) {
      ui.toast(errorText(e), 'error');
    }
  }

  // AdGuard and AdGuard VPN need setting up after the install: the setup's step does both.
  const setUpCompanion = (app: CompanionApp) => ui.openOnboarding(app.id);

  async function openCompanion(app: CompanionApp) {
    try {
      await native.runAction(app.id === 'adguard' ? 'adguard_open' : 'adguard_vpn_open');
    } catch (e) {
      ui.toast(errorText(e), 'error');
    }
  }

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
    <Section title="依存関係">
      {#if shizuku}
        <div class="setting-row">
          <AppIcon icon={shizuku.icon} />
          <div class="setting-row-info">
            <div class="setting-row-name">Shizuku <span class="pill pill-accent">必須</span></div>
            <div class="setting-row-description" class:warn-text={!ready}>{SHIZUKU_TEXT[shizuku.state]}</div>
          </div>
          <div class="setting-row-control row">
            {#if shizuku.state === 'no_permission'}
              <Button variant="primary" onclick={requestShizuku}>許可を求める</Button>
            {/if}
            {#if shizuku.manager}
              <OpenAppButton icon={shizuku.icon} name="Shizuku" onclick={openShizuku} />
            {/if}
          </div>
        </div>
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
      {#each hub.apps as app (app.id)}
        <div class="setting-row">
          <AppIcon icon={app.icon} />
          <div class="setting-row-info">
            <div class="setting-row-name">{app.name} <span class="pill pill-muted">任意</span></div>
            <div class="setting-row-description">{app.installed ? `v${app.version}` : '未導入'}</div>
          </div>
          <div class="setting-row-control">
            {#if app.installed}
              <OpenAppButton icon={app.icon} name={app.name} onclick={() => openCompanion(app)} />
            {:else}
              <Button variant="primary" icon={Download} disabled={installing !== null} onclick={() => setUpCompanion(app)}>
                インストール
              </Button>
            {/if}
          </div>
        </div>
      {/each}
    </Section>

    <Section title="3pino Works">
      <SettingRow name="ベータ版">
        {#snippet control()}
          <Toggle label="ベータ版" checked={beta} disabled={checking || installing !== null} onchange={setBeta} />
        {/snippet}
      </SettingRow>
      <div class="row">
        <span class="grow"></span>
        <Button icon={RefreshCw} disabled={checking || installing !== null} onclick={() => loadApps(true)}>
          {checking ? '確認中' : '確認'}
        </Button>
      </div>
      {#each apps as app (app.id)}
        {@const action = appAction(app)}
        <div class="setting-row">
          <AppIcon icon={app.icon} logo={WORKS_LOGOS[app.id]} />
          <div class="setting-row-info">
            <div class="setting-row-name">
              {app.name}
              {#if isPrerelease(app.installed)}<span class="pill pill-accent">ベータ版</span>{/if}
            </div>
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
              <OpenAppButton icon={app.icon} name={app.name} onclick={() => openApp(app)} />
            {:else if app.installed && app.latest}
              <span class="pill pill-ok">最新</span>
            {/if}
          </div>
        </div>
      {/each}
    </Section>
  {/if}
</Page>

<style>
  .warn-text {
    color: var(--warning);
  }
  .setting-row-name .pill {
    margin-left: var(--space-2);
    vertical-align: middle;
  }
</style>
