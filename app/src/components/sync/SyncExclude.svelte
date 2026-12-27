<!-- What a sync folder does not synchronise, for all devices or for this one, chosen from its files or written as
     patterns. Leaving out deletes nothing. `adding`: of a folder being added, kept with it until it starts. -->
<script lang="ts">
  import { onMount } from 'svelte';
  import ChevronDown from '@lucide/svelte/icons/chevron-down';
  import ChevronRight from '@lucide/svelte/icons/chevron-right';
  import File from '@lucide/svelte/icons/file';
  import Folder from '@lucide/svelte/icons/folder';
  import Button from '@3pino/ui-kit-web/Button.svelte';
  import Loader from '@3pino/ui-kit-web/Loader.svelte';
  import Page from '@3pino/ui-kit-web/Page.svelte';
  import SegmentedButton from '@3pino/ui-kit-web/SegmentedButton.svelte';
  import { formatSize } from '../../lib/clips';
  import { errorText } from '../../lib/errors';
  import { native } from '../../lib/native';
  import {
    editedList,
    listLines,
    treeRows,
    type ExcludeLevel,
    type ExcludeLists,
    type ExcludeRow,
    type ExcludeScope,
  } from '../../lib/sync';
  import { sync } from '../../lib/syncState.svelte';
  import { ui } from '../../lib/ui.svelte';

  let { id, adding }: { id: string | null; adding: boolean } = $props();

  const setup = sync.setup;
  let scope = $state<ExcludeScope>('all');
  let view = $state<'files' | 'lines'>('files');
  let lists = $state<ExcludeLists | null>(null);
  let levels = $state<ExcludeLevel[] | null>(null);
  let open = $state<string[]>([]);
  /** The text of each list, kept while the other one or the files are shown. */
  let drafts = $state<Record<ExcludeScope, string>>({ all: '', here: '' });
  let saving = $state(false);
  let error = $state<string | null>(null);
  let asked = 0;

  const rows = $derived(levels ? treeRows(levels, open) : []);

  const ask = (of: ExcludeLists, fresh = false) =>
    native.syncTree({
      id,
      root: adding ? (setup.place?.root ?? null) : null,
      all: [...of.all],
      here: [...of.here],
      scope,
      open: [...open],
      fresh,
    });

  async function show(fresh = false) {
    if (!lists) return;
    const mine = ++asked;
    try {
      const found = await ask(lists, fresh);
      if (mine !== asked) return;
      levels = found;
      error = null;
    } catch (e) {
      if (mine === asked) error = errorText(e);
    }
  }

  async function load() {
    try {
      const found = await native.syncExcludes(id);
      if (adding) {
        if (setup.all) found.all = [...setup.all];
        found.here = [...setup.here];
      }
      lists = found;
      drafts = { all: found.all.join('\n'), here: found.here.join('\n') };
      await show(true);
    } catch (e) {
      error = errorText(e);
    }
  }

  /** Writes the list of the scope; false when it is not done. */
  async function save(list: string[]): Promise<boolean> {
    if (!lists || saving) return false;
    const which = scope;
    const next = { ...lists, [which]: list };
    saving = true;
    try {
      if (!adding && id) {
        await native.syncSetExcludes(id, which === 'all' ? list : null, which === 'here' ? list : null);
      } else {
        // Refused here when a line is not a pattern
        await ask(next);
        if (which === 'all') setup.all = list;
        else setup.here = list;
      }
      lists = next;
      drafts[which] = list.join('\n');
      await show();
      return true;
    } catch (e) {
      ui.toast(errorText(e), 'error');
      return false;
    } finally {
      saving = false;
    }
  }

  async function turn(row: ExcludeRow, box: HTMLInputElement) {
    if (!lists || !(await save(editedList([...lists[scope]], row.toggle)))) box.checked = row.excluded;
  }

  async function write() {
    if (await save(listLines(drafts[scope]))) ui.toast('保存しました');
  }

  function expand(path: string) {
    open = open.includes(path) ? open.filter((p) => p !== path && !p.startsWith(`${path}/`)) : [...open, path];
    void show();
  }

  onMount(() => void load());
</script>

