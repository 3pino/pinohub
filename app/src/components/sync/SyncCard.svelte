<!-- One sync folder in the list: on this device (its state), or only on others (「ダウンロード」). -->
<script lang="ts">
  import ChevronRight from '@lucide/svelte/icons/chevron-right';
  import CircleAlert from '@lucide/svelte/icons/circle-alert';
  import CircleCheck from '@lucide/svelte/icons/circle-check';
  import Download from '@lucide/svelte/icons/download';
  import Folder from '@lucide/svelte/icons/folder';
  import FolderSync from '@lucide/svelte/icons/folder-sync';
  import { rowIcon, rowStatus, type ServerFolder, type SyncFolder } from '../../lib/sync';
  import { sync } from '../../lib/syncState.svelte';
  import { ui } from '../../lib/ui.svelte';
  import SyncDevices from './SyncDevices.svelte';

  let { folder = null, remote = null }: { folder?: SyncFolder | null; remote?: ServerFolder | null } = $props();

  const ICONS = { alert: CircleAlert, ok: CircleCheck, busy: FolderSync, folder: Folder };

  const name = $derived(folder?.name ?? remote?.name ?? '');
  const status = $derived(folder ? rowStatus(folder) : null);
  const Icon = $derived(folder ? ICONS[rowIcon(folder)] : Folder);
  const tone = $derived(folder ? rowIcon(folder) : 'folder');

  function open() {
    if (folder) {
      ui.openSyncPage({ name: 'folder', id: folder.id });
    } else if (remote) {
      sync.begin(remote.path);
      ui.openSyncPage({ name: 'download', id: remote.id });
    }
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
</style>
