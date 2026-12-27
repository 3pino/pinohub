<!-- Choosing where a new sync folder is on the share. Pressing a folder selects it and 「>」 opens it; with nothing
     selected, a folder of the same name is made where one is. Sync folders are marked and not opened (they are not
     nested). -->
<script lang="ts">
  import { onMount } from 'svelte';
  import ChevronRight from '@lucide/svelte/icons/chevron-right';
  import File from '@lucide/svelte/icons/file';
  import Folder from '@lucide/svelte/icons/folder';
  import Button from '@3pino/ui-kit-web/Button.svelte';
  import IconButton from '@3pino/ui-kit-web/IconButton.svelte';
  import Loader from '@3pino/ui-kit-web/Loader.svelte';
  import Page from '@3pino/ui-kit-web/Page.svelte';
  import { formatSize } from '../../lib/clips';
  import { errorText } from '../../lib/errors';
  import { native } from '../../lib/native';
  import { baseName, dateTime, joinPath, parentPath, type ShareEntry } from '../../lib/sync';
  import { sync } from '../../lib/syncState.svelte';
  import { ui } from '../../lib/ui.svelte';

  const setup = sync.setup;
  /** The name a new folder gets where one is. */
  const name = baseName(setup.path);

  let at = $state(parentPath(setup.path));
  let entries = $state<ShareEntry[] | null>(null);
  let selected = $state<string | null>(null);
  let error = $state<string | null>(null);
  let asked = 0;

  const synced = $derived(new Set((sync.server?.folders ?? []).map((f) => f.path)));
  const crumbs = $derived(at ? at.split('/') : []);
  const chosen = $derived(selected ?? joinPath(at, name));

  async function open(path: string) {
    const mine = ++asked;
    at = path;
    selected = null;
    entries = null;
    error = null;
    try {
      const found = await native.syncShareEntries(path);
      if (mine === asked) entries = found;
    } catch (e) {
      if (mine === asked) error = errorText(e);
    }
  }

  function use() {
    // What was chosen for another folder's list does not go with this one
    if (setup.path !== chosen) setup.all = null;
    setup.path = chosen;
    setup.named = true;
    ui.closeSyncPage();
  }

  onMount(() => void open(at));
</script>

<Page title="共有" onback={() => ui.closeSyncPage()}>
  <nav class="crumbs" aria-label="場所">
    <button type="button" onclick={() => open('')}>public</button>
    {#each crumbs as crumb, i (i)}
      <ChevronRight size={14} class="between" aria-hidden="true" />
      <button type="button" onclick={() => open(crumbs.slice(0, i + 1).join('/'))}>{crumb}</button>
    {/each}
  </nav>

  {#if error}
    <p class="error-text selectable">{error}</p>
  {:else if !entries}
    <Loader center />
  {:else}
    <ul class="files">
      {#each entries as entry (entry.name)}
        {@const path = joinPath(at, entry.name)}
        <li class:selected={selected === path}>
          {#if entry.dir}
            <button
              type="button"
              class="file"
              aria-pressed={selected === path}
              onclick={() => (selected = selected === path ? null : path)}
            >
              <Folder size={18} />
              <span class="file-name">{entry.name}</span>
              {#if synced.has(path)}<span class="pill pill-muted">同期フォルダ</span>{/if}
              <span class="meta">{dateTime(entry.modifiedMs)}</span>
              <span class="size"></span>
            </button>
            {#if synced.has(path)}
              <span class="open"></span>
            {:else}
              <IconButton label="{entry.name} を開く" icon={ChevronRight} onclick={() => open(path)} />
            {/if}
          {:else}
            <div class="file muted">
              <File size={18} />
              <span class="file-name">{entry.name}</span>
              <span class="meta">{dateTime(entry.modifiedMs)}</span>
              <span class="size">{formatSize(entry.size)}</span>
            </div>
            <span class="open"></span>
          {/if}
        </li>
      {/each}
    </ul>
  {/if}
</Page>

<div class="footer">
  <div>
    <span class="chosen selectable">public/{chosen}</span>
    <Button variant="primary" disabled={!entries} onclick={use}>選択</Button>
  </div>
</div>

<style>
  .crumbs {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--space-2);
    margin-bottom: var(--space-5);
    font-size: var(--fs-base);
  }
  .crumbs button {
    padding: var(--space-2) var(--space-3);
    border: none;
    border-radius: var(--radius-sm);
    background: none;
    color: var(--text-muted);
  }
  .crumbs button:last-of-type {
    color: var(--text);
    font-weight: var(--fw-semibold);
  }
  .crumbs :global(.between) {
    color: var(--text-muted);
  }
  .files {
    margin: 0;
    padding: 0;
    list-style: none;
  }
  li {
    display: flex;
    align-items: center;
    gap: var(--space-2);
    border-radius: var(--radius-sm);
  }
  li.selected {
    background: var(--accent-soft);
  }
  .file {
    flex: 1;
    min-width: 0;
    display: flex;
    align-items: center;
    gap: var(--space-4);
    min-height: 40px;
    padding: var(--space-2) var(--space-4);
    border: none;
    background: none;
    color: var(--text);
    font-size: var(--fs-base);
    text-align: left;
  }
  .file.muted {
    color: var(--text-muted);
  }
  .file-name {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .meta,
  .size {
    flex: none;
    color: var(--text-muted);
    font-size: var(--fs-sm);
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }
  .meta {
    width: 9em;
  }
  .size {
    width: 6em;
    text-align: right;
  }
  .open {
    flex: none;
    width: 32px;
  }
  @media (max-width: 640px) {
    .meta,
    .size {
      display: none;
    }
  }
  .footer {
    flex: none;
    padding: var(--space-5) var(--space-7);
    border-top: 1px solid var(--border);
  }
  .footer > div {
    display: flex;
    align-items: center;
    gap: var(--space-4);
    max-width: 688px;
    margin: 0 auto;
  }
  .chosen {
    flex: 1;
    min-width: 0;
    color: var(--text-muted);
    font-size: var(--fs-sm);
    overflow-wrap: anywhere;
  }
</style>
