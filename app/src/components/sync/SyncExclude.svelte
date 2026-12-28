<!-- What a sync folder does not synchronise: one list, whose lines may have a condition on the device; the lines
     under `this:` are this device's own. Chosen from its files or written as patterns. Leaving out deletes nothing.
     `adding`: of a folder being added, kept with it until it starts. -->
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
  import Select from '@3pino/ui-kit-web/Select.svelte';
  import { formatSize } from '../../lib/clips';
  import { errorText } from '../../lib/errors';
  import { hub } from '../../lib/hub.svelte';
  import { native } from '../../lib/native';
  import {
    conditionLabel,
    CONDITIONS,
    listLines,
    missingNames,
    treeRows,
    type ExcludeLists,
    type ExcludeRow,
    type ExcludeTree,
  } from '../../lib/sync';
  import { sync } from '../../lib/syncState.svelte';
  import { ui } from '../../lib/ui.svelte';

  let { id, adding }: { id: string | null; adding: boolean } = $props();

  const setup = sync.setup;
  let view = $state<'files' | 'lines'>('files');
  /** Under which condition files are chosen. */
  let selection = $state('');
  let lists = $state<ExcludeLists | null>(null);
  let tree = $state<ExcludeTree | null>(null);
  let open = $state<string[]>([]);
  /** The text of the list, kept while the files are shown. */
  let draft = $state('');
  let mistakes = $state<string[]>([]);
  let saving = $state(false);
  let error = $state<string | null>(null);
  let asked = 0;

  const rows = $derived(tree ? treeRows(tree.levels, open) : []);
  const missing = $derived(tree ? missingNames(tree.names, hub.tailnetNames) : []);
  const options = $derived.by(() => {
    const others = tree?.conditions ?? [];
    // one whose lines were all taken away stays while it is chosen
    const gone = [selection].filter((c) => !others.includes(c) && !CONDITIONS.some((o) => o.value === c));
    return [...CONDITIONS, ...[...others, ...gone].map((c) => ({ value: c, label: c }))];
  });

  const ask = (of: ExcludeLists, fresh = false) =>
    native.syncTree({
      id,
      root: adding ? (setup.place?.root ?? null) : null,
      list: [...of.list],
      selection,
      open: [...open],
      fresh,
    });

  async function show(fresh = false) {
    if (!lists) return;
    const mine = ++asked;
    try {
      const found = await ask(lists, fresh);
      if (mine !== asked) return;
      tree = found;
      error = null;
    } catch (e) {
      if (mine === asked) error = errorText(e);
    }
  }

  async function read() {
    const chosen = adding ? { all: setup.all && [...setup.all], here: [...setup.here] } : null;
    lists = await native.syncExcludes(id, chosen);
    draft = lists.list.join('\n');
  }

  async function load() {
    try {
      await read();
      await show(true);
    } catch (e) {
      error = errorText(e);
    }
  }

  /** Writes the list; false when it is not done. */
  async function save(list: string[]): Promise<boolean> {
    if (!lists || saving) return false;
    saving = true;
    try {
      if (!adding && id) {
        await native.syncSetExcludes(id, list, [...lists.list]);
      } else {
        // Refused here when a line is not a pattern
        const chosen = await native.syncParted(list, [...lists.list]);
        setup.all = chosen.all ?? setup.all;
        setup.here = chosen.here;
      }
      await read();
      await show();
      return true;
    } catch (e) {
      ui.toast(errorText(e), 'error');
      // another device may have changed the folder's: what is chosen next is chosen from that
      if (!adding) await read().then(() => show()).catch(() => {});
      return false;
    } finally {
      saving = false;
    }
  }

  async function turn(row: ExcludeRow, box: HTMLInputElement) {
    if (!lists) return;
    try {
      const next = await native.syncTurn([...lists.list], selection, row.path, row.dir, row.excluded);
      if (await save(next)) return;
    } catch (e) {
      ui.toast(errorText(e), 'error');
    }
    box.checked = row.excluded;
  }

  async function write() {
    if (!lists) return;
    const list = listLines(draft);
    try {
      mistakes = await native.syncCheckList(list);
    } catch (e) {
      ui.toast(errorText(e), 'error');
      return;
    }
    if (mistakes.length > 0) return;
    if (await save(list)) ui.toast('保存しました');
  }

  function expand(path: string) {
    open = open.includes(path) ? open.filter((p) => p !== path && !p.startsWith(`${path}/`)) : [...open, path];
    void show();
  }

  function choose(condition: string) {
    selection = condition;
    void show();
  }

  onMount(() => void load());
</script>

<Page title="対象外" onback={() => ui.closeSyncPage()}>
  <div class="tabs">
    <SegmentedButton
      label="表示"
      options={[
        { value: 'files', label: 'ファイル' },
        { value: 'lines', label: '指定' },
      ]}
      bind:value={view}
    />
    {#if view === 'files'}
      <div class="condition">
        <span>条件</span>
        <Select label="条件" {options} value={selection} onchange={choose} />
      </div>
    {/if}
  </div>

  {#if missing.length > 0}
    <p class="warn-text selectable">tailnet に無いデバイス名: {missing.join(', ')}</p>
  {/if}
  {#if lists && lists.outdated.length > 0}
    <p class="warn-text selectable">更新前のデバイス: {lists.outdated.join(', ')}（条件の保存で同期停止）</p>
  {/if}
  {#if error}
    <p class="error-text selectable">{error}</p>
  {/if}
  {#if !lists || (view === 'files' && !tree)}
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
          {#if row.tags.length > 0}
            <span class="tag">{row.tags.map(conditionLabel).join(' / ')}</span>
          {/if}
          <span class="size">
            {#if row.dir}<span class="count">{row.files.toLocaleString()} 件　</span>{/if}{formatSize(row.size)}
          </span>
        </label>
      </div>
    {/each}
  {:else}
    <textarea class="textarea" aria-label="対象外の指定" spellcheck="false" bind:value={draft}></textarea>
    {#each mistakes as mistake (mistake)}
      <p class="error-text selectable">{mistake}</p>
    {/each}
    <div class="actions">
      <Button onclick={() => (draft = lists?.defaults.join('\n') ?? '')}>初期値に戻す</Button>
      <span class="grow"></span>
      <Button variant="primary" busy={saving} onclick={write}>保存</Button>
    </div>
  {/if}
</Page>

<style>
  .tabs {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-4);
    margin-bottom: var(--space-6);
  }
  .tabs :global(.segmented) {
    flex: 0 1 240px;
  }
  .condition {
    display: flex;
    align-items: center;
    gap: var(--space-4);
    min-width: 0;
    font-size: var(--fs-sm);
    white-space: nowrap;
  }
  .condition :global(.select) {
    width: auto;
    min-width: 11em;
  }
  .warn-text {
    margin: 0 0 var(--space-4);
    color: var(--warning);
    font-size: var(--fs-sm);
    overflow-wrap: anywhere;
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
    /* on a phone the tag gives way before the name does */
    min-width: 7em;
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
  }
  .tag {
    flex: 0 1 auto;
    min-width: 0;
    max-width: 40%;
    overflow: hidden;
    padding: 0 var(--space-3);
    border: 1px solid var(--border);
    border-radius: var(--radius-sm);
    color: var(--text-muted);
    font-size: var(--fs-sm);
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
    .tabs :global(.segmented) {
      flex: 1 1 100%;
    }
    .condition {
      flex: 1 1 100%;
    }
    .condition :global(.select) {
      flex: 1;
    }
    .count {
      display: none;
    }
  }
</style>
