<!-- Adding a sync folder: the folder of this device, the folder of the share, the counts, 「開始」. -->
<script lang="ts">
  import { onMount } from 'svelte';
  import TriangleAlert from '@lucide/svelte/icons/triangle-alert';
  import Button from '@3pino/ui-kit-web/Button.svelte';
  import Modal from '@3pino/ui-kit-web/Modal.svelte';
  import StatusLine from '@3pino/ui-kit-web/StatusLine.svelte';
  import { formatSize } from '../../lib/clips';
  import { errorText } from '../../lib/errors';
  import { native } from '../../lib/native';
  import { baseName, type ServerFolder, type SyncCheck } from '../../lib/sync';
  import { sync } from '../../lib/syncState.svelte';
  import { ui } from '../../lib/ui.svelte';
  import SyncFiles from './SyncFiles.svelte';

  let { onclose }: { onclose: () => void } = $props();

  let root = $state<string | null>(null);
  let path = $state('');
  let check = $state<SyncCheck | null>(null);
  let checking = $state(false);
  let adding = $state(false);
  let error = $state<string | null>(null);
  /** The folders of other devices, once 「選択」 of the share was pressed. */
  let others = $state<ServerFolder[] | null>(null);
  let asked = 0;
  /** The name of the share was typed or picked: another folder of this device does not change it. */
  let named = false;

  const POLICY_TEXT = { manual: '手動で選択', latest: '最新を採用', unknown: '' };

  async function count() {
    const mine = ++asked;
    check = null;
    error = null;
    const wanted = path.trim().replace(/^\/+|\/+$/g, '');
    if (!root || !wanted) {
      checking = false;
      return;
    }
    checking = true;
    try {
      const found = await native.syncCheck(root, wanted);
      if (mine === asked) {
        path = wanted;
        check = found;
      }
    } catch (e) {
      if (mine === asked) error = errorText(e);
    } finally {
      if (mine === asked) checking = false;
    }
  }

  /** The name typed differs from the one counted. */
  function typed() {
    named = true;
    asked++;
    check = null;
    checking = false;
  }

  async function pickRoot() {
    try {
      const picked = await native.syncPickFolder();
      if (!picked) return;
      root = picked;
      if (!named || !path.trim()) {
        path = baseName(picked);
        named = false;
      }
      await count();
    } catch (e) {
      error = errorText(e);
    }
  }

  async function listOthers() {
    try {
      others = await native.syncServerFolders();
    } catch (e) {
      error = errorText(e);
    }
  }

  async function pickShare(folder: ServerFolder) {
    path = folder.path;
    named = true;
    others = null;
    await count();
  }

  async function start() {
    if (!root || !check || adding) return;
    adding = true;
    try {
      // Not compared yet with this device's files: the share's must be none, or they are compared first
      if (await native.syncAdd(root, path, !check.exists && check.localFiles > 0)) {
        ui.toast('同期を開始しました');
        await sync.refresh();
        onclose();
      } else {
        // The folder of the share turned out to hold files: what would be replaced is shown first
        await count();
        ui.toast('共有のファイルを確認してください');
      }
    } catch (e) {
      error = errorText(e);
    } finally {
      adding = false;
    }
  }

  function close() {
    if (adding) return;
    onclose();
  }

  // Also when the screen is left, and after a folder was added: what was registered and not added is unregistered
  onMount(() => {
    const remove = ui.pushLayer(close);
    return () => {
      remove();
      void native.syncCancelAdd().catch(() => {});
    };
  });
</script>

<Modal title="フォルダを追加" onclose={close}>
  <span class="field-label">このデバイス</span>
  <div class="row">
    <output class="input grow path selectable">{root ?? ''}</output>
    <Button disabled={adding} onclick={pickRoot}>選択</Button>
  </div>

  <label class="field-label share-label" for="sync-share">共有</label>
  <div class="row">
    <span class="prefix">public/</span>
    <input
      id="sync-share"
      class="input grow"
      autocomplete="off"
      spellcheck="false"
      disabled={adding}
      bind:value={path}
      oninput={typed}
      onchange={count}
    />
    <Button disabled={adding} onclick={listOthers}>選択</Button>
  </div>
  {#if others}
    <div class="others">
      {#each others as folder (folder.path)}
        <Button variant="ghost" onclick={() => pickShare(folder)}>public/{folder.path}　{folder.files} 件</Button>
      {:else}
        <p class="empty">候補はありません</p>
      {/each}
    </div>
  {/if}

  {#if error}
    <p class="error-text selectable">{error}</p>
  {:else if checking}
    <StatusLine busy>確認中</StatusLine>
  {:else if check}
    <dl class="counts">
      <dt>このデバイス</dt>
      <dd>{check.localFiles} 件　{formatSize(check.localBytes)}</dd>
      <!-- A server which cannot count a folder before it is registered: no number rather than 0 -->
      {#if check.remoteKnown}
        <dt>共有</dt>
        <dd>{check.remoteFiles} 件{check.remoteFiles > 0 ? `　${formatSize(check.remoteBytes)}` : ''}</dd>
      {/if}
      {#if check.exists && check.localOnly > 0}
        <dt>共有に追加</dt>
        <dd>{check.localOnly} 件</dd>
      {/if}
      {#if check.exists && check.remoteOnly > 0}
        <dt>このデバイスに追加</dt>
        <dd>{check.remoteOnly} 件</dd>
      {/if}
      {#if check.different > 0}
        <dt>共有の内容に置き換え</dt>
        <dd>{check.different} 件</dd>
      {/if}
      <dt>同期できないファイル</dt>
      <dd>{check.unsyncable} 件</dd>
      {#if check.policy}
        <dt>競合したとき</dt>
        <dd>{POLICY_TEXT[check.policy]}</dd>
      {/if}
    </dl>
    {#if check.different > 0}
      {@const paths = check.differentPaths}
      {#key check}
        <SyncFiles load={async () => paths.map((path) => ({ path }))} />
      {/key}
    {/if}
    {#if check.tools.length > 0}
      <StatusLine kind="warn" icon={TriangleAlert}>{check.tools.join('、')} が同期しているフォルダです</StatusLine>
    {/if}
  {/if}

  <div class="modal-actions">
    <Button variant="ghost" disabled={adding} onclick={close}>キャンセル</Button>
    <Button variant="primary" busy={adding} disabled={!check} onclick={start}>開始</Button>
  </div>
</Modal>

<style>
  .path {
    display: block;
    min-width: 0;
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
    line-height: 34px;
  }
  .share-label {
    margin-top: var(--space-6);
  }
  .prefix {
    color: var(--text-muted);
    font-size: var(--fs-base);
  }
  input {
    min-width: 0;
  }
  .others {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    margin-top: var(--space-3);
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
  .modal-actions {
    margin-top: var(--space-7);
  }
</style>
