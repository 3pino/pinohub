<!-- One file of an entry of the history: what it was before and after, and putting it back to before (an added
  one: deleting it). -->
<script lang="ts">
  import History from '@lucide/svelte/icons/rotate-ccw-clock';
  import { onMount } from 'svelte';
  import Button from '@3pino/ui-kit-web/Button.svelte';
  import Loader from '@3pino/ui-kit-web/Loader.svelte';
  import Page from '@3pino/ui-kit-web/Page.svelte';
  import SettingRow from '@3pino/ui-kit-web/SettingRow.svelte';
  import { formatSize } from '../../lib/clips';
  import { errorText } from '../../lib/errors';
  import { native } from '../../lib/native';
  import {
    dateTime,
    diffRows,
    entryWho,
    fileName,
    type ChangedFile,
    type Compare,
    type HistoryEntry,
    type SyncFolder,
  } from '../../lib/sync';
  import { revertChange } from '../../lib/syncRevert';
  import { ui } from '../../lib/ui.svelte';
  import SyncTag from './SyncTag.svelte';

  let { folder, entry, file }: { folder: SyncFolder; entry: HistoryEntry; file: ChangedFile } = $props();

  let shown = $state<Compare | null>(null);
  let error = $state<string | null>(null);
  let busy = $state(false);

  // A move without a new content has nothing to compare
  const same = $derived(file.before !== undefined && file.before.hash === file.after?.hash);
  const rows = $derived(shown?.kind === 'text' ? diffRows(shown.before, shown.after) : []);
  const added = $derived(file.action === 'added');
  // one which came and went within the entry has nothing to go back to: it is in its versions
  const restorable = $derived(file.before !== undefined || file.after !== undefined);

  const sizes = $derived(
    [
      { name: '前', content: file.before },
      { name: '後', content: file.after },
    ].filter((side) => side.content !== undefined),
  );

  async function load() {
    if (same) return;
    try {
      shown = await native.syncCompare(folder.id, file.path, file.before ?? null, file.after ?? null);
    } catch (e) {
      error = errorText(e);
    }
  }

  async function restore() {
    busy = true;
    const name = fileName(file.path);
    await revertChange(folder.id, entry.id, 'file', file.path, () =>
      added
        ? {
            title: `${name} を削除しますか？`,
            okLabel: '削除',
            done: '削除しました',
            deletes: true,
            nothing: '削除するファイルがありません',
          }
        : { title: `${name} を復元しますか？`, okLabel: '復元', done: '復元しました' },
    );
    busy = false;
  }

  onMount(() => void load());
</script>

<Page title={fileName(file.path)} onback={() => ui.closeSyncPage()}>
  {#snippet actions()}
    {#if restorable}
      <Button {busy} onclick={restore}>{added ? '削除' : '復元'}</Button>
    {/if}
  {/snippet}

  <div class="about">
    <SyncTag action={file.action} />
    <div>
      <div>{dateTime(entry.atMs)}　{entryWho(entry)}</div>
      <div class="path selectable">{file.path}</div>
      {#if file.from}<div class="path selectable">{file.from}</div>{/if}
    </div>
  </div>

  {#if same}
    <!-- nothing but its place changed -->
  {:else if error}
    <p class="error-text selectable">{error}</p>
  {:else if !shown}
    <Loader center />
  {:else if shown.kind === 'text'}
    <div class="diff selectable">
      {#each rows as row, i (i)}
        {#if row.kind === 'gap'}
          <div class="gap">⋯</div>
        {:else}
          <div class={row.kind}>
            <i>{row.before ?? ''}</i><i>{row.after ?? ''}</i><b>{row.kind === 'add' ? '+' : row.kind === 'del' ? '−' : ''}</b><span
              >{row.text}</span
            >
          </div>
        {/if}
      {/each}
    </div>
  {:else if shown.kind === 'image'}
    <div class="images">
      {#each [{ name: '前', url: shown.before }, { name: '後', url: shown.after }] as side (side.name)}
        {#if side.url}
          <figure>
            <figcaption>{side.name}</figcaption>
            <img src={side.url} alt={side.name} />
          </figure>
        {/if}
      {/each}
    </div>
  {:else}
    <dl class="sizes">
      {#each sizes as side (side.name)}
        <dt>{side.name}</dt>
        <dd>{formatSize(side.content!.size)}</dd>
      {/each}
    </dl>
  {/if}

  <SettingRow name="すべての版" icon={History} onclick={() => ui.openSyncPage({ name: 'versions', id: folder.id, path: file.path })} />
</Page>

<style>
  .about {
    display: flex;
    align-items: flex-start;
    gap: var(--space-5);
    margin-bottom: var(--space-6);
    font-size: var(--fs-base);
  }
  .about > div {
    min-width: 0;
  }
  .path {
    color: var(--text-muted);
    font-size: var(--fs-sm);
    overflow-wrap: anywhere;
  }
  .diff {
    margin-bottom: var(--space-6);
    border: 1px solid var(--border);
    border-radius: var(--radius);
    overflow: hidden;
    font-family: var(--mono);
    font-size: var(--fs-sm);
    line-height: 1.8;
  }
  .diff > div {
    display: grid;
    grid-template-columns: 4ch 4ch 2ch minmax(0, 1fr);
  }
  .diff i {
    padding-right: var(--space-3);
    color: var(--text-muted);
    font-style: normal;
    text-align: right;
    user-select: none;
  }
  .diff b {
    font-weight: 400;
    text-align: center;
    user-select: none;
  }
  .diff span {
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }
  .diff > .add {
    background: color-mix(in oklch, var(--success) 16%, transparent);
  }
  .diff > .del {
    background: color-mix(in oklch, var(--danger) 16%, transparent);
  }
  .diff > .gap {
    display: block;
    text-align: center;
    color: var(--text-muted);
  }
  .images {
    display: flex;
    flex-wrap: wrap;
    gap: var(--space-6);
    margin-bottom: var(--space-6);
  }
  figure {
    flex: 1 1 240px;
    min-width: 0;
    margin: 0;
  }
  figcaption {
    margin-bottom: var(--space-3);
    color: var(--text-muted);
    font-size: var(--fs-sm);
  }
  img {
    max-width: 100%;
    max-height: 60vh;
    border: 1px solid var(--border);
    border-radius: var(--radius-sm);
  }
  .sizes {
    display: grid;
    grid-template-columns: 1fr auto;
    gap: var(--space-2) var(--space-6);
    margin: 0 0 var(--space-6);
    font-size: var(--fs-base);
  }
  .sizes dt {
    color: var(--text-muted);
  }
  .sizes dd {
    margin: 0;
    text-align: right;
    font-variant-numeric: tabular-nums;
  }
</style>
