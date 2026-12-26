<!-- A large change which waits: 「反映」 lets it happen, 「元に戻す」 brings back what it would remove or replace. -->
<script lang="ts">
  import CircleAlert from '@lucide/svelte/icons/circle-alert';
  import Button from '@3pino/ui-kit-web/Button.svelte';
  import { errorText } from '../../lib/errors';
  import { native } from '../../lib/native';
  import { confirmText, type Confirm, type SyncFolder } from '../../lib/sync';
  import { sync } from '../../lib/syncState.svelte';
  import { ui } from '../../lib/ui.svelte';

  let { folder }: { folder: SyncFolder } = $props();

  /** The button which was pressed and works. */
  let busy = $state<'apply' | 'revert' | null>(null);

  /** What 「元に戻す」 replaces, said before it does. */
  const REPLACED: Record<Confirm['source'], string> = {
    this: 'このデバイスのファイルは前の内容になります。',
    server: 'このデバイスの内容が、他のデバイスにも反映されます。',
    share: '共有のファイルは前の内容になります。',
  };

  async function run(button: 'apply' | 'revert', task: () => Promise<unknown>) {
    busy = button;
    try {
      await task();
    } catch (e) {
      ui.toast(errorText(e), 'error');
    } finally {
      busy = null;
      await sync.refresh();
    }
  }

  async function apply() {
    const token = folder.confirm?.token;
    if (!token || busy) return;
    // The changes are made by the cycle which follows: the folder's state says so
    await run('apply', () => native.syncApprove(folder.id, token));
  }

  async function revert() {
    const confirm = folder.confirm;
    if (!confirm || busy) return;
    // Bringing back what was deleted takes nothing away; replacing changed files does
    if (confirm.changed > 0) {
      const ok = await ui.confirm({
        title: `変更 ${confirm.changed} 件を元に戻しますか？`,
        body: REPLACED[confirm.source],
        okLabel: '元に戻す',
        danger: true,
      });
      if (!ok || busy) return;
    }
    await run('revert', async () => {
      // Not complete: the folder's state says so until it is
      if (await native.syncRevert(folder.id, confirm.token)) ui.toast('元に戻しました');
    });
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
        <Button variant="ghost" class="apply" busy={busy === 'apply'} disabled={busy !== null} onclick={apply}>反映</Button>
        <Button variant="primary" busy={busy === 'revert'} disabled={busy !== null} onclick={revert}>元に戻す</Button>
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
