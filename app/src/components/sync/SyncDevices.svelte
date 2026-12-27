<!-- The devices which have a sync folder, as chips: each says whether it is the same as the server, sending or
     receiving, or when it last was. -->
<script lang="ts">
  import Check from '@lucide/svelte/icons/check';
  import Monitor from '@lucide/svelte/icons/monitor';
  import RefreshCw from '@lucide/svelte/icons/refresh-cw';
  import Smartphone from '@lucide/svelte/icons/smartphone';
  import { ago, rowStatus, type Device, type SyncFolder } from '../../lib/sync';

  let { devices, me, folder = null }: { devices: Device[]; me: string; folder?: SyncFolder | null } = $props();

  // This device first, as its own state says it; the others as the server knows them
  const shown = $derived(
    [...devices].sort((a, b) => Number(b.id === me) - Number(a.id === me)).map((device) => {
      const mine = device.id === me && folder !== null;
      const tone = mine ? rowStatus(folder!).tone : device.status === 'latest' ? 'ok' : device.status === 'syncing' ? 'busy' : null;
      const at = mine ? folder!.lastSyncedMs : (device.syncedMs ?? null);
      return { device, mine, tone, when: at === null ? '未同期' : ago(at) };
    }),
  );
</script>

{#if shown.length > 0}
  <span class="devices">
    {#each shown as { device, mine, tone, when } (device.id)}
      <span class="device" class:mine>
        {#if device.mobile}<Smartphone size={13} />{:else}<Monitor size={13} />{/if}
        {device.name}
        {#if tone === 'ok'}
          <span class="ok"><Check size={13} aria-label="最新" /></span>
        {:else if tone === 'busy'}
          <span class="busy"><RefreshCw size={13} aria-label="同期中" /></span>
        {:else}
          <span class="warn">{when}</span>
        {/if}
      </span>
    {/each}
  </span>
{/if}

<style>
  .devices {
    display: flex;
    flex-wrap: wrap;
    gap: var(--space-3);
  }
  .device {
    display: inline-flex;
    align-items: center;
    gap: var(--space-2);
    height: 24px;
    padding: 0 var(--space-4);
    border: 1px solid var(--border);
    border-radius: var(--radius-pill);
    background: var(--bg);
    color: var(--text-muted);
    font-size: var(--fs-sm);
    font-weight: var(--fw-normal, 400);
    white-space: nowrap;
  }
  .device.mine {
    color: var(--text);
    font-weight: var(--fw-semibold);
  }
  .device span {
    display: inline-flex;
  }
  .ok {
    color: var(--success);
  }
  .busy {
    color: var(--accent);
  }
  .warn {
    color: var(--warning);
  }
</style>
