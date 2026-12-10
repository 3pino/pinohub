<script lang="ts">
  import { onMount } from 'svelte';
  import Button from '@3pino/ui-kit-web/Button.svelte';
  import Modal from '@3pino/ui-kit-web/Modal.svelte';
  import StatusLine from '@3pino/ui-kit-web/StatusLine.svelte';
  import { errorText } from '../lib/errors';
  import { hub } from '../lib/hub.svelte';
  import { native } from '../lib/native';
  import { openExternal } from '../lib/open';
  import { settings } from '../lib/settings.svelte';
  import { ui } from '../lib/ui.svelte';

  // The tailnet login: the device name is only used when the device first joins, so it is asked here.
  // A new name restarts the service; the login link of the new run is opened once it is there.
  let { authUrl, hostname, onclose }: { authUrl: string; hostname: string; onclose: () => void } = $props();

  // svelte-ignore state_referenced_locally
  let name = $state(hostname);
  let waiting = $state(false);

  onMount(() => ui.pushLayer(onclose));

  const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

  async function login() {
    const wanted = name.trim();
    if (wanted === hostname.trim()) {
      await openExternal(authUrl);
      onclose();
      return;
    }
    waiting = true;
    try {
      if (!settings.value) await settings.load();
      if (!settings.value || !(await settings.save({ ...settings.value, hostname: wanted }, { quiet: true }))) return;
      // The restarted core asks for a new login link.
      for (let i = 0; i < 40; i++) {
        await sleep(750);
        const url = (await native.status()).tailscale?.authUrl;
        if (url && url !== authUrl) {
          await openExternal(url);
          onclose();
          return;
        }
      }
      ui.toast('ログインのリンクを取得できませんでした', 'error');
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
    <input class="input" type="text" autocomplete="off" placeholder="pinohub-（機種名）" bind:value={name} disabled={waiting} />
  </label>
  {#if waiting}<StatusLine busy>準備中</StatusLine>{/if}
  <div class="modal-actions">
    <Button onclick={onclose}>キャンセル</Button>
    <Button variant="primary" disabled={waiting} onclick={login}>ログイン</Button>
  </div>
</Modal>
