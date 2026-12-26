<!-- A large change which waits: 「反映」 lets it happen, 「元に戻す」 brings back what it would remove or replace. -->
<script lang="ts">
  import CircleAlert from '@lucide/svelte/icons/circle-alert';
  import Button from '@3pino/ui-kit-web/Button.svelte';
  import { errorText } from '../../lib/errors';
  import { native } from '../../lib/native';
  import { confirmText, type SyncFolder } from '../../lib/sync';
  import { sync } from '../../lib/syncState.svelte';
  import { ui } from '../../lib/ui.svelte';

  let { folder }: { folder: SyncFolder } = $props();

  /** The button which was pressed and works. */
  let busy = $state<'apply' | 'revert' | null>(null);

  async function answer(apply: boolean) {
    const token = folder.confirm?.token;
    if (!token || busy) return;
    busy = apply ? 'apply' : 'revert';
    try {
      if (apply) await native.syncApprove(folder.id, token);
      else await native.syncRevert(folder.id, token);
      ui.toast(apply ? '反映しました' : '元に戻しました');
    } catch (e) {
      ui.toast(errorText(e), 'error');
    } finally {
      busy = null;
      await sync.refresh();
    }
  }
</script>

{#if folder.confirm}
  <div class="card card-warn" role="group" aria-label="{folder.name} の確認">
    <div class="row row-wrap">
      <span class="warn-icon"><CircleAlert size={20} /></span>
      <div class="info">
        <div class="selectable">{folder.name}</div>
        <div class="detail">{confirmText(folder.confirm)}</div>
        {#if folder.confirm.rolledBack}<div class="detail">サーバーが以前の状態に戻っています</div>{/if}
      </div>
      <div class="row actions">
        <Button variant="ghost" class="apply" busy={busy === 'apply'} disabled={busy !== null} onclick={() => answer(true)}>反映</Button>
        <Button variant="primary" busy={busy === 'revert'} disabled={busy !== null} onclick={() => answer(false)}>元に戻す</Button>
      </div>
    </div>
  </div>
{/if}

<style>
  .warn-icon {
    display: inline-flex;
    color: var(--warning);
  }
  /* The buttons go below when the card is narrow */
  .info {
    flex: 1 1 14em;
    min-width: 0;
  }
  .detail {
    color: var(--text-muted);
    font-size: var(--fs-sm);
  }
  .actions {
    margin-left: auto;
  }
  .actions :global(.btn.apply) {
    color: var(--danger);
  }
</style>
