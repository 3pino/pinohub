<!-- Pinohub Sync (beta): the sync folders, which devices have each and how they stand, and their sub-pages. -->
<script lang="ts">
  import { onDestroy, onMount, untrack } from 'svelte';
  import Plus from '@lucide/svelte/icons/plus';
  import Button from '@3pino/ui-kit-web/Button.svelte';
  import Loader from '@3pino/ui-kit-web/Loader.svelte';
  import Page from '@3pino/ui-kit-web/Page.svelte';
  import Section from '@3pino/ui-kit-web/Section.svelte';
  import { watchSubSlide } from '@3pino/ui-kit-web/slide.svelte';
  import { errorText } from '../../lib/errors';
  import { hub } from '../../lib/hub.svelte';
  import { isAndroid, native } from '../../lib/native';
  import type { ServerSyncState } from '../../lib/sync';
  import { sync } from '../../lib/syncState.svelte';
  import { ui } from '../../lib/ui.svelte';
  import SyncAppSettings from './SyncAppSettings.svelte';
  import SyncAppSettingsStart from './SyncAppSettingsStart.svelte';
  import SyncCard from './SyncCard.svelte';
  import SyncConfirm from './SyncConfirm.svelte';
  import SyncConflict from './SyncConflict.svelte';
  import SyncConflicts from './SyncConflicts.svelte';
  import SyncDiff from './SyncDiff.svelte';
  import SyncEntry from './SyncEntry.svelte';
  import SyncFileList from './SyncFileList.svelte';
  import SyncExclude from './SyncExclude.svelte';
  import SyncFolderPage from './SyncFolderPage.svelte';
  import SyncHistory from './SyncHistory.svelte';
  import SyncProblems from './SyncProblems.svelte';
  import SyncShare from './SyncShare.svelte';
  import SyncStart from './SyncStart.svelte';
  import SyncVersions from './SyncVersions.svelte';

  /** How often the devices are asked about while the screen is open. */
  const ASK_EVERY = 30_000;

  const folders = $derived(sync.view?.folders ?? []);
  /** 「アプリの設定」 of this device, first in the list; the others are folders of the share. */
  const appSettings = $derived(folders.find((f) => f.appSettings) ?? null);
  const shared = $derived(folders.filter((f) => !f.appSettings));
  const waiting = $derived(folders.filter((f) => f.confirm));
  const server = $derived(sync.server?.state ?? null);
  /** The folders of other devices which this one does not have. */
  const others = $derived(
    // 「アプリの設定」 is in no folder of the share, so it hides none of the same path
    (sync.server?.folders ?? []).filter((s) => !shared.some((f) => f.id === s.id || f.path === s.path)),
  );
  const page = $derived(ui.syncPages.at(-1) ?? null);
  const folder = $derived(
    page && 'id' in page && page.name !== 'download' ? (folders.find((f) => f.id === page.id) ?? null) : null,
  );
  const target = $derived(
    page?.name === 'download' ? (sync.server?.folders.find((f) => f.id === page.id) ?? null) : null,
  );

  // A folder which was removed: back to the list
  $effect(() => {
    const gone =
      page?.name === 'download'
        ? sync.server?.state === 'ok' && !target
        : // the list of a folder being added is not one of this device's
          page && 'id' in page && !(page.name === 'exclude' && page.adding) && sync.view && !folder;
    if (gone) ui.syncPages = [];
  });
  // Each sub-page closes with the back action, the newest first
  $effect(() => {
    const removers = Array.from({ length: ui.syncPages.length }, () => ui.pushLayer(() => ui.closeSyncPage()));
    return () => removers.forEach((remove) => remove());
  });
  watchSubSlide(
    () => ui.syncPages.length,
    (depth) => depth,
  );

  // What was registered on the server for a new folder and not added is unregistered when its screen is left. A
  // download tells so too: on Android, the sync's process is let go then.
  const adding = $derived(ui.syncPages.some((p) => p.name === 'add' || p.name === 'download'));
  $effect(() => {
    if (!adding) return;
    return () => void native.syncCancelAdd().catch(() => {});
  });

  async function ask() {
    try {
      await sync.askServer();
    } catch (e) {
      ui.toast(errorText(e), 'error');
    }
  }
  // Asked when the screen opens, when the connection changes, after the folders changed and now and then
  const connection = $derived(`${hub.server?.url ?? ''} ${hub.server?.state ?? ''}`);
  $effect(() => {
    void connection;
    untrack(() => void ask());
  });
  let soon: ReturnType<typeof setTimeout> | undefined;
  const seen = sync.revision;
  $effect(() => {
    // not for every file of a running cycle
    if (sync.revision !== seen) {
      soon ??= setTimeout(() => {
        soon = undefined;
        void ask();
      }, 3000);
    }
  });
  const often = setInterval(() => {
    if (document.visibilityState === 'visible') void ask();
  }, ASK_EVERY);
  onDestroy(() => {
    clearTimeout(soon);
    clearInterval(often);
  });
  onMount(() => void sync.refresh());

  const SERVER_TEXT: Record<Exclude<ServerSyncState, 'ok'>, string> = {
    unset: 'サーバー未設定',
    unsupported: 'サーバーが未対応です',
    update_required: '更新が必要です',
    offline: '接続できません',
  };

  function add() {
    sync.begin();
    ui.openSyncPage({ name: 'add' });
  }
