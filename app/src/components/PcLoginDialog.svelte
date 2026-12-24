<script lang="ts">
  import { onDestroy } from 'svelte';
  import { isLinuxDesktop } from '@3pino/app-kit-web/core/platform';
  import Button from '@3pino/ui-kit-web/Button.svelte';
  import Modal from '@3pino/ui-kit-web/Modal.svelte';
  import StatusLine from '@3pino/ui-kit-web/StatusLine.svelte';
  import { errorText } from '../lib/errors';
  import { hub } from '../lib/hub.svelte';
  import { native } from '../lib/native';
  import { openExternal } from '../lib/open';
  import { ui } from '../lib/ui.svelte';

  // A PC's tailnet login. The device name is asked here: it is the name the PC gets when it first joins. A new name
  // makes the connection start again; the login link of the new run is opened once it is there.
  let { authUrl, hostname, onclose }: { authUrl: string; hostname: string; onclose: () => void } = $props();

  // svelte-ignore state_referenced_locally
  let name = $state(hostname);
  let waiting = $state(false);
  let closed = false;
  onDestroy(() => (closed = true));

  const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

  async function login() {
    const wanted = name.trim();
    if (!wanted || wanted === hostname.trim()) {
      await openExternal(authUrl);
      onclose();
      return;
    }
    waiting = true;
    try {
      const elevated = hub.pcTunnel?.tun === 'on' || hub.pcTunnel?.tun === 'outdated';
      await native.setTunnelOptions({ ...(await native.tunnelOptions()), hostname: wanted });
      // Windows: the name is part of the administrator's setup. Before the rights are given, the first-run setup and
      // the home screen ask for them.
      if (elevated && !isLinuxDesktop()) await native.tunnelSetup();
      // Wait for the connection with the saved name, even if the core reuses the login URL.
      for (let i = 0; i < 40 && !closed; i++) {
        await sleep(750);
        const t = await native.tunnelStatus();
        if (closed || t.hostname !== wanted) continue;
        if (t.state === 'running') {
          onclose();
          return;
        }
        if (t.state === 'login' && t.authUrl) {
          await openExternal(t.authUrl);
          onclose();
          return;
        }
      }
      if (!closed) ui.toast('ログインのリンクを取得できませんでした', 'error');
    } catch (e) {
      ui.toast(errorText(e), 'error');
    } finally {
      waiting = false;
      void hub.refresh();
    }
  }
</script>

<Modal title="tailnet にログイン" {onclose}>
  <label class="field">
    <span class="field-label">このデバイスの名前</span>
    <input class="input" type="text" autocomplete="off" placeholder="pinohub-（この PC の名前）" bind:value={name} disabled={waiting} />
  </label>
  {#if waiting}<StatusLine busy>準備中</StatusLine>{/if}
  <div class="modal-actions">
    <Button disabled={waiting} onclick={onclose}>キャンセル</Button>
    <Button variant="primary" disabled={waiting} onclick={login}>ログイン</Button>
  </div>
</Modal>
