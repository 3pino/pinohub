<!-- 「開始」 of 「アプリの設定」: what becomes of this device's settings and the server's is shown first. -->
<script lang="ts">
  import { onMount } from 'svelte';
  import CircleAlert from '@lucide/svelte/icons/circle-alert';
  import TriangleAlert from '@lucide/svelte/icons/triangle-alert';
  import Button from '@3pino/ui-kit-web/Button.svelte';
  import Page from '@3pino/ui-kit-web/Page.svelte';
  import SegmentedButton from '@3pino/ui-kit-web/SegmentedButton.svelte';
  import SettingRow from '@3pino/ui-kit-web/SettingRow.svelte';
  import Loader from '@3pino/ui-kit-web/Loader.svelte';
  import StatusLine from '@3pino/ui-kit-web/StatusLine.svelte';
  import { errorText } from '../../lib/errors';
  import { native } from '../../lib/native';
  import { outdatedTexts, type AppSettingsCheck, type JoinChoice } from '../../lib/sync';
  import { sync } from '../../lib/syncState.svelte';
  import { ui } from '../../lib/ui.svelte';
  import SyncFiles from './SyncFiles.svelte';

  /** The host's word for Android's access to all files, which is granted in the settings' first page. */
  const NO_ACCESS = '権限が必要';

  let check = $state<AppSettingsCheck | null>(null);
  /** Whose content is taken where the two differ. */
  let choice = $state<JoinChoice>('download');
  let starting = $state(false);
  let error = $state<string | null>(null);

  const outdated = $derived(outdatedTexts(check?.outdated));

  async function count() {
    check = null;
    error = null;
    try {
      check = await native.syncAppSettingsCheck();
    } catch (e) {
      error = errorText(e);
    }
  }

  async function start() {
    if (!check || starting) return;
    starting = true;
    error = null;
    try {
      if (await native.syncAppSettingsStart(check.exists ? choice : null)) {
        ui.toast('同期を開始しました');
        await sync.refresh();
        ui.syncPages = [];
        void sync.askServer().catch(() => {});
      } else {
        // Another device started it meanwhile: what it put there is shown first
        await count();
      }
    } catch (e) {
      error = errorText(e);
    } finally {
      starting = false;
    }
  }

  onMount(() => void count());
</script>

<Page title="アプリの設定" onback={() => ui.closeSyncPage()}>
  {#if error === NO_ACCESS}
    <SettingRow name={error} icon={CircleAlert} class="check-warn" onclick={() => ui.showPermissions()} />
  {:else if error}
    <p class="error-text selectable">{error}</p>
  {/if}
  {#if check}
    {#if !check.exists}
      <p class="lead">このデバイスの設定を、他のデバイスで使います</p>
    {:else if check.differentPaths.length === 0}
      <p class="lead">他のデバイスの設定を使います</p>
    {:else}
      {@const paths = check.differentPaths}
      <div class="differs">
        <div class="row">
          <span class="grow">使う設定</span>
          <SegmentedButton
            label="使う設定"
            options={[
              { value: 'download', label: '他のデバイス' },
              { value: 'upload', label: 'このデバイス' },
            ]}
            bind:value={choice}
          />
        </div>
        <span class="note">内容が違う {paths.length} 件は、以前の版に残ります</span>
        {#key check}
          <SyncFiles load={async () => paths.map((path) => ({ path }))} />
        {/key}
      </div>
    {/if}
    <dl class="counts">
      {#if check.download > 0}
        <dt>ダウンロード</dt>
        <dd>{check.download.toLocaleString()} 件</dd>
      {/if}
      {#if check.upload > 0}
        <dt>アップロード</dt>
        <dd>{check.upload.toLocaleString()} 件</dd>
      {/if}
    </dl>
    {#each outdated as text (text)}
      <StatusLine kind="warn" icon={TriangleAlert}>{text}</StatusLine>
    {/each}
    {#if check.tools.length > 0}
      <StatusLine kind="warn" icon={TriangleAlert}>{check.tools.join('、')} が同期しているフォルダです</StatusLine>
    {/if}
  {:else if !error}
    <Loader center label="確認中" />
  {/if}
</Page>

<div class="footer">
  <div>
    <Button variant="primary" busy={starting} disabled={!check || starting} onclick={start}>開始</Button>
  </div>
</div>

<style>
  .lead {
    margin: 0;
    font-size: var(--fs-base);
  }
  .counts {
    display: grid;
    grid-template-columns: 1fr auto;
    gap: var(--space-2) var(--space-6);
    margin: var(--space-7) 0;
    font-size: var(--fs-base);
  }
  .counts dt {
    color: var(--text-muted);
  }
  .counts dd {
    margin: 0;
    text-align: right;
    font-variant-numeric: tabular-nums;
  }
  .differs {
    display: flex;
    flex-direction: column;
    gap: var(--space-4);
    padding: var(--space-5) var(--space-6);
    border: 1px solid var(--border);
    border-radius: var(--radius);
    font-size: var(--fs-base);
  }
  .differs .row {
    flex-wrap: wrap;
  }
  .note {
    color: var(--text-muted);
    font-size: var(--fs-sm);
  }
  .footer {
    flex: none;
    padding: var(--space-5) var(--space-7);
    border-top: 1px solid var(--border);
  }
  .footer > div {
    display: flex;
    justify-content: flex-end;
    max-width: 688px;
    margin: 0 auto;
  }
</style>