</script>

{#if page?.name === 'add' || (page?.name === 'download' && target)}
  {#key ui.syncPages.length}
    <SyncStart {target} />
  {/key}
{:else if page?.name === 'share'}
  <SyncShare />
{:else if page?.name === 'appSettings'}
  <SyncAppSettingsStart />
{:else if page?.name === 'exclude' && (page.adding || folder)}
  <SyncExclude id={page.id} adding={page.adding} />
{:else if page && folder}
  {#key `${ui.syncPages.length} ${page.name}`}
    {#if page.name === 'folder'}
      <SyncFolderPage {folder} />
    {:else if page.name === 'conflicts'}
      <SyncConflicts {folder} />
    {:else if page.name === 'conflict'}
      <SyncConflict {folder} conflict={page.conflict} />
    {:else if page.name === 'problems'}
      <SyncProblems {folder} />
    {:else if page.name === 'history'}
      <SyncHistory {folder} />
    {:else if page.name === 'files'}
      <SyncFileList {folder} />
    {:else if page.name === 'change'}
      <SyncEntry {folder} change={page.change} />
    {:else if page.name === 'diff'}
      <SyncDiff {folder} entry={page.entry} file={page.file} />
    {:else if page.name === 'versions'}
      <SyncVersions {folder} path={page.path} />
    {/if}
  {/key}
{:else}
  <Page title="Pinohub Sync">
    {#snippet heading()}
      <h1 class="page-title">Sync <span class="pill pill-muted beta">ベータ</span></h1>
    {/snippet}

    {#if !sync.view}
      {#if sync.error}
        <p class="error-text selectable">{sync.error}</p>
      {:else}
        <Loader center />
      {/if}
    {:else}
      {#if server && server !== 'ok'}
        <Section title="サーバー">
          <div class="row">
            <span class="grow note">{SERVER_TEXT[server]}</span>
            {#if server === 'unset'}
              <Button variant="primary" onclick={() => ui.openSettings('server')}>サーバーの設定</Button>
            {:else}
              <Button onclick={ask}>再確認</Button>
            {/if}
          </div>
        </Section>
      {/if}

      {#if waiting.length > 0}
        <Section title="確認が必要">
          {#each waiting as f (f.id)}
            <SyncConfirm folder={f} />
          {/each}
        </Section>
      {/if}

      <Section title="フォルダ">
        <div class="cards">
          <!-- A PC only: Android has no common folder of the apps to synchronise yet -->
          {#if appSettings}
            <SyncCard folder={appSettings} remote={sync.server?.appSettings?.folder ?? null} />
          {:else if !isAndroid}
            <SyncAppSettings />
          {/if}
          {#each shared as f (f.id)}
            <SyncCard folder={f} remote={sync.server?.folders.find((s) => s.id === f.id) ?? null} />
          {/each}
          {#each others as remote (remote.id)}
            <SyncCard {remote} />
          {/each}
        </div>
        {#if sync.view.unreadable}
          <p class="error-text">同期の設定を読み込めません</p>
        {:else if shared.length === 0 && others.length === 0 && server !== null}
          <p class="empty">同期フォルダはありません</p>
        {/if}
        <div>
          <Button variant="primary" icon={Plus} disabled={server !== 'ok' || sync.view.unreadable} onclick={add}>追加</Button>
        </div>
      </Section>
    {/if}
  </Page>
{/if}

<style>
  .beta {
    margin-left: var(--space-4);
    vertical-align: middle;
    font-weight: var(--fw-semibold);
  }
  .note {
    color: var(--text-muted);
    font-size: var(--fs-base);
  }
  .cards {
    display: flex;
    flex-direction: column;
    gap: var(--space-5);
  }
</style>
