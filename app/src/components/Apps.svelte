<script lang="ts">
  import { onMount } from 'svelte';
  import Download from '@lucide/svelte/icons/download';
  import ExternalLink from '@lucide/svelte/icons/external-link';
  import RefreshCw from '@lucide/svelte/icons/refresh-cw';
  import Button from '@3pino/ui-kit-web/Button.svelte';
  import Section from '@3pino/ui-kit-web/Section.svelte';
  import SettingRow from '@3pino/ui-kit-web/SettingRow.svelte';
  import StatusLine from '@3pino/ui-kit-web/StatusLine.svelte';
  import { appAction, installErrorText, SHIZUKU_SOURCES, SHIZUKU_TEXT } from '../lib/apps';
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
    // Coming back from the Shizuku app (started it, allowed pinohub): read the state again.
    const onVisible = () => {
      if (document.visibilityState === 'visible') void loadShizuku();
    };
    document.addEventListener('visibilitychange', onVisible);
    return () => document.removeEventListener('visibilitychange', onVisible);
  });

  async function requestShizuku() {
    try {
      shizuku = await native.shizukuRequest();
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

  const openUrl = (url: string) => openExternal(url);

  const ready = $derived(shizuku?.state === 'ready');
  const actionLabel = { install: 'インストール', update: '更新', none: '' } as const;
</script>

<Page title="アプリ" header={false}>
  {#if !isAndroid}
    <p class="empty">アプリの管理は Android だけです。</p>
  {:else}
    <Section title="Shizuku">
      {#if shizuku}
        <StatusLine kind={ready ? 'ok' : 'warn'}>{SHIZUKU_TEXT[shizuku.state]}</StatusLine>
        {#if shizuku.state === 'no_permission'}
          <div class="row"><Button variant="primary" onclick={requestShizuku}>許可を求める</Button></div>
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
        <SettingRow
          name={app.name}
          description={[
            app.installed ? `v${app.installed}` : '未導入',
            app.latest && action !== 'none' ? `→ v${app.latest}` : '',
            app.latestError ? '最新バージョンを取得できません' : '',
          ]
            .filter(Boolean)
            .join('・')}
        >
          {#snippet control()}
            {#if installing === app.id}
              <StatusLine busy>インストール中</StatusLine>
            {:else if action !== 'none'}
              <Button variant="primary" icon={Download} disabled={!ready || installing !== null} onclick={() => install(app)}>
                {actionLabel[action]}
              </Button>
            {:else if !app.latest}
              <Button icon={ExternalLink} onclick={() => openUrl(app.releasesUrl)}>リリース</Button>
            {:else}
              <span class="pill pill-ok">最新</span>
            {/if}
          {/snippet}
        </SettingRow>
      {/each}
    </Section>
  {/if}
</Page>
