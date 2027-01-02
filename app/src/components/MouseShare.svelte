<script lang="ts">
  import { onMount } from 'svelte';
  import CircleAlert from '@lucide/svelte/icons/circle-alert';
  import X from '@lucide/svelte/icons/x';
  import { osName } from '@3pino/app-kit-web/core/platform';
  import Button from '@3pino/ui-kit-web/Button.svelte';
  import Section from '@3pino/ui-kit-web/Section.svelte';
  import Select from '@3pino/ui-kit-web/Select.svelte';
  import SettingRow from '@3pino/ui-kit-web/SettingRow.svelte';
  import { SHIZUKU_TEXT } from '../lib/apps';
  import { errorText } from '../lib/errors';
  import {
    isAndroid,
    native,
    type ShareDevice,
    type ShareEdges,
    type ShareSide,
    type ShareSources,
    type ShareState,
  } from '../lib/native';
  import { ui } from '../lib/ui.svelte';

  const SIDES: { side: ShareSide; name: string }[] = [
    { side: 'left', name: '左' },
    { side: 'right', name: '右' },
    { side: 'top', name: '上' },
    { side: 'bottom', name: '下' },
  ];
  const STATES: Record<ShareState, string> = {
    waiting: '相手で「許可」が必要',
    refused: '許可されていません',
    offline: 'オフライン',
    connected: '接続済み',
    shizuku: '相手の Shizuku が停止中',
    screen: '相手の画面がオフ',
  };
  /** How often the state is read while the screen is visible. */
  const READ_MS = 2000;
  /** What the key with the OS's logo is called. */
  const META = osName() === 'windows' ? 'Windows' : 'Meta';

  /** Null until read. */
  let edges = $state<ShareEdges | null>(null);
  let devices = $state<ShareDevice[]>([]);
  let sources = $state<ShareSources | null>(null);
  /** Why the devices could not be listed, empty when they were. */
  let failure = $state('');
  let listing = false;
  let approving = $state(false);

  async function read() {
    if (document.visibilityState !== 'visible') return;
    // A core which does not answer leaves what was shown
    try {
      if (isAndroid) sources = await native.shareSources();
      else edges = await native.shareEdges();
    } catch {
      return;
    }
    // Asked again until it works: after the rights are given, the core takes a while to be connected
    if (failure) void readDevices();
  }

  /** When the screen or a picker is shown, not by time: a core is asked once per node of the tailnet. */
  async function readDevices() {
    if (listing || !edges || document.visibilityState !== 'visible') return;
    listing = true;
    try {
      devices = await native.shareCandidates();
      failure = '';
    } catch (error) {
      failure = errorText(error);
    } finally {
      listing = false;
    }
  }

  async function act(work: () => Promise<unknown>) {
    try {
      await work();
    } catch (error) {
      ui.toast(errorText(error), 'error');
    }
    await read();
  }

  async function approve() {
    approving = true;
    await act(() => native.shareApprove());
    approving = false;
  }

  function choose(side: ShareSide, node: string) {
    const now = edges?.targets.find((t) => t.side === side);
    if (node) void act(() => native.shareAdd(node, side));
    else if (now) void act(() => native.shareRemove(now.node));
  }

  /** The devices to pick from at an edge: the one already there is listed even while it is away. */
  function options(side: ShareSide) {
    const now = edges?.targets.find((t) => t.side === side);
    // An Android device is left by its left and right edges only
    const upright = side === 'top' || side === 'bottom';
    const listed = devices.map((d) =>
      upright && d.os === 'android'
        ? { value: d.id, label: `${d.name}・左右のみ`, disabled: true }
        : { value: d.id, label: d.name, disabled: false },
    );
    if (now && !devices.some((d) => d.id === now.node))
      listed.push({ value: now.node, label: now.name, disabled: false });
    return [{ value: '', label: 'なし' }, ...listed];
  }

  onMount(() => {
    const appear = () => void read().then(readDevices);
    appear();
    const timer = setInterval(() => void read(), READ_MS);
    document.addEventListener('visibilitychange', appear);
    window.addEventListener('focus', appear);
    return () => {
      clearInterval(timer);
      document.removeEventListener('visibilitychange', appear);
      window.removeEventListener('focus', appear);
    };
  });
</script>

{#if edges}
  <Section title="マウスとキーボードの共有">
    {#if edges.error}
      <SettingRow name={edges.error} icon={CircleAlert} class="check-warn" />
    {/if}
    {#if edges.approve}
      <SettingRow name="管理者権限が必要です" icon={CircleAlert} class="check-warn">
        {#snippet control()}
          <Button variant="primary" busy={approving} onclick={approve}>許可</Button>
        {/snippet}
      </SettingRow>
    {:else if failure}
      <SettingRow name={failure} icon={CircleAlert} class="check-warn" />
    {/if}
    {#each SIDES as { side, name } (side)}
      {@const target = edges.targets.find((t) => t.side === side)}
      <SettingRow {name} description={target ? STATES[target.state] : ''}>
        {#snippet control()}
          {#if target?.state === 'refused'}
            <Button onclick={() => choose(side, target.node)}>再依頼</Button>
          {/if}
          <Select
            class="share-device"
            label="{name}のデバイス"
            options={options(side)}
            value={target?.node ?? ''}
            onchange={(node) => choose(side, node)}
            onfocus={() => void readDevices()}
          />
        {/snippet}
      </SettingRow>
    {/each}
    <SettingRow name="手元に戻るキー">
      {#snippet control()}
        <span>{META} + Shift + Esc</span>
      {/snippet}
    </SettingRow>
  </Section>
{:else if sources && (sources.asked.length > 0 || sources.approved.length > 0)}
  <Section title="マウスとキーボードの共有">
    {#each sources.asked as source (source.cert)}
      <SettingRow name={source.name} description="許可の依頼">
        {#snippet control()}
          <Button onclick={() => act(() => native.shareAnswer(source.cert, false))}>許可しない</Button>
          <Button onclick={() => act(() => native.shareAnswer(source.cert, true))}>許可</Button>
        {/snippet}
      </SettingRow>
    {/each}
    {#if sources.approved.length > 0 && sources.shizuku !== 'ready'}
      {@const shizuku = sources.shizuku}
      <SettingRow name={shizuku === 'no_permission' ? 'Shizuku の許可がありません' : SHIZUKU_TEXT[shizuku]}>
        {#snippet control()}
          {#if shizuku !== 'not_installed'}
            <Button onclick={() => act(() => native.runAction('shizuku_open'))}>開く</Button>
          {/if}
        {/snippet}
      </SettingRow>
    {/if}
    {#each sources.approved as source (source.cert)}
      <SettingRow name={source.name} description="操作を許可したデバイス">
        {#snippet control()}
          <Button
            variant="ghost"
            icon={X}
            label="許可を取り消す"
            onclick={() => act(() => native.shareRevoke(source.cert))}
          />
        {/snippet}
      </SettingRow>
    {/each}
  </Section>
{/if}

<style>
  :global(.setting-row .share-device) {
    width: auto;
    min-width: 12em;
  }
</style>