<Page title="対象外" onback={() => ui.closeSyncPage()}>
  <div class="tabs">
    <SegmentedButton
      label="対象"
      options={[
        { value: 'all', label: '全デバイス' },
        { value: 'here', label: 'このデバイス' },
      ]}
      bind:value={scope}
      onchange={() => void show()}
    />
    <SegmentedButton
      label="表示"
      options={[
        { value: 'files', label: 'ファイル' },
        { value: 'lines', label: '指定' },
      ]}
      bind:value={view}
    />
  </div>

  {#if error}
    <p class="error-text selectable">{error}</p>
  {/if}
  {#if !lists || (view === 'files' && !levels)}
    {#if !error}
      <Loader center />
    {/if}
  {:else if view === 'files'}
    <!-- A checked one is not synchronised -->
    {#each rows as { row, depth } (row.path)}
      <div class="tree-row" class:off={row.excluded} style="--depth: {depth}">
        {#if row.dir}
          <button
            type="button"
            class="twist"
            aria-label="{row.name} を開く"
            aria-expanded={open.includes(row.path)}
            onclick={() => expand(row.path)}
          >
            {#if open.includes(row.path)}<ChevronDown size={14} />{:else}<ChevronRight size={14} />{/if}
          </button>
        {:else}
          <span class="twist"></span>
        {/if}
        <label>
          <input
            type="checkbox"
            class="checkbox"
            checked={row.excluded}
            disabled={row.locked || saving}
            onchange={(e) => turn(row, e.currentTarget)}
          />
          {#if row.dir}<Folder size={18} />{:else}<File size={18} />{/if}
          <span class="name">{row.name}</span>
          <span class="size">
            {#if row.dir}<span class="count">{row.files.toLocaleString()} 件　</span>{/if}{formatSize(row.size)}
          </span>
        </label>
      </div>
    {/each}
  {:else}
    <textarea
      class="textarea"
      aria-label={scope === 'all' ? '全デバイスの対象外' : 'このデバイスの対象外'}
      spellcheck="false"
      bind:value={drafts[scope]}></textarea>
    <div class="actions">
      {#if scope === 'all'}
        <Button onclick={() => (drafts.all = lists?.defaults.join('\n') ?? '')}>初期値に戻す</Button>
      {/if}
      <span class="grow"></span>
      <Button variant="primary" busy={saving} onclick={write}>保存</Button>
    </div>
  {/if}
</Page>

<style>
  .tabs {
    display: flex;
    flex-wrap: wrap;
    justify-content: space-between;
    gap: var(--space-4);
    margin-bottom: var(--space-6);
  }
  .tabs :global(.segmented) {
    flex: 1 1 200px;
    max-width: 320px;
  }
  .tabs :global(.segmented:last-child) {
    flex: 0 1 160px;
  }
  .tree-row {
    display: flex;
    align-items: center;
    gap: var(--space-4);
    min-height: 36px;
    padding: var(--space-2) var(--space-4);
    padding-left: calc(var(--space-4) + var(--depth) * 26px);
    border-radius: var(--radius-sm);
    font-size: var(--fs-base);
  }
  .tree-row:hover {
    background: var(--hover);
  }
  .twist {
    display: inline-grid;
    place-items: center;
    flex: none;
    width: 20px;
    height: 20px;
    padding: 0;
    border: 0;
    background: none;
    color: var(--text-muted);
  }
  button.twist {
    cursor: pointer;
  }
  label {
    display: flex;
    flex: 1;
    min-width: 0;
    align-items: center;
    gap: var(--space-4);
  }
  label > :global(svg) {
    flex: none;
    color: var(--text-muted);
  }
  .name {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
  }
  .size {
    flex: none;
    color: var(--text-muted);
    font-size: var(--fs-sm);
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }
  .off .name {
    color: var(--text-muted);
    text-decoration: line-through;
  }
  textarea.textarea {
    min-height: 300px;
    font-family: var(--mono);
    font-size: var(--fs-sm);
    line-height: 1.8;
  }
  .actions {
    display: flex;
    gap: var(--space-4);
    margin-top: var(--space-5);
  }
  .grow {
    flex: 1;
  }
  @media (max-width: 640px) {
    .tabs :global(.segmented),
    .tabs :global(.segmented:last-child) {
      flex: 1 1 100%;
      max-width: none;
    }
    .count {
      display: none;
    }
  }
</style>
