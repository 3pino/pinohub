<!-- One entry of the history: its files, taking it back, and putting the folder back to right after it. -->
<script lang="ts">
  import ChevronRight from '@lucide/svelte/icons/chevron-right';
  import { onMount } from 'svelte';
  import Button from '@3pino/ui-kit-web/Button.svelte';
  import Loader from '@3pino/ui-kit-web/Loader.svelte';
  import Page from '@3pino/ui-kit-web/Page.svelte';
  import { errorText } from '../../lib/errors';
  import { native } from '../../lib/native';
  import { dateTime, entryWho, type ChangedFile, type HistoryEntry, type SyncFolder } from '../../lib/sync';
  import { revertChange } from '../../lib/syncRevert';
  import { ui } from '../../lib/ui.svelte';
  import SyncCounts from './SyncCounts.svelte';
  import SyncTag from './SyncTag.svelte';

  let { folder, change }: { folder: SyncFolder; change: string } = $props();

  let entry = $state<HistoryEntry | null>(null);
  let files = $state<ChangedFile[]>([]);
  let next = $state<string | null>(null);
  let error = $state<string | null>(null);
  let loading = $state(false);
  let busy = $state<'undo' | 'point' | null>(null);

  async function load(after: string | null) {
    loading = true;
    try {
      const page = await native.syncChange(folder.id, change, after);
      entry = page.change;
      files = [...(after ? files : []), ...page.files];
      next = page.next;
    } catch (e) {
      if (entry) ui.toast(errorText(e), 'error');
      else error = errorText(e);
    } finally {
      loading = false;
    }
  }

  async function revert(mode: 'undo' | 'point') {
    const at = dateTime(entry!.atMs);
    busy = mode;
    const done = await revertChange(folder.id, change, mode, null, (counted) =>
      mode === 'undo'
        ? { title: `${at} の変更 ${counted.reverted} 件を取り消しますか？`, okLabel: '取り消し', done: '取り消しました' }
        : { title: `${at} の時点の ${counted.reverted} 件を復元しますか？`, okLabel: '復元', done: '復元しました' },
    );
    busy = null;
    // Back to the history, which has what was done
    const top = ui.syncPages.at(-1);
    if (done && top?.name === 'change' && top.change === change) ui.closeSyncPage();
  }

  onMount(() => void load(null));
</script>

<Page title={entry ? dateTime(entry.atMs) : '履歴'} onback={() => ui.closeSyncPage()}>
  {#if error}
    <p class="error-text selectable">{error}</p>
  {:else if !entry}
    <Loader center />
  {:else}
    <div class="head">
      <div>
        <div class="who">{entryWho(entry)}</div>
        <div class="counts"><SyncCounts counts={entry.counts} /></div>
      </div>
      <div class="actions">
        {#if !entry.gapAfter}
          <Button busy={busy === 'point'} disabled={busy !== null} onclick={() => revert('point')}>この時点を復元</Button>
        {/if}
        <Button busy={busy === 'undo'} disabled={busy !== null} onclick={() => revert('undo')}>取り消し</Button>
      </div>
    </div>
    <ul class="files">
      {#each files as file (file.path)}
        <li>
          <button
            type="button"
            disabled={file.dir}
            onclick={() => ui.openSyncPage({ name: 'diff', id: folder.id, entry: $state.snapshot(entry!), file: $state.snapshot(file) })}
          >
            <SyncTag action={file.action} />
            <span class="path">
              {file.path}{file.dir ? '/' : ''}
              {#if file.from}<span class="from">{file.from}</span>{/if}
            </span>
            {#if !file.dir}<ChevronRight size={18} aria-hidden="true" />{/if}
          </button>
        </li>
      {/each}
    </ul>
    {#if next}
      <div><Button busy={loading} onclick={() => load(next)}>続きを表示</Button></div>
    {/if}
  {/if}
</Page>

<style>
  .head {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-5);
    margin-bottom: var(--space-6);
  }
  .who {
    font-weight: var(--fw-semibold);
  }
  .counts {
    display: flex;
    flex-wrap: wrap;
    gap: 0 var(--space-5);
    color: var(--text-muted);
    font-size: var(--fs-sm);
  }
  .actions {
    display: flex;
    flex-wrap: wrap;
    gap: var(--space-4);
    margin-left: auto;
  }
  .files {
    margin: 0 0 var(--space-6);
    padding: 0;
    list-style: none;
  }
  .files button {
    display: flex;
    align-items: center;
    gap: var(--space-5);
    width: 100%;
    min-height: 40px;
    padding: var(--space-3) var(--space-4);
    border: none;
    border-radius: var(--radius-sm);
    background: none;
    color: var(--text);
    font-size: var(--fs-base);
    text-align: left;
  }
  .files button:not(:disabled):hover {
    background: var(--surface-2);
  }
  .path {
    flex: 1;
    min-width: 0;
    overflow-wrap: anywhere;
  }
  .from {
    display: block;
    color: var(--text-muted);
    font-size: var(--fs-sm);
  }
  .files button :global(svg) {
    flex: none;
    color: var(--text-muted);
  }
</style>
