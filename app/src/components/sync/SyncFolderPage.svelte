<!-- One sync folder: what waits for the user, its history, its settings and leaving it. -->
<script lang="ts">
  import CircleAlert from '@lucide/svelte/icons/circle-alert';
  import Folder from '@lucide/svelte/icons/folder';
  import History from '@lucide/svelte/icons/rotate-ccw-clock';
  import Button from '@3pino/ui-kit-web/Button.svelte';
  import Divider from '@3pino/ui-kit-web/Divider.svelte';
  import Page from '@3pino/ui-kit-web/Page.svelte';
  import SegmentedButton from '@3pino/ui-kit-web/SegmentedButton.svelte';
  import SettingRow from '@3pino/ui-kit-web/SettingRow.svelte';
  import Toggle from '@3pino/ui-kit-web/Toggle.svelte';
  import { errorText } from '../../lib/errors';
  import { native } from '../../lib/native';
  import { lastSyncText, stateText, stopped, type SyncFolder } from '../../lib/sync';
  import { sync } from '../../lib/syncState.svelte';
  import { ui } from '../../lib/ui.svelte';
  import SyncConfirm from './SyncConfirm.svelte';

  let { folder }: { folder: SyncFolder } = $props();

  const removing = $derived(folder.removing);
  /** What runs now and is to be waited for. */
  const working = $derived(
    folder.state === 'pausing' || folder.state === 'reverting' || folder.state === 'removing'
      ? stateText(folder.state)
      : null,
  );
  /** What keeps the folder from being as it should be. */
  const trouble = $derived(
    stopped(folder.state) || folder.state === 'offline' || folder.state === 'no_server'
      ? stateText(folder.state)
      : folder.stale
        ? '1 日以上未同期'
        : null,
  );

  let busy = $state(false);

  async function act(task: () => Promise<unknown>, done?: string) {
    busy = true;
    try {
      await task();
      if (done) ui.toast(done);
    } catch (e) {
      ui.toast(errorText(e), 'error');
    } finally {
      busy = false;
      await sync.refresh();
    }
  }

  async function remove() {
    const ok = await ui.confirm({
      title: '同期を解除しますか？',
      body: 'このデバイスと共有のファイルは残ります。',
      okLabel: '解除',
      danger: true,
    });
    if (ok) await act(() => native.syncRemove(folder.id), '同期を解除しました');
  }
</script>

<Page title={folder.name} onback={() => ui.closeSyncPage()}>
  {#if folder.confirm}
    <section class="setting-section">
      <SyncConfirm {folder} />
    </section>
  {/if}

  <section class="setting-section">
    <Divider class="setting-section-divider" />
    {#if trouble}
      <SettingRow name={trouble} icon={CircleAlert} class="check-warn" />
    {/if}
    {#if folder.watchFailed}
      <SettingRow name="変更の送信に最大 10 分" icon={CircleAlert} class="check-warn" />
    {/if}
    {#if folder.conflicts > 0}
      <SettingRow
        name="競合 {folder.conflicts} 件"
        icon={CircleAlert}
        class="check-warn"
        onclick={() => ui.openSyncPage({ name: 'conflicts', id: folder.id })}
      />
    {/if}
    <SettingRow name="履歴" icon={History} onclick={() => ui.openSyncPage({ name: 'history', id: folder.id })} />
    <SettingRow name={folder.root} description="共有 public/{folder.path}" icon={Folder} class="selectable">
      {#snippet control()}
        <Button onclick={() => act(() => native.syncOpen(folder.id))}>開く</Button>
      {/snippet}
    </SettingRow>
  </section>

  <section class="setting-section">
    <Divider class="setting-section-divider" />
    <SettingRow name="同期">
      {#snippet control()}
        <Toggle
          label="同期"
          checked={!folder.paused}
          disabled={busy || removing}
          onchange={(on) => act(() => native.syncSetPaused(folder.id, !on))}
        />
      {/snippet}
    </SettingRow>
    <SettingRow name={working ?? lastSyncText(folder.lastSyncedMs)}>
      {#snippet control()}
        <Button
          busy={folder.state === 'syncing'}
          disabled={folder.paused || removing}
          onclick={() => act(() => native.syncNow(folder.id))}>今すぐ同期</Button
        >
      {/snippet}
    </SettingRow>
    <SettingRow name="競合したとき" description="全デバイス共通">
      {#snippet control()}
        {#if folder.policy === null}
          <span class="muted">確認中</span>
        {:else}
          <SegmentedButton
            label="競合したとき"
            options={[
              { value: 'manual', label: '手動で選択' },
              { value: 'latest', label: '最新を採用' },
            ]}
            value={folder.policy}
            onchange={(policy) => act(() => native.syncSetPolicy(folder.id, policy))}
          />
        {/if}
      {/snippet}
    </SettingRow>
    {#if folder.excludes.length > 0}
      <SettingRow name="除外" description={folder.excludes.join('、')} class="selectable" />
    {/if}
    <SettingRow
      name="同期できないファイル"
      onclick={folder.problems > 0 ? () => ui.openSyncPage({ name: 'problems', id: folder.id }) : undefined}
    >
      {#snippet control()}
        <span class="muted">{folder.problems} 件</span>
      {/snippet}
    </SettingRow>
  </section>

  <section class="setting-section">
    <Divider class="setting-section-divider" />
    <div>
      <Button variant="ghost" class="leave" disabled={busy || removing} onclick={remove}>同期を解除</Button>
    </div>
  </section>
</Page>

<style>
  .muted {
    color: var(--text-muted);
    font-size: var(--fs-sm);
  }
  :global(.btn.leave) {
    color: var(--danger);
  }
</style>
