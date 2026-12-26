<!-- The conflicts of a folder; with one only, it is shown at once. -->
<script lang="ts">
  import FileText from '@lucide/svelte/icons/file-text';
  import { untrack } from 'svelte';
  import Page from '@3pino/ui-kit-web/Page.svelte';
  import SettingRow from '@3pino/ui-kit-web/SettingRow.svelte';
  import StatusLine from '@3pino/ui-kit-web/StatusLine.svelte';
  import { errorText } from '../../lib/errors';
  import { native } from '../../lib/native';
  import { dateTime, whoText, type ConflictSummary, type SyncFolder } from '../../lib/sync';
  import { ui } from '../../lib/ui.svelte';

  let { folder }: { folder: SyncFolder } = $props();

  let conflicts = $state<ConflictSummary[] | null>(null);
  let error = $state<string | null>(null);

  async function load() {
    try {
      const listed = await native.syncConflicts(folder.id);
      error = null;
      const only = listed.length === 1 ? listed[0] : undefined;
      // In place of this page: back from the conflict goes to the folder
      if (only && ui.syncPages.at(-1)?.name === 'conflicts') {
        ui.syncPages = [...ui.syncPages.slice(0, -1), { name: 'conflict', id: folder.id, conflict: only.id }];
      } else {
        conflicts = listed;
      }
    } catch (e) {
      error = errorText(e);
    }
  }

  // Read again when the number of the folder changes (also after listing them, which tells it)
  const count = $derived(folder.conflicts);
  $effect(() => {
    void count;
    untrack(() => void load());
  });
</script>

<Page title="競合" onback={() => ui.closeSyncPage()}>
  {#if error}
    <p class="error-text selectable">{error}</p>
  {:else if !conflicts}
    <StatusLine busy>確認中</StatusLine>
  {:else}
    {#each conflicts as c (c.id)}
      <SettingRow
        name={c.path}
        description="{dateTime(c.atMs)}　{whoText(c)}"
        icon={FileText}
        onclick={() => ui.openSyncPage({ name: 'conflict', id: folder.id, conflict: c.id })}
      />
    {:else}
      <p class="empty">競合はありません</p>
    {/each}
  {/if}
</Page>
