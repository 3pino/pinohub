<!-- One sync folder: what waits for the user, the devices which have it, its history and settings, and leaving it. -->
<script lang="ts">
  import { onMount } from 'svelte';
  import CircleAlert from '@lucide/svelte/icons/circle-alert';
  import EyeOff from '@lucide/svelte/icons/eye-off';
  import History from '@lucide/svelte/icons/rotate-ccw-clock';
  import Monitor from '@lucide/svelte/icons/monitor';
  import Network from '@lucide/svelte/icons/network';
  import Smartphone from '@lucide/svelte/icons/smartphone';
  import Button from '@3pino/ui-kit-web/Button.svelte';
  import Divider from '@3pino/ui-kit-web/Divider.svelte';
  import Loader from '@3pino/ui-kit-web/Loader.svelte';
  import Page from '@3pino/ui-kit-web/Page.svelte';
  import Section from '@3pino/ui-kit-web/Section.svelte';
  import SegmentedButton from '@3pino/ui-kit-web/SegmentedButton.svelte';
  import SettingRow from '@3pino/ui-kit-web/SettingRow.svelte';
  import Toggle from '@3pino/ui-kit-web/Toggle.svelte';
  import { errorText } from '../../lib/errors';
  import { hub } from '../../lib/hub.svelte';
  import { isAndroid, native } from '../../lib/native';
  import {
    ago,
    deviceState,
    lastSyncText,
    missingNames,
    outdatedTexts,
    rowStatus,
    startsAgain,
    stateText,
    stopped,
    working,
    type Device,
    type Excluded,
    type SyncFolder,
  } from '../../lib/sync';
  import { sync } from '../../lib/syncState.svelte';
  import { ui } from '../../lib/ui.svelte';
  import SyncConfirm from './SyncConfirm.svelte';

  let { folder }: { folder: SyncFolder } = $props();

  const removing = $derived(folder.removing);
  /** What runs now and is to be waited for. */
  const running = $derived(working(folder.state) || folder.state === 'removing' ? stateText(folder.state) : null);
  /** What keeps the folder from being as it should be. */
  const trouble = $derived(
    stopped(folder.state) || folder.state === 'offline' || folder.state === 'no_server'
      ? stateText(folder.state, folder.appSettings)
      : null,
  );
  const outdated = $derived(outdatedTexts(folder.outdated));

  const devices = $derived(
    (folder.appSettings
      ? sync.server?.appSettings?.folder
      : sync.server?.folders.find((f) => f.id === folder.id)
    )?.devices ?? [],
  );
  const me = $derived(devices.find((d) => d.id === sync.server?.me));
  const others = $derived(devices.filter((d) => d.id !== sync.server?.me));
  const status = $derived(rowStatus(folder));

  const deviceIcon = (device: Device | undefined) => (device?.mobile ? Smartphone : Monitor);
  const lastSeen = (device: Device) =>
    device.status === 'latest' || device.syncedMs === undefined ? undefined : ago(device.syncedMs);

  let busy = $state(false);

  /** What is not synchronised; null: not counted. */
  let excluded = $state<Excluded | null>(null);
  const missing = $derived(excluded ? missingNames(excluded.names, hub.tailnetNames) : []);
  onMount(() => {
    if (folder.appSettings) return;
    void native
      .syncExcluded(folder.id)
      .then((found) => (excluded = found))
      .catch(() => {});
  });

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

  async function leave() {
    const ok = await ui.confirm({
      title: 'このデバイスで解除しますか？',
      body: 'ファイルは残ります。',
      okLabel: '解除',
      danger: true,
    });
    if (ok) await act(() => native.syncRemove(folder.id), '解除しました');
  }

  async function removeAll() {
    const ok = await ui.confirm({
      title: '全デバイスで解除しますか？',
      body: 'すべてのデバイスと共有のファイルは残ります。',
      okLabel: '解除',
      danger: true,
    });
    if (ok) await act(() => native.syncRemoveAll(folder.id), '解除しました');
  }
</script>

