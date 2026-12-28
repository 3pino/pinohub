<!-- 「アプリの設定」 while this device does not synchronise it: always in the list, with 「開始」. -->
<script lang="ts">
  import Settings from '@lucide/svelte/icons/settings';
  import Button from '@3pino/ui-kit-web/Button.svelte';
  import { sync } from '../../lib/syncState.svelte';
  import { ui } from '../../lib/ui.svelte';

  const offered = $derived(sync.server?.appSettings ?? null);
  const note = $derived.by(() => {
    if (offered?.state === 'unsupported') return 'サーバーが未対応';
    return offered?.state === 'update_required' ? '更新が必要' : null;
  });
</script>

<div class="app-settings" role="group" aria-label="アプリの設定">
  <span class="icon"><Settings size={20} /></span>
  <div class="info">
    <div class="name">アプリの設定</div>
    {#if note}<div class="note">{note}</div>{/if}
  </div>
  <Button
    variant="primary"
    disabled={offered?.state !== 'ok' || !!sync.view?.unreadable}
    onclick={() => ui.openSyncPage({ name: 'appSettings' })}
  >
    開始
  </Button>
</div>

<style>
  .app-settings {
    display: flex;
    align-items: center;
    gap: var(--space-5);
    padding: var(--space-6) var(--space-6) var(--space-6) var(--space-7);
    border: 1px solid var(--border);
    border-radius: var(--radius);
    background: var(--surface);
  }
  .icon {
    display: inline-flex;
    color: var(--text-muted);
  }
  .info {
    flex: 1;
    min-width: 0;
  }
  .name {
    font-weight: var(--fw-semibold);
  }
  .note {
    color: var(--text-muted);
    font-size: var(--fs-sm);
  }
</style>
