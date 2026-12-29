<!-- Starting a sync folder on this device: a new one from a folder of this device, or (`target`) a folder of the server
     downloaded here. The counts of what would be sent and received are shown first. -->
<script lang="ts">
  import { onMount } from 'svelte';
  import Download from '@lucide/svelte/icons/download';
  import EyeOff from '@lucide/svelte/icons/eye-off';
  import TriangleAlert from '@lucide/svelte/icons/triangle-alert';
  import Button from '@3pino/ui-kit-web/Button.svelte';
  import Page from '@3pino/ui-kit-web/Page.svelte';
  import SegmentedButton from '@3pino/ui-kit-web/SegmentedButton.svelte';
  import SettingRow from '@3pino/ui-kit-web/SettingRow.svelte';
  import Loader from '@3pino/ui-kit-web/Loader.svelte';
  import StatusLine from '@3pino/ui-kit-web/StatusLine.svelte';
  import { formatSize } from '../../lib/clips';
  import { errorText } from '../../lib/errors';
  import { native } from '../../lib/native';
  import { baseName, type ServerFolder, type SyncCheck } from '../../lib/sync';
  import { sync } from '../../lib/syncState.svelte';
  import { ui } from '../../lib/ui.svelte';
  import SyncDevices from './SyncDevices.svelte';
  import SyncFiles from './SyncFiles.svelte';

  let { target = null }: { target?: ServerFolder | null } = $props();

  const setup = sync.setup;
  let check = $state<SyncCheck | null>(null);
  let checking = $state(false);
  let starting = $state(false);
  let error = $state<string | null>(null);
  let asked = 0;

  const files = (count: number, bytes: number) => `${count.toLocaleString()} 件　${formatSize(bytes)}`;
  /** The list as plain values, as a command takes it. */
  const snapshot = (list: string[] | null) => (list === null ? null : [...list]);

  async function count() {
    const mine = ++asked;
    check = null;
    error = null;
    const { place, path } = setup;
    if (!place || !path) {
      checking = false;
      return;
    }
    checking = true;
    try {
      const found = await native.syncCheck(place.root, path, snapshot(setup.all), snapshot(setup.here) ?? []);
      if (mine === asked) check = found;
    } catch (e) {
      if (mine === asked) error = errorText(e);
    } finally {
      if (mine === asked) checking = false;
    }
  }

  async function pick() {
    try {
      const picked = await native.syncPickFolder();
      if (!picked) return;
      // What was chosen from another folder's files
      if (!target && setup.place?.root !== picked.root) {
        setup.all = null;
        setup.here = [];
      }
      setup.place = picked;
      // A new folder is named on the share as it is here, unless another place was picked there
      if (!target && !setup.named) setup.path = baseName(picked.root);
      await count();
    } catch (e) {
      error = errorText(e);
    }
  }

  async function first() {
    if (target && !setup.place) {
      try {
        const offered = await native.syncDefaultFolder(target.name);
        // Not over a folder picked meanwhile
        setup.place ??= offered;
      } catch (e) {
        error = errorText(e);
      }
    }
    await count();
  }

  async function start() {
    const place = setup.place;
    if (!place || !check || starting) return;
    starting = true;
    try {
      // Not compared yet with this device's files: the share's must be none, or they are compared first
      const ifEmpty = !check.exists && check.localFiles > 0;
      const choice = check.different > 0 ? setup.choice : null;
      const [all, here] = [snapshot(setup.all), snapshot(setup.here) ?? []];
      if (await native.syncAdd(place.root, setup.path, ifEmpty, choice, all, here)) {
        ui.toast(target ? 'ダウンロードを開始しました' : '同期を開始しました');
        await sync.refresh();
        ui.syncPages = [];
        void sync.askServer().catch(() => {});
      } else {
        // The folder of the share turned out to hold files: what would be replaced is shown first
        await count();
        ui.toast('共有のファイルを確認してください');
      }
    } catch (e) {
      error = errorText(e);
    } finally {
      starting = false;
    }
  }

  const exclude = () => ui.openSyncPage({ name: 'exclude', id: target?.id ?? check?.id ?? null, adding: true });

  onMount(() => void first());
