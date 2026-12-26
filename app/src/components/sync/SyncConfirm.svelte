<!--
  A large change which waits: 「反映」 lets it happen, 「元に戻す」 brings back what it would remove or replace, and takes
  off the share the files a change of the share added. Right after a folder was added the two sides only differ, and one
  of the two contents is chosen.
-->
<script lang="ts">
  import CircleAlert from '@lucide/svelte/icons/circle-alert';
  import Button from '@3pino/ui-kit-web/Button.svelte';
  import { errorText } from '../../lib/errors';
  import { native } from '../../lib/native';
  import { confirmText, type Confirm, type SyncFolder } from '../../lib/sync';
  import { sync } from '../../lib/syncState.svelte';
  import { ui } from '../../lib/ui.svelte';
  import SyncFiles from './SyncFiles.svelte';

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

  /** What is asked before 「元に戻す」 replaces or removes files. Bringing back deleted ones takes nothing away: not asked. */
  function question(confirm: Confirm) {
    if (confirm.joining) {
      return {
        title: 'このデバイスの内容にしますか？',
        body: `内容が違うファイル ${confirm.changed} 件が、他のデバイスにも反映されます。`,
        okLabel: 'このデバイスの内容にする',
      };
    }
    const { changed, added } = confirm;
    if (changed === 0 && added === 0) return null;
    return {
      title: changed > 0 ? `変更 ${changed} 件を元に戻しますか？` : '元に戻しますか？',
      body: [
        changed > 0 ? REPLACED[confirm.source] : '',
        added > 0 ? `追加の ${added} 件は、共有から削除します。履歴から戻せます。` : '',
      ].join(''),
      okLabel: '元に戻す',
    };
  }

  async function revert() {
    const confirm = folder.confirm;
    if (!confirm || busy) return;
    const ask = question(confirm);
    if (ask && (!(await ui.confirm({ ...ask, danger: true })) || busy)) return;
    await run('revert', async () => {
      // Not complete: the folder's state says so until it is
      if (await native.syncRevert(folder.id, confirm.token)) {
        ui.toast(confirm.joining ? 'このデバイスの内容にしました' : '元に戻しました');
      }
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
      <!-- The one on the right loses nothing on other devices -->
      <div class="row row-wrap actions">
        {#if folder.confirm.joining}
          <Button variant="ghost" class="replace" busy={busy === 'revert'} disabled={busy !== null} onclick={revert}
            >このデバイスの内容にする</Button
          >
          <Button variant="primary" busy={busy === 'apply'} disabled={busy !== null} onclick={apply}>共有の内容にする</Button>
        {:else}
          <Button variant="ghost" class="replace" busy={busy === 'apply'} disabled={busy !== null} onclick={apply}>反映</Button>
          <Button variant="primary" busy={busy === 'revert'} disabled={busy !== null} onclick={revert}>元に戻す</Button>
        {/if}
      </div>
    </div>
    <!-- Of a change of the share itself the server tells the numbers only -->
    {#if folder.confirm.source !== 'share'}
      {@const token = folder.confirm.token}
      {#key token}
        <SyncFiles load={() => native.syncAffected(folder.id, token)} />
      {/key}
    {/if}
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
    justify-content: flex-end;
    margin-left: auto;
  }
  .actions :global(.btn.replace) {
    color: var(--danger);
  }
</style>
