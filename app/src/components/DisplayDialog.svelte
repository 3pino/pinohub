<script lang="ts">
  import { onMount } from 'svelte';
  import CircleAlert from '@lucide/svelte/icons/circle-alert';
  import Button from '@3pino/ui-kit-web/Button.svelte';
  import Modal from '@3pino/ui-kit-web/Modal.svelte';
  import SegmentedButton from '@3pino/ui-kit-web/SegmentedButton.svelte';
  import SettingRow from '@3pino/ui-kit-web/SettingRow.svelte';
  import StatusLine from '@3pino/ui-kit-web/StatusLine.svelte';
  import { errorText } from '../lib/errors';
  import { native, type DisplayStatus } from '../lib/native';
  import { ui } from '../lib/ui.svelte';
  import ProgressBar from './ProgressBar.svelte';

  // Makes a device on USB the extra screen of another (development/display.md). A PC does it itself; an Android device asks
  // the PC over the line the PC offered. The choices are read when it starts, so they are fixed while it goes.
  let { onclose }: { onclose: () => void } = $props();

  const SCALES = [
    { value: '100', label: '100%' },
    { value: '75', label: '75%' },
    { value: '50', label: '50%' },
  ];
  const RATES = [
    { value: '120', label: '120 Hz' },
    { value: '60', label: '60 Hz' },
  ];
  let scale = $state('100');
  // There is no choice when the device's screen does not show 120 Hz
  let fast = $state(true);
  let rate = $state('120');
  // What the user chose; none until then, and the PC takes the fastest the device shows
  let hz: number | undefined;

  let status = $state<DisplayStatus | null>(null);
  // 接続 was pressed here and the answer has not come yet
  let starting = $state(false);
  // 接続 was pressed here: an error of an earlier use is not this one's
  let asked = $state(false);
  let problem = $state('');
  let shown = $state(0);

  const phase = $derived(status?.state ?? 'off');
  const busy = $derived(starting || phase === 'preparing');
  const running = $derived(phase === 'running');
  const failure = $derived(problem || (asked && !busy && phase === 'error' ? (status?.message ?? '') : ''));

  async function read() {
    try {
      status = await native.displayStatus();
      if (status.state !== 'off') starting = false;
    } catch {
      // The next read tries again
    }
  }

  async function readOptions() {
    try {
      const options = await native.displayOptions();
      scale = String(options.scale);
      fast = options.fast;
      hz = options.hz;
      rate = String(hz ?? 120);
    } catch (e) {
      ui.toast(errorText(e), 'error');
    }
  }

  async function connect() {
    problem = '';
    asked = true;
    starting = true;
    // An answer that never comes is not waited for forever
    setTimeout(() => (starting = false), 5000);
    try {
      await native.displayStart({ scale: Number(scale), hz });
    } catch (e) {
      problem = errorText(e);
      starting = false;
      return;
    }
    await read();
  }

  // The pen's permission, given once: it can be asked for while the screen is in use too
  let permitting = $state(false);
  async function permitPen() {
    permitting = true;
    try {
      await native.displayPenPermit();
    } catch (e) {
      ui.toast(errorText(e), 'error');
    } finally {
      await read();
      permitting = false;
    }
  }

  // Also while it connects: it stops what is going
  async function cancel() {
    if (busy) {
      try {
        await native.displayStop();
      } catch {
        // Closing is what the user asked for
      }
    }
    onclose();
  }

  async function disconnect() {
    try {
      await native.displayStop();
    } catch (e) {
      ui.toast(errorText(e), 'error');
    }
    onclose();
  }

  // The device is the extra screen now: the dialog has nothing more to say
  $effect(() => {
    if (asked && running) onclose();
  });

  // The bar moves toward how far it has come, and creeps a little between the steps
  $effect(() => {
    if (!busy) {
      shown = 0;
      return;
    }
    const timer = setInterval(() => {
      const target = Math.min(status?.progress ?? 0, 100);
      if (shown < target) shown = Math.min(target, shown + Math.max(1, (target - shown) * 0.25));
      else if (shown < Math.min(target + 6, 97)) shown += 0.3;
    }, 200);
    return () => clearInterval(timer);
  });

  onMount(() => {
    void read();
    void readOptions();
    const timer = setInterval(() => void read(), 500);
    const layer = ui.pushLayer(() => void cancel());
    return () => {
      clearInterval(timer);
      layer();
    };
  });
</script>

<Modal title="拡張画面" onclose={() => void cancel()}>
  <div class="body">
    <div class="options" class:locked={busy || running} inert={busy || running}>
      <div>
        <span class="field-label">解像度</span>
        <SegmentedButton label="拡張画面の解像度" options={SCALES} bind:value={scale} />
      </div>
      {#if fast}
        <div>
          <span class="field-label">リフレッシュレート</span>
          <SegmentedButton
            label="拡張画面のリフレッシュレート"
            options={RATES}
            bind:value={rate}
            onchange={(value) => (hz = Number(value))}
          />
        </div>
      {/if}
    </div>
    {#if status?.penPermit}
      <SettingRow name="管理者権限が必要" description="ペンの筆圧と傾きを使えません" icon={CircleAlert} class="check-warn">
        {#snippet control()}
          <Button busy={permitting} onclick={permitPen}>許可</Button>
        {/snippet}
      </SettingRow>
    {/if}
    {#if busy}
      <div class="progress">
        <StatusLine busy>{phase === 'preparing' ? status?.message : '準備中'}</StatusLine>
        <ProgressBar percent={shown} label="拡張画面の準備" />
      </div>
    {:else if running}
      <StatusLine kind="ok">動作中</StatusLine>
    {:else if failure}
      <StatusLine kind="error">{failure}</StatusLine>
    {/if}
    <div class="modal-actions">
      {#if running}
        <Button onclick={onclose}>閉じる</Button>
        <Button variant="danger" onclick={disconnect}>切断</Button>
      {:else}
        <Button onclick={() => void cancel()}>キャンセル</Button>
        <Button variant="primary" disabled={busy} onclick={connect}>接続</Button>
      {/if}
    </div>
  </div>
</Modal>

<style>
  /* Each part is apart from the one above; the buttons a little more */
  .body {
    display: flex;
    flex-direction: column;
    gap: var(--space-7);
  }
  .options {
    display: flex;
    flex-direction: column;
    gap: var(--space-6);
  }
  .progress {
    display: flex;
    flex-direction: column;
    gap: var(--space-4);
  }
  .locked {
    opacity: 0.5;
  }
  .modal-actions {
    margin-top: var(--space-4);
  }
</style>
