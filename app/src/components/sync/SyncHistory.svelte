<!-- The files of a folder which changed lately; each leads to its versions. -->
<script lang="ts">
  import FileText from '@lucide/svelte/icons/file-text';
  import { onMount } from 'svelte';
  import Button from '@3pino/ui-kit-web/Button.svelte';
  import Loader from '@3pino/ui-kit-web/Loader.svelte';
  import Page from '@3pino/ui-kit-web/Page.svelte';
  import SettingRow from '@3pino/ui-kit-web/SettingRow.svelte';
  import { errorText } from '../../lib/errors';
  import { native } from '../../lib/native';
  import { dateTime, whoText, type SyncChange, type SyncFolder } from '../../lib/sync';
  import { ui } from '../../lib/ui.svelte';

  let { folder }: { folder: SyncFolder } = $props();

  let changes = $state<SyncChange[] | null>(null);
  let error = $state<string | null>(null);
  /** How many are listed; every file can be reached. */
  const STEP = 200;
  let shown = $state(STEP);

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
    <Loader center />
  {:else}
    {#each changes.slice(0, shown) as c (c.path)}
      <SettingRow
        name={c.path}
        description={[dateTime(c.atMs), whoText(c), c.deleted ? '削除' : ''].filter(Boolean).join('　')}
        icon={FileText}
        onclick={() => ui.openSyncPage({ name: 'versions', id: folder.id, path: c.path })}
      />
    {:else}
      <p class="empty">変更はありません</p>
    {/each}
    {#if changes.length > shown}
      <div><Button onclick={() => (shown += STEP)}>続きを表示</Button></div>
    {/if}
  {/if}
</Page>
