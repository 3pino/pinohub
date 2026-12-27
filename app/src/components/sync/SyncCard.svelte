<!-- One sync folder in the list: on this device (its state, and the notice of a large change), or only on others
     (「ダウンロード」). -->
<script lang="ts">
  import ChevronRight from '@lucide/svelte/icons/chevron-right';
  import CircleAlert from '@lucide/svelte/icons/circle-alert';
  import CircleCheck from '@lucide/svelte/icons/circle-check';
  import Download from '@lucide/svelte/icons/download';
  import Folder from '@lucide/svelte/icons/folder';
  import FolderSync from '@lucide/svelte/icons/folder-sync';
  import X from '@lucide/svelte/icons/x';
  import Button from '@3pino/ui-kit-web/Button.svelte';
  import IconButton from '@3pino/ui-kit-web/IconButton.svelte';
  import { errorText } from '../../lib/errors';
  import { native } from '../../lib/native';
  import { largeText, rowIcon, rowStatus, type LargeChange, type ServerFolder, type SyncFolder } from '../../lib/sync';
  import { revertChange } from '../../lib/syncRevert';
  import { sync } from '../../lib/syncState.svelte';
  import { ui } from '../../lib/ui.svelte';
  import SyncDevices from './SyncDevices.svelte';

  let { folder = null, remote = null }: { folder?: SyncFolder | null; remote?: ServerFolder | null } = $props();

  const ICONS = { alert: CircleAlert, ok: CircleCheck, busy: FolderSync, folder: Folder };

  const name = $derived(folder?.name ?? remote?.name ?? '');
  const status = $derived(folder ? rowStatus(folder) : null);
  const Icon = $derived(folder ? ICONS[rowIcon(folder)] : Folder);
  const tone = $derived(folder ? rowIcon(folder) : 'folder');
  const change = $derived(folder?.large[0] ?? null);

  let busy = $state(false);

  function open() {
    if (folder) {
      ui.openSyncPage({ name: 'folder', id: folder.id });
    } else if (remote) {
      sync.begin(remote.path);
      ui.openSyncPage({ name: 'download', id: remote.id });
    }
  }

  function counted(change: LargeChange): string {
    if (change.changed === 0) return `${change.deleted} 件の削除`;
    if (change.deleted === 0) return `${change.changed} 件の変更`;
    return `削除 ${change.deleted} 件と変更 ${change.changed} 件`;
  }

  async function undo(change: LargeChange) {
    busy = true;
    await revertChange(folder!.id, change.id, 'undo', null, () => ({
      title: `${counted(change)}を取り消しますか？`,
      okLabel: '取り消し',
      done: '取り消しました',
    }));
    busy = false;
  }

  async function close(change: LargeChange) {
    try {
      await native.syncCloseLarge(folder!.id, change.id);
    } catch (e) {
      ui.toast(errorText(e), 'error');
    }
    await sync.refresh();
  }
</script>

<div class="sync-card">
  <button type="button" class="main" onclick={open}>
    <span class="head">
      <span class="icon-{tone}"><Icon size={20} /></span>
      <span class="name">{name}</span>
      {#if status}
        <span class="state {status.tone}">{status.text}</span>
        <ChevronRight size={18} class="chevron" aria-hidden="true" />
      {:else}
        <span class="btn"><Download size={15} />ダウンロード</span>
      {/if}
    </span>
    <SyncDevices devices={remote?.devices ?? []} me={sync.server?.me ?? ''} {folder} />
  </button>
  {#if change}
    <div class="notice">
      <span>{largeText(change)}</span>
      <Button {busy} onclick={() => undo(change)}>取り消し</Button>
      <IconButton label="閉じる" icon={X} onclick={() => close(change)} />
    </div>
  {/if}
</div>

<style>
  .sync-card {
    border: 1px solid var(--border);
    border-radius: var(--radius);
    background: var(--surface);
  }
  .main {
    display: flex;
    flex-direction: column;
    gap: var(--space-4);
    width: 100%;
    padding: var(--space-6) var(--space-6) var(--space-6) var(--space-7);
    border: none;
    border-radius: var(--radius);
    background: none;
    color: var(--text);
    text-align: left;
  }
  .main:hover {
    background: var(--surface-2);
  }
  .head {
    display: flex;
    align-items: center;
    gap: var(--space-5);
    min-height: 34px;
  }
  .head > span:first-child {
    display: inline-flex;
    color: var(--text-muted);
  }
  .head > .icon-alert:first-child {
    color: var(--warning);
  }
  .head > .icon-ok:first-child {
    color: var(--success);
  }
  .head > .icon-busy:first-child {
    color: var(--accent);
  }
  .head :global(.chevron) {
    flex: none;
    color: var(--text-muted);
  }
  .name {
    flex: 1;
    min-width: 0;
    font-weight: var(--fw-semibold);
    overflow-wrap: anywhere;
  }
  .state {
    font-size: var(--fs-sm);
    font-weight: var(--fw-semibold);
    white-space: nowrap;
  }
  .state.ok {
    color: var(--success);
  }
  .state.warn {
    color: var(--warning);
  }
  .state.busy {
    color: var(--accent);
  }
  .state.muted {
    color: var(--text-muted);
  }
  .notice {
    display: flex;
    align-items: center;
    gap: var(--space-4);
    padding: var(--space-4) var(--space-5) var(--space-4) var(--space-7);
    border-top: 1px solid var(--border);
    font-size: var(--fs-base);
  }
  .notice > span {
    flex: 1;
    min-width: 0;
  }
</style>
