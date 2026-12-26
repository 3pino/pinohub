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
    PHASE_TEXT,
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
  const selfUpdating = $derived(catalog.selfUpdating);
  const jobs = $derived(catalog.jobs);
  const results = $derived(catalog.results);
  const updatable = $derived(apps.filter((a) => appAction(a) === 'update' && !(a.id in jobs)));
  // Pinohub's update goes on: from here (selfUpdating), or on a PC from the settings screen, whose dpkg would lock out
  // another one and whose installer ends Pinohub. Once the new version is in and only its restart waits (`pending`),
  // installs go on as usual
  const blocked = $derived(
    selfUpdating || (!isAndroid && updater.state.kind === 'installing' && !apps.some((a) => a.id === 'pinohub' && a.pending)),
  );

  onMount(() => {
    void catalog.loadShizuku();
    void catalog.loadApps(true);
    void hub.refresh();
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

  // Android ends Pinohub for its update. A PC asks only about work in progress (lib/catalog), and Pinohub comes back
  async function install(app: CatalogApp) {
    if (isAndroid && app.id === 'pinohub') {
      const ok = await ui.confirm({
        title: 'Pinohub を更新しますか？',
        body: installing ? 'アプリが一度閉じます。他のアプリの更新も中断されます。' : 'アプリが一度閉じます。',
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

  async function updateAll() {
    const targets = updatable;
    if (targets.length === 0) return;
    if (isAndroid && targets.some((a) => a.id === 'pinohub')) {
      const ok = await ui.confirm({
        title: 'Pinohub を含めてすべて更新しますか？',
        body: installing
          ? '最後に Pinohub を更新して再起動します。実行中の他の更新も中断されます。'
          : 'すべての更新が終わると Pinohub が再起動します。',
        okLabel: 'すべて更新',
      });
      if (!ok) return;
    }
    await catalog.updateAll(targets);
  }

  /** The 確認 button: the catalog's latest versions. */
  function checkAll() {
    catalog.clearResults();
    void catalog.loadApps(true);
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
              <Button variant="primary" icon={Download} disabled={blocked} onclick={() => setUpCompanion(app)}>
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
          disabled={catalog.beta === null || installing}
          onchange={(on) => catalog.setBeta(on)}
        />
      {/snippet}
    </SettingRow>
    <div class="row">
      <span class="grow"></span>
      {#if updatable.length > 0}
        <Button variant="primary" icon={Download} disabled={!ready || blocked} onclick={updateAll}>
          すべて更新（{updatable.length}）
        </Button>
      {/if}
      <Button icon={RefreshCw} disabled={checking || installing} onclick={checkAll}>
        {checking ? '確認中' : '確認'}
      </Button>
    </div>
    {#each apps as app (app.id)}
      {@const action = appAction(app)}
      {@const phase = jobs[app.id]}
      {@const result = results[app.id]}
      <div class="setting-row">
        <AppIcon icon={app.icon} logo={WORKS_LOGOS[app.id]} />
        <div class="setting-row-info">
          <div class="setting-row-name">
            {app.name}
            {#if isPrerelease(app.installed)}<span class="pill pill-accent">ベータ版</span>{/if}
          </div>
          <div class="setting-row-description">{describe(app, action)}</div>
          {#if result && !phase}
            <div class="setting-row-description" class:ok-text={result.ok && !result.warn} class:warn-text={!result.ok || result.warn}>{result.text}</div>
          {/if}
        </div>
        <div class="setting-row-control">
          {#if phase}
            <StatusLine busy>{PHASE_TEXT[phase]}</StatusLine>
          {:else if action !== 'none'}
            <Button variant="primary" icon={Download} disabled={!ready || blocked} onclick={() => install(app)}>
              {actionLabel[action]}
            </Button>
          {:else if app.pending}
            <StatusLine busy>{PHASE_TEXT.waiting}</StatusLine>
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
  .ok-text {
    color: var(--success);
  }
  .warn-text {
    color: var(--warning);
  }
  .setting-row-name .pill {
    margin-left: var(--space-2);
    vertical-align: middle;
  }
</style>
