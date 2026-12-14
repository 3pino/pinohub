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
    isPrerelease,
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
  import { catalog } from '../lib/catalog.svelte';
  import { isAndroid, native, type CatalogApp, type CompanionApp } from '../lib/native';
  import { ui } from '../lib/ui.svelte';
  import { updater } from '../lib/updater.svelte';
  import Page from '@3pino/ui-kit-web/Page.svelte';

  const shizuku = $derived(catalog.shizuku);
  const apps = $derived(catalog.apps);
  const checking = $derived(catalog.checking);
  const installing = $derived(catalog.installing);

  onMount(() => {
    void catalog.loadShizuku();
    void catalog.loadApps(true);
    void hub.refresh();
    if (!isAndroid) {
      void updater.loadVersion();
      void updater.check({ quiet: true });
    }
    // Shizuku stops and starts outside pinohub (reboots, its own app): read it again now and then.
    const timer = setInterval(() => {
      if (document.visibilityState === 'visible') void catalog.loadShizuku();
    }, 3000);
    const onVisible = () => {
      if (document.visibilityState === 'visible') {
        void catalog.loadShizuku();
        void catalog.loadApps(false);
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
      catalog.shizuku = await native.shizukuRequest();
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
        title: 'Pinohub を更新しますか？',
        body: 'アプリが一度閉じます。',
        okLabel: '更新する',
      });
      if (!ok) return;
    }
    await catalog.install(app);
  }

  async function openApp(app: CatalogApp) {
    try {
      if (!(await native.openCatalogApp(app.id))) ui.toast(`${app.name} を開けませんでした`, 'error');
    } catch (e) {
      ui.toast(errorText(e), 'error');
    }
  }

  const openUrl = (url: string) => openExternal(url);

  /** The 確認 button: the catalog's latest versions, and on a PC pinohub's own (its updater). */
  function checkAll() {
    void catalog.loadApps(true);
    if (!isAndroid) void updater.check({ quiet: true });
  }

  // A PC: pinohub itself is not in the catalog (it updates through its own updater, as in the settings),
  // but it is listed here too so that it can be updated with the others.
  const selfUpdate = $derived(updater.state);
  const selfBusy = $derived(selfUpdate.kind === 'downloading' || selfUpdate.kind === 'installing');

  async function updateSelf() {
    const ok = await ui.confirm({ title: 'Pinohub を更新しますか？', body: 'アプリが一度閉じます。', okLabel: '更新する' });
    if (ok) await updater.install();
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

  // A PC needs no Shizuku.
  const ready = $derived(!isAndroid || shizuku?.state === 'ready');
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
  {#if isAndroid}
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
  {/if}

  <Section title="3pino Works">
    <SettingRow name="ベータ版">
      {#snippet control()}
        <Toggle
          label="ベータ版"
          checked={catalog.beta ?? false}
          disabled={catalog.beta === null || checking || installing !== null}
          onchange={(on) => catalog.setBeta(on)}
        />
      {/snippet}
    </SettingRow>
    <div class="row">
      <span class="grow"></span>
      <Button icon={RefreshCw} disabled={checking || installing !== null} onclick={checkAll}>
        {checking ? '確認中' : '確認'}
      </Button>
    </div>
    {#if !isAndroid && updater.supported}
      <div class="setting-row">
        <AppIcon icon={null} logo={WORKS_LOGOS.pinohub} />
        <div class="setting-row-info">
          <div class="setting-row-name">pinohub</div>
          <div class="setting-row-description">
            {[updater.version ? `v${updater.version}` : '', selfUpdate.kind === 'available' ? `→ v${selfUpdate.version}` : '']
              .filter(Boolean)
              .join('・')}
          </div>
        </div>
        <div class="setting-row-control">
          {#if selfBusy}
            <StatusLine busy>インストール中</StatusLine>
          {:else if selfUpdate.kind === 'available'}
            <Button variant="primary" icon={Download} disabled={installing !== null} onclick={updateSelf}>更新</Button>
          {:else if selfUpdate.kind === 'latest'}
            <span class="pill pill-ok">最新</span>
          {/if}
        </div>
      </div>
    {/if}
    {#each apps.filter((a) => isAndroid || a.id !== 'pinohub') as app (app.id)}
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
