<!-- The files of a folder, the last changed first; each leads to its versions. -->
<script lang="ts">
  import FileText from '@lucide/svelte/icons/file-text';
  import { onMount } from 'svelte';
  import Button from '@3pino/ui-kit-web/Button.svelte';
  import Loader from '@3pino/ui-kit-web/Loader.svelte';
  import Page from '@3pino/ui-kit-web/Page.svelte';
  import SettingRow from '@3pino/ui-kit-web/SettingRow.svelte';
  import { errorText } from '../../lib/errors';
  import { native } from '../../lib/native';
  import { dateTime, whoText, type ListedFile, type SyncFolder } from '../../lib/sync';
  import { ui } from '../../lib/ui.svelte';

  let { folder }: { folder: SyncFolder } = $props();

  let files = $state<ListedFile[] | null>(null);
  let error = $state<string | null>(null);
  /** How many are listed; every file can be reached. */
  const STEP = 200;
  let shown = $state(STEP);

  onMount(() => {
    void native
      .syncFiles(folder.id)
      .then((listed) => (files = listed))
      .catch((e) => (error = errorText(e)));
  });
</script>

<Page title="ファイルの版" onback={() => ui.closeSyncPage()}>
  {#if error}
    <p class="error-text selectable">{error}</p>
  {:else if !files}
    <Loader center />
  {:else}
    {#each files.slice(0, shown) as file (file.path)}
      <SettingRow
        name={file.path}
        description={[dateTime(file.atMs), whoText(file), file.deleted ? '削除' : ''].filter(Boolean).join('　')}
        icon={FileText}
        onclick={() => ui.openSyncPage({ name: 'versions', id: folder.id, path: file.path })}
      />
    {:else}
      <p class="empty">ファイルはありません</p>
    {/each}
    {#if files.length > shown}
      <div><Button onclick={() => (shown += STEP)}>続きを表示</Button></div>
    {/if}
  {/if}
</Page>
