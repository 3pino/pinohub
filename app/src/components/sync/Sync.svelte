<!-- Pinohub Sync (a PC, beta): the folders which are kept the same as folders of the share, and their sub-pages. -->
<script lang="ts">
  import { onMount, untrack } from 'svelte';
  import CircleAlert from '@lucide/svelte/icons/circle-alert';
  import CircleCheck from '@lucide/svelte/icons/circle-check';
  import Folder from '@lucide/svelte/icons/folder';
  import FolderSync from '@lucide/svelte/icons/folder-sync';
  import Plus from '@lucide/svelte/icons/plus';
  import Button from '@3pino/ui-kit-web/Button.svelte';
  import Loader from '@3pino/ui-kit-web/Loader.svelte';
  import Page from '@3pino/ui-kit-web/Page.svelte';
  import Section from '@3pino/ui-kit-web/Section.svelte';
  import SettingRow from '@3pino/ui-kit-web/SettingRow.svelte';
  import { watchSubSlide } from '@3pino/ui-kit-web/slide.svelte';
  import { errorText } from '../../lib/errors';
  import { hub } from '../../lib/hub.svelte';
  import { native } from '../../lib/native';
  import { rowIcon, rowStatus, type RowIcon, type ServerSyncState, type SyncFolder } from '../../lib/sync';
  import { sync } from '../../lib/syncState.svelte';
  import { ui } from '../../lib/ui.svelte';
  import SyncAdd from './SyncAdd.svelte';
  import SyncConfirm from './SyncConfirm.svelte';
  import SyncConflict from './SyncConflict.svelte';
  import SyncConflicts from './SyncConflicts.svelte';
  import SyncFolderPage from './SyncFolderPage.svelte';
  import SyncHistory from './SyncHistory.svelte';
  import SyncProblems from './SyncProblems.svelte';
  import SyncVersions from './SyncVersions.svelte';

  const folders = $derived(sync.view?.folders ?? []);
  const waiting = $derived(folders.filter((f) => f.confirm));
  const page = $derived(ui.syncPages.at(-1) ?? null);
  const folder = $derived(page ? (folders.find((f) => f.id === page.id) ?? null) : null);

  // A folder which was removed: back to the list
  $effect(() => {
    if (page && sync.view && !folder) ui.syncPages = [];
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

  // Whether the server can synchronise: asked when the screen opens and when the connection changes
  let server = $state<ServerSyncState | null>(null);
  let asked = 0;
  async function askServer() {
    const mine = ++asked;
    try {
      const state = await native.syncServerState();
      if (mine === asked) server = state;
    } catch (e) {
      if (mine === asked) ui.toast(errorText(e), 'error');
    }
  }
  const connection = $derived(`${hub.server?.url ?? ''} ${hub.server?.state ?? ''}`);
  $effect(() => {
    void connection;
    untrack(() => void askServer());
  });
  onMount(() => void sync.refresh());

  const SERVER_TEXT: Record<Exclude<ServerSyncState, 'ok'>, string> = {
    unset: 'サーバー未設定',
    unsupported: 'サーバーが未対応です',
    update_required: '更新が必要です',
    offline: '接続できません',
  };

  const ICONS = { alert: CircleAlert, ok: CircleCheck, busy: FolderSync, folder: Folder };
  const ROW_CLASS: Record<RowIcon, string> = { alert: 'check-warn', ok: 'check-ok', busy: '', folder: '' };

  const description = (f: SyncFolder) =>
    f.watchFailed ? '変更の送信に最大 10 分' : f.problems > 0 ? `同期できないファイル ${f.problems} 件` : f.root;

  let adding = $state(false);
</script>

{#if page && folder}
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
    {:else}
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
              <Button onclick={askServer}>再確認</Button>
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
        {#each folders as f (f.id)}
          {@const status = rowStatus(f)}
          <SettingRow
            name={f.name}
            description={description(f)}
            icon={ICONS[rowIcon(f)]}
            class={ROW_CLASS[rowIcon(f)]}
            onclick={() => ui.openSyncPage({ name: 'folder', id: f.id })}
          >
            {#snippet control()}
              <span class="state {status.tone}">{status.text}</span>
            {/snippet}
          </SettingRow>
        {:else}
          {#if sync.view.unreadable}
            <p class="error-text">同期の設定を読み込めません</p>
          {:else}
            <p class="empty">同期フォルダはありません</p>
          {/if}
        {/each}
        <div>
          <Button
            variant="primary"
            icon={Plus}
            disabled={server !== 'ok' || sync.view.unreadable}
            onclick={() => (adding = true)}>追加</Button
          >
        </div>
      </Section>
    {/if}
  </Page>
{/if}

{#if adding}
  <SyncAdd onclose={() => (adding = false)} />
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
  .state {
    font-size: var(--fs-sm);
    font-weight: var(--fw-semibold);
    white-space: nowrap;
  }
  .state.ok {
    color: var(--success);
  }
  .state.warn {
    color: var(--warning);
  }
  .state.busy {
    color: var(--accent);
  }
  .state.muted {
    color: var(--text-muted);
  }
</style>