<Page title={folder.name} onback={() => ui.closeSyncPage()}>
  {#if folder.confirm}
    <section class="setting-section">
      <SyncConfirm {folder} />
    </section>
  {/if}

  <Section title="デバイス">
    <SettingRow
      name={me?.name ?? 'このデバイス'}
      description={me ? `このデバイス　${folder.root}` : folder.root}
      icon={deviceIcon(me)}
      class="selectable"
    >
      {#snippet control()}
        <span class="state {status.tone}">{status.text}</span>
        {#if !folder.appSettings}
          <Button onclick={() => act(() => native.syncOpen(folder.id))}>開く</Button>
        {/if}
      {/snippet}
    </SettingRow>
    {#each others as device (device.id)}
      {@const state = deviceState(device)}
      <SettingRow name={device.name} description={lastSeen(device)} icon={deviceIcon(device)}>
        {#snippet control()}
          <span class="state {state.tone}">{state.text}</span>
        {/snippet}
      </SettingRow>
    {/each}
  </Section>

  <section class="setting-section">
    <Divider class="setting-section-divider" />
    {#if trouble}
      <SettingRow
        name={trouble}
        icon={CircleAlert}
        class="check-warn"
        onclick={folder.state === 'no_access' ? () => ui.showPermissions() : undefined}
      >
        {#snippet control()}
          {#if startsAgain(folder)}
            <Button variant="primary" onclick={() => ui.openSyncPage({ name: 'appSettings' })}>開始</Button>
          {/if}
        {/snippet}
      </SettingRow>
    {/if}
    {#each outdated as text (text)}
      <SettingRow name={text} icon={CircleAlert} class="check-warn" />
    {/each}
    <!-- Not on Android: the 10 minutes are a PC's interval -->
    {#if folder.watchFailed && !isAndroid}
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
    {#if folder.problems > 0}
      <SettingRow
        name="同期できないファイル {folder.problems} 件"
        icon={CircleAlert}
        class="check-warn"
        onclick={() => ui.openSyncPage({ name: 'problems', id: folder.id })}
      />
    {/if}
    <SettingRow name="履歴" icon={History} onclick={() => ui.openSyncPage({ name: 'history', id: folder.id })} />
    <!-- What 「アプリの設定」 synchronises is fixed, and it is in no folder of the share -->
    {#if !folder.appSettings}
      <SettingRow
        name="対象外"
        description={missing.length > 0 ? `tailnet に無いデバイス名: ${missing.join(', ')}` : undefined}
        icon={EyeOff}
        class={missing.length > 0 ? 'check-warn' : undefined}
        onclick={() => ui.openSyncPage({ name: 'exclude', id: folder.id, adding: false })}
      >
        {#snippet control()}
          {#if excluded !== null}
            <span class="muted">{excluded.files.toLocaleString()} 件</span>
          {/if}
        {/snippet}
      </SettingRow>
      <SettingRow name="共有" description="public/{folder.path}" icon={Network} class="selectable" />
    {/if}
    <SettingRow name="競合したとき" description="全デバイス共通">
      {#snippet control()}
        {#if folder.policy === null}
          <span class="policy-loading"><Loader label="確認中" /></span>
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
  </section>

  <Section title="このデバイス">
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
    <SettingRow name={running ?? lastSyncText(folder.lastSyncedMs)}>
      {#snippet control()}
        <Button
          busy={folder.state === 'syncing'}
          disabled={folder.paused || removing}
          onclick={() => act(() => native.syncNow(folder.id))}>今すぐ同期</Button
        >
      {/snippet}
    </SettingRow>
    {#if !folder.appSettings}
      <div class="leaving">
        <Button variant="ghost" class="leave" disabled={busy || removing} onclick={leave}>このデバイスで解除</Button>
        <Button variant="ghost" class="leave" disabled={busy || removing} onclick={removeAll}>全デバイスで解除</Button>
      </div>
    {/if}
  </Section>
</Page>

<style>
  /* 選ぶまでの間も、切り替えのボタンと同じ高さ。loader は開いた直後から出す（200ms の遅れは使わない） */
  .policy-loading {
    display: flex;
    align-items: center;
    min-height: calc(32px + 2 * var(--space-2));
    --loader-delay: 0ms;
  }
  .muted {
    color: var(--text-muted);
    font-size: var(--fs-sm);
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
  .leaving {
    display: flex;
    flex-wrap: wrap;
    gap: var(--space-4);
  }
  :global(.btn.leave) {
    color: var(--danger);
  }
</style>
