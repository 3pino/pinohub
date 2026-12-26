<!-- The files of a folder which changed lately; each leads to its versions. -->
<script lang="ts">
  import FileText from '@lucide/svelte/icons/file-text';
  import { onMount } from 'svelte';
  import Page from '@3pino/ui-kit-web/Page.svelte';
  import SettingRow from '@3pino/ui-kit-web/SettingRow.svelte';
  import StatusLine from '@3pino/ui-kit-web/StatusLine.svelte';
  import { errorText } from '../../lib/errors';
  import { native } from '../../lib/native';
  import { dateTime, whoText, type SyncChange, type SyncFolder } from '../../lib/sync';
  import { ui } from '../../lib/ui.svelte';

  let { folder }: { folder: SyncFolder } = $props();

  let changes = $state<SyncChange[] | null>(null);
  let error = $state<string | null>(null);

  onMount(() => {
    void native
      .syncHistory(folder.id)
      .then((listed) => (changes = listed))
      .catch((e) => (error = errorText(e)));
  });
</script>

<Page title="履歴" onback={() => ui.closeSyncPage()}>
  {#if error}
    <p class="error-text selectable">{error}</p>
  {:else if !changes}
    <StatusLine busy>確認中</StatusLine>
  {:else}
    {#each changes as c (c.path)}
      <SettingRow
        name={c.path}
        description={[dateTime(c.atMs), whoText(c), c.deleted ? '削除' : ''].filter(Boolean).join('　')}
        icon={FileText}
        onclick={() => ui.openSyncPage({ name: 'versions', id: folder.id, path: c.path })}
      />
    {:else}
      <p class="empty">変更はありません</p>
    {/each}
  {/if}
</Page>
