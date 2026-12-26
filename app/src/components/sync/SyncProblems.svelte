<!-- The files of a folder which cannot be synchronised. They are left as they are, never deleted. -->
<script lang="ts">
  import FileText from '@lucide/svelte/icons/file-text';
  import { untrack } from 'svelte';
  import Page from '@3pino/ui-kit-web/Page.svelte';
  import SettingRow from '@3pino/ui-kit-web/SettingRow.svelte';
  import StatusLine from '@3pino/ui-kit-web/StatusLine.svelte';
  import { errorText } from '../../lib/errors';
  import { native } from '../../lib/native';
  import { problemText, type SyncFolder, type SyncProblem } from '../../lib/sync';
  import { ui } from '../../lib/ui.svelte';

  let { folder }: { folder: SyncFolder } = $props();

  let problems = $state<SyncProblem[] | null>(null);
  let error = $state<string | null>(null);

  async function load() {
    try {
      problems = await native.syncProblems(folder.id);
      error = null;
    } catch (e) {
      error = errorText(e);
    }
  }

  const count = $derived(folder.problems);
  $effect(() => {
    void count;
    untrack(() => void load());
  });
</script>

<Page title="同期できないファイル" onback={() => ui.closeSyncPage()}>
  {#if error}
    <p class="error-text selectable">{error}</p>
  {:else if !problems}
    <StatusLine busy>確認中</StatusLine>
  {:else}
    {#each problems as p (p.path + p.kind)}
      <SettingRow name={p.path} description={problemText(p.kind)} icon={FileText} class="selectable" />
    {:else}
      <p class="empty">ありません</p>
    {/each}
  {/if}
</Page>
