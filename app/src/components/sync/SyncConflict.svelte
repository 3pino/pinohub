<!-- One conflict: the two contents side by side, and which becomes the file. -->
<script lang="ts">
  import FileText from '@lucide/svelte/icons/file-text';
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
    diffLines,
    whoText,
    type ConflictChoice,
    type ConflictDetail,
    type ConflictSide,
    type DiffLine,
    type SyncFolder,
  } from '../../lib/sync';
  import { sync } from '../../lib/syncState.svelte';
  import { ui } from '../../lib/ui.svelte';

  let { folder, conflict }: { folder: SyncFolder; conflict: string } = $props();

  let detail = $state<ConflictDetail | null>(null);
  let error = $state<string | null>(null);
  let busy = $state<ConflictChoice | null>(null);

  async function load() {
    try {
      detail = await native.syncConflict(folder.id, conflict);
      error = null;
    } catch (e) {
      detail = null;
      error = errorText(e);
    }
  }
  onMount(() => void load());

  interface Version {
    choice: ConflictChoice;
    /** null: the file is deleted. */
    side: ConflictSide | null;
    lines: DiffLine[] | null;
    name: string;
    button: string;
  }

  const versions = $derived.by((): Version[] => {
    if (!detail) return [];
    const { kept, current } = detail;
    const diff = current?.text != null && kept.text !== null ? diffLines(current.text, kept.text) : null;
    const plain = (text: string | null) => (text === null ? null : diffLines(text, text).a);
    const sameName = current !== null && whoText(current) === whoText(kept);
    const named = (side: ConflictSide, otherwise: string) =>
      sameName ? otherwise : side.device ? `${side.device} の版` : '共有の版';
    const list: Version[] = [
      {
        choice: 'current',
        side: current,
        lines: diff?.a ?? plain(current?.text ?? null),
        name: current ? whoText(current) : '現在',
        button: current ? named(current, '現在の版') : '削除を維持',
      },
      {
        choice: 'conflict',
        side: kept,
        lines: diff?.b ?? plain(kept.text),
        name: whoText(kept),
        button: named(kept, 'もう一方の版'),
      },
    ];
    // This device's on the left
    return kept.thisDevice && !current?.thisDevice ? list.reverse() : list;
  });

  async function choose(choice: ConflictChoice, done: string) {
    if (!detail || busy) return;
    busy = choice;
    try {
      await native.syncResolve(folder.id, detail.id, choice, detail.currentVersion);
      ui.toast(done);
      await sync.refresh();
      ui.closeSyncPage();
    } catch (e) {
      ui.toast(errorText(e), 'error');
      await load();
    } finally {
      busy = null;
    }
  }
</script>

<Page title="競合" onback={() => ui.closeSyncPage()}>
  {#if error}
    <p class="error-text selectable">{error}</p>
  {:else if !detail}
    <Loader center />
  {:else}
    <SettingRow name={detail.path} description={folder.name} icon={FileText} class="selectable" />
    <div class="versions">
      {#each versions as v (v.choice)}
        <article class="version" aria-label={v.name}>
          <header>
            <b>{v.name}</b>
            {#if v.side?.thisDevice}<span class="pill pill-muted">このデバイス</span>{/if}
            {#if v.side}<time>{dateTime(v.side.timeMs)}</time>{/if}
          </header>
          <div class="content selectable">
            {#if !v.side}
              <p class="other">削除されています</p>
            {:else if v.lines}
              <pre>{#each v.lines as line, i (i)}<span class:diff={line.diff}>{line.text}</span>{/each}</pre>
            {:else}
              <p class="other">{formatSize(v.side.size)}</p>
            {/if}
          </div>
          <Button
            variant="primary"
            busy={busy === v.choice}
            disabled={busy !== null}
            onclick={() => choose(v.choice, v.side ? `${v.button}にしました` : `${v.button}しました`)}>{v.button}</Button
          >
        </article>
      {/each}
    </div>
    <!-- A copy of an app's settings would be read by nothing -->
    {#if detail.current && !folder.appSettings}
      <div class="both">
        <Button busy={busy === 'both'} disabled={busy !== null} onclick={() => choose('both', '両方を残しました')}>両方を残す</Button>
      </div>
    {/if}
  {/if}
</Page>

<style>
  .versions {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: var(--space-6);
    margin-top: var(--space-6);
  }
  :global(.is-mobile) .versions {
    grid-template-columns: 1fr;
  }
  .version {
    display: flex;
    flex-direction: column;
    min-width: 0;
    border: 1px solid var(--border);
    border-radius: var(--radius);
    background: var(--surface);
    overflow: hidden;
  }
  header {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--space-4);
    padding: var(--space-4) var(--space-6);
    border-bottom: 1px solid var(--border);
    font-size: var(--fs-base);
  }
  header b {
    font-weight: var(--fw-semibold);
    overflow-wrap: anywhere;
  }
  time {
    margin-left: auto;
    color: var(--text-muted);
    font-size: var(--fs-sm);
    white-space: nowrap;
  }
  .content {
    flex: 1;
    min-width: 0;
  }
  pre {
    margin: 0;
    padding: var(--space-4) 0;
    font-family: var(--mono);
    font-size: var(--fs-sm);
    line-height: 1.7;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }
  pre span {
    display: block;
    min-height: 1lh;
    padding: 0 var(--space-6);
  }
  pre span.diff {
    background: var(--mark);
  }
  .other {
    margin: 0;
    padding: var(--space-6);
    color: var(--text-muted);
    font-size: var(--fs-sm);
  }
  .version > :global(.btn) {
    margin: var(--space-4) var(--space-6) var(--space-6);
  }
  .both {
    display: flex;
    justify-content: center;
    margin-top: var(--space-6);
  }
</style>
