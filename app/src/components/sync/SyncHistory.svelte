<!-- The history of a folder, by day: one entry for each time something changed; each leads to its files. -->
<script lang="ts">
  import ChevronRight from '@lucide/svelte/icons/chevron-right';
  import FileText from '@lucide/svelte/icons/file-text';
  import { onMount } from 'svelte';
  import Button from '@3pino/ui-kit-web/Button.svelte';
  import Loader from '@3pino/ui-kit-web/Loader.svelte';
  import Page from '@3pino/ui-kit-web/Page.svelte';
  import SettingRow from '@3pino/ui-kit-web/SettingRow.svelte';
  import { errorText } from '../../lib/errors';
  import { native } from '../../lib/native';
  import { clockTime, dayText, entryTitle, entryWho, type HistoryEntry, type SyncFolder } from '../../lib/sync';
  import { ui } from '../../lib/ui.svelte';
  import SyncCounts from './SyncCounts.svelte';

  let { folder }: { folder: SyncFolder } = $props();

  let entries = $state<HistoryEntry[] | null>(null);
  let next = $state<string | null>(null);
  let error = $state<string | null>(null);
  let loading = $state(false);

  const days = $derived.by(() => {
    const listed: { day: string; entries: HistoryEntry[] }[] = [];
    for (const entry of entries ?? []) {
      const day = dayText(entry.atMs);
      if (listed.at(-1)?.day !== day) listed.push({ day, entries: [] });
      listed.at(-1)!.entries.push(entry);
    }
    return listed;
  });

  async function load(before: string | null) {
    loading = true;
    try {
      const page = await native.syncChanges(folder.id, before);
      entries = [...(before ? (entries ?? []) : []), ...page.changes];
      next = page.next;
    } catch (e) {
      if (entries) ui.toast(errorText(e), 'error');
      else error = errorText(e);
    } finally {
      loading = false;
    }
  }

  onMount(() => void load(null));
</script>

<Page title="履歴" onback={() => ui.closeSyncPage()}>
  <!-- also what no entry has: changes of before the history, and what is in the versions only -->
  <SettingRow name="ファイルの版" icon={FileText} onclick={() => ui.openSyncPage({ name: 'files', id: folder.id })} />

  {#if error}
    <p class="error-text selectable">{error}</p>
  {:else if !entries}
    <Loader center />
  {:else}
    {#each days as { day, entries: listed } (day)}
      <h2 class="day">{day}</h2>
      <div class="timeline">
        {#each listed as entry (entry.id)}
          <button type="button" class="entry" onclick={() => ui.openSyncPage({ name: 'change', id: folder.id, change: entry.id })}>
            <span class="rail"></span>
            <span class="body">
              <span class="text">
                <span class="title">{entryTitle(entry)}</span>
                <span class="sub">
                  <span>{clockTime(entry.atMs)}　{entryWho(entry)}</span>
                  <SyncCounts counts={entry.counts} />
                </span>
              </span>
              <ChevronRight size={18} aria-hidden="true" />
            </span>
          </button>
        {/each}
      </div>
    {:else}
      <p class="empty">変更はありません</p>
    {/each}
    {#if next}
      <div><Button busy={loading} onclick={() => load(next)}>続きを表示</Button></div>
    {/if}
  {/if}
</Page>

<style>
  .day {
    margin: var(--space-6) 0 var(--space-3);
    color: var(--text-muted);
    font-size: var(--fs-sm);
    font-weight: var(--fw-bold);
  }
  .timeline {
    display: flex;
    flex-direction: column;
    margin-bottom: var(--space-5);
  }
  .entry {
    display: flex;
    gap: var(--space-5);
    width: 100%;
    padding: 0;
    border: none;
    background: none;
    color: var(--text);
    text-align: left;
  }
  .rail {
    position: relative;
    flex: none;
    width: 12px;
  }
  .rail::before {
    content: '';
    position: absolute;
    left: 5px;
    top: 0;
    bottom: 0;
    width: 2px;
    background: var(--border);
  }
  .rail::after {
    content: '';
    position: absolute;
    left: 1px;
    top: 17px;
    width: 10px;
    height: 10px;
    border: 2px solid var(--accent);
    border-radius: 50%;
    background: var(--bg);
  }
  .entry:first-child .rail::before {
    top: 22px;
  }
  .entry:last-child .rail::before {
    bottom: calc(100% - 22px);
  }
  .body {
    flex: 1;
    min-width: 0;
    display: flex;
    align-items: center;
    gap: var(--space-5);
    margin: var(--space-2) 0;
    padding: var(--space-4) var(--space-5);
    border-radius: var(--radius-sm);
  }
  .entry:hover .body {
    background: var(--surface-2);
  }
  .body :global(svg) {
    flex: none;
    color: var(--text-muted);
  }
  .text {
    flex: 1;
    min-width: 0;
    font-size: var(--fs-base);
  }
  .title {
    display: block;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .sub {
    display: flex;
    flex-wrap: wrap;
    gap: 0 var(--space-5);
    color: var(--text-muted);
    font-size: var(--fs-sm);
  }
</style>