</script>

<Page title={target?.name ?? '追加'} onback={() => ui.closeSyncPage()}>
  {#if target}
    <div class="chips-row">
      <SyncDevices devices={target.devices} me={sync.server?.me ?? ''} />
    </div>
  {/if}

  <span class="field-label">このデバイス</span>
  <div class="row">
    <output class="input grow path selectable">{setup.place?.shown ?? ''}</output>
    <Button disabled={starting} onclick={pick}>{target ? '変更' : '選択'}</Button>
  </div>

  {#if !target}
    <span class="field-label second">共有</span>
    <div class="row">
      <output class="input grow path selectable">{setup.path ? `public/${setup.path}` : ''}</output>
      <Button disabled={starting || !setup.path} onclick={() => ui.openSyncPage({ name: 'share' })}>変更</Button>
    </div>
  {/if}

  {#if error}
    <p class="error-text selectable">{error}</p>
  {:else if checking}
    <Loader center label="確認中" />
  {:else if check}
    <dl class="counts">
      {#if check.exists}
        <dt>ダウンロード</dt>
        <dd>{files(check.remoteOnly, check.remoteOnlyBytes)}</dd>
        {#if check.localOnly > 0}
          <dt>アップロード</dt>
          <dd>{files(check.localOnly, check.localOnlyBytes)}</dd>
        {/if}
      {:else}
        <dt>アップロード</dt>
        <dd>{files(check.localFiles, check.localBytes)}</dd>
        <!-- Files which are already there: compared with this device's when 「開始」 is pressed -->
        {#if check.remoteKnown && check.remoteFiles > 0}
          <dt>共有のファイル</dt>
          <dd>{files(check.remoteFiles, check.remoteBytes)}</dd>
        {/if}
      {/if}
      {#if check.unsyncable > 0}
        <dt>同期できないファイル</dt>
        <dd>{check.unsyncable} 件</dd>
      {/if}
    </dl>
    <SettingRow name="対象外" icon={EyeOff} onclick={exclude}>
      {#snippet control()}
        <span class="excluded">{check?.excluded.toLocaleString()} 件</span>
      {/snippet}
    </SettingRow>
    {#if check.different > 0}
      {@const paths = check.differentPaths}
      <div class="differs">
        <div class="row">
          <span class="grow">内容が違うファイル {check.different} 件</span>
          <SegmentedButton
            label="内容が違うファイル"
            options={[
              { value: 'download', label: 'ダウンロード' },
              { value: 'upload', label: 'アップロード' },
            ]}
            bind:value={setup.choice}
          />
        </div>
        {#key check}
          <SyncFiles load={async () => paths.map((path) => ({ path }))} />
        {/key}
      </div>
    {/if}
    {#if check.tools.length > 0}
      <StatusLine kind="warn" icon={TriangleAlert}>{check.tools.join('、')} が同期しているフォルダです</StatusLine>
    {/if}
  {/if}
</Page>

<div class="footer">
  <div>
    <Button variant="primary" busy={starting} disabled={!check} icon={target ? Download : undefined} onclick={start}>
      {target ? 'ダウンロード' : '開始'}
    </Button>
  </div>
</div>

<style>
  .chips-row {
    margin-bottom: var(--space-6);
  }
  .path {
    display: block;
    min-width: 0;
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
    line-height: 34px;
  }
  .second {
    margin-top: var(--space-6);
  }
  .counts {
    display: grid;
    grid-template-columns: 1fr auto;
    gap: var(--space-2) var(--space-6);
    margin: var(--space-7) 0;
    font-size: var(--fs-base);
  }
  .excluded {
    color: var(--text-muted);
    font-size: var(--fs-sm);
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
    margin-bottom: var(--space-6);
    padding: var(--space-5) var(--space-6);
    border: 1px solid var(--border);
    border-radius: var(--radius);
    font-size: var(--fs-base);
  }
  .differs .row {
    flex-wrap: wrap;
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
  @media (max-width: 640px) {
    .footer > div :global(.btn) {
      flex: 1;
    }
  }
</style>
