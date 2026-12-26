<!-- The versions of one file, the newest first; 「戻す」 makes an earlier one current. -->
<script lang="ts">
  import { onMount } from 'svelte';
  import Button from '@3pino/ui-kit-web/Button.svelte';
  import Page from '@3pino/ui-kit-web/Page.svelte';
  import SettingRow from '@3pino/ui-kit-web/SettingRow.svelte';
  import StatusLine from '@3pino/ui-kit-web/StatusLine.svelte';
  import { formatSize } from '../../lib/clips';
  import { errorText } from '../../lib/errors';
  import { native } from '../../lib/native';
  import { dateTime, fileName, whoText, type SyncFolder, type SyncVersion } from '../../lib/sync';
  import { ui } from '../../lib/ui.svelte';

  let { folder, path }: { folder: SyncFolder; path: string } = $props();

  let versions = $state<SyncVersion[] | null>(null);
  let error = $state<string | null>(null);
  let busy = $state(false);

  async function load() {
    try {
      versions = await native.syncVersions(folder.id, path);
      error = null;
    } catch (e) {
      error = errorText(e);
    }
  }
  onMount(() => void load());

  async function restore(version: SyncVersion) {
    busy = true;
    // The current file as it is shown; none: it is deleted
    const current = versions?.find((v) => v.current && v.size !== null)?.version ?? null;
    try {
      await native.syncRestore(folder.id, path, version.version, current);
      ui.toast('戻しました');
    } catch (e) {
      ui.toast(errorText(e), 'error');
    } finally {
      await load();
      busy = false;
    }
  }
</script>

<Page title={fileName(path)} onback={() => ui.closeSyncPage()}>
  {#if error}
    <p class="error-text selectable">{error}</p>
  {:else if !versions}
    <StatusLine busy>確認中</StatusLine>
  {:else}
    {#each versions as v (v.version)}
      <SettingRow name={dateTime(v.atMs)} description="{whoText(v)}　{v.size === null ? '削除' : formatSize(v.size)}">
        {#snippet control()}
          {#if v.current}
            <span class="current">現在</span>
          {:else if v.size !== null}
            <Button disabled={busy} onclick={() => restore(v)}>戻す</Button>
          {/if}
        {/snippet}
      </SettingRow>
    {/each}
  {/if}
</Page>

<style>
  .current {
    color: var(--success);
    font-size: var(--fs-sm);
    font-weight: var(--fw-semibold);
  }
</style>
