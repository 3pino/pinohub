<!-- What a sync folder does not synchronise: one list for all devices, whose lines may have a condition on the
     device. Chosen from its files or written as patterns. Leaving out deletes nothing. `adding`: of a folder being
     added, kept with it until it starts. -->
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
  /** The text of the lists, kept while the files are shown. */
  let draft = $state('');
  let ownDraft = $state('');
  let mistakes = $state<string[]>([]);
  let ownMistakes = $state<string[]>([]);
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
      all: [...of.all],
      here: [...of.here],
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
    const found = await native.syncExcludes(id);
    if (adding) {
      if (setup.all) found.all = [...setup.all];
      found.here = [...setup.here];
    }
    lists = found;
    draft = found.all.join('\n');
    ownDraft = found.here.join('\n');
  }

  async function load() {
    try {
      await read();
      await show(true);
    } catch (e) {
      error = errorText(e);
    }
  }

  /** Writes the lists which are given; false when it is not done. */
  async function save(next: { all?: string[]; here?: string[] }): Promise<boolean> {
    if (!lists || saving) return false;
    const after = { ...lists, ...next };
    saving = true;
    try {
      if (!adding && id) {
        await native.syncSetExcludes(id, next.all ?? null, next.here ?? null, [...lists.all]);
        // as it is now: this device's own list may have moved into the folder's
        await read();
      } else {
        // Refused here when a line is not a pattern
        await ask(after);
        if (next.all) setup.all = next.all;
        if (next.here) setup.here = next.here;
        lists = after;
        draft = after.all.join('\n');
        ownDraft = after.here.join('\n');
      }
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
    // 「このデバイス」 is a condition of the folder's list, or this device's own list until it can be
    const own = selection === 'self' && lists.own === null;
    const condition = selection === 'self' ? (lists.own ?? '') : selection;
    try {
      const list = [...(own ? lists.here : lists.all)];
      const next = await native.syncTurn(list, condition, row.path, row.dir, row.excluded);
      if (await save(own ? { here: next } : { all: next })) return;
    } catch (e) {
      ui.toast(errorText(e), 'error');
    }
    box.checked = row.excluded;
  }

  async function write() {
    if (!lists) return;
    const all = listLines(draft);
    const here = listLines(ownDraft);
    try {
      [mistakes, ownMistakes] = await Promise.all([native.syncCheckList(all), native.syncCheckList(here)]);
    } catch (e) {
      ui.toast(errorText(e), 'error');
      return;
    }
    if (mistakes.length > 0 || ownMistakes.length > 0) return;
    // one which did not change is not written: another device may have changed it
    const changed = (next: string[], now: string[]) => (next.join('\n') === now.join('\n') ? undefined : next);
    if (await save({ all: changed(all, lists.all), here: changed(here, lists.here) })) ui.toast('保存しました');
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
    {#if lists.here.length > 0}
      <div class="own-label">このデバイスのみ</div>
      <textarea class="textarea own" aria-label="このデバイスのみの指定" spellcheck="false" bind:value={ownDraft}
      ></textarea>
      {#each ownMistakes as mistake (mistake)}
        <p class="error-text selectable">{mistake}</p>
      {/each}
    {/if}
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
  textarea.textarea.own {
    min-height: 120px;
  }
  .own-label {
    margin: var(--space-5) 0 var(--space-3);
    font-size: var(--fs-sm);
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
