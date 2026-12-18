<script lang="ts">
  import { onMount } from 'svelte';
  import Info from '@lucide/svelte/icons/info';
  import { isLinuxDesktop } from '@3pino/app-kit-web/core/platform';
  import Button from '@3pino/ui-kit-web/Button.svelte';
  import IconButton from '@3pino/ui-kit-web/IconButton.svelte';
  import Modal from '@3pino/ui-kit-web/Modal.svelte';
  import Toggle from '@3pino/ui-kit-web/Toggle.svelte';
  import { pcTunLabel } from '../lib/checks';
  import { errorText } from '../lib/errors';
  import { hub } from '../lib/hub.svelte';
  import { native } from '../lib/native';
  import { ui } from '../lib/ui.svelte';

  // A PC: the switch that lets other applications (ssh, file sharing) reach the tailnet. It acts at once: it saves, and on
  // Windows asks for the administrator rights (once). Used in the settings and in the first-run setup.
  let { name = '他のアプリケーションでも使えるようにする' }: { name?: string } = $props();

  // What is saved (not kept with the other options of the screen: they are saved by their own button)
  let tun = $state<boolean | null>(null);
  const status = $derived(hub.pcTunnel);

  onMount(async () => {
    try {
      tun = (await native.tunnelOptions()).tun;
    } catch (e) {
      ui.toast(errorText(e), 'error');
    }
  });

  // The switch shows what works (off while administrator rights are still to be given on Windows). While it is
  // being applied it stays where the user put it and says so; it follows the status again afterwards.
  let checked = $state(false);
  let applying = $state(false);
  let error = $state('');
  let info = $state(false);
  const description = $derived(applying ? '設定中' : pcTunLabel(status));
  $effect(() => {
    const on = !!tun && status?.tun !== 'setup';
    if (!applying) checked = on;
  });

  async function change(on: boolean) {
    applying = true;
    error = '';
    try {
      await native.setTunnelOptions({ ...(await native.tunnelOptions()), tun: on });
      tun = on;
      if (on && !isLinuxDesktop()) await native.tunnelSetup();
    } catch (e) {
      error = errorText(e);
      ui.toast(error, 'error');
    } finally {
      await hub.refresh();
      applying = false;
    }
  }
</script>

<div class="setting-row">
  <div class="setting-row-info">
    <div class="setting-row-name">
      <span class="name-with-info">{name}<IconButton class="name-info" label="説明" icon={Info} iconSize={14} onclick={() => (info = true)} /></span>
    </div>
    {#if description}<div class="setting-row-description">{description}</div>{/if}
  </div>
  <div class="setting-row-control">
    <Toggle label={name} disabled={applying || tun === null} bind:checked onchange={change} />
  </div>
</div>
{#if error}
  <p class="small" role="alert"><strong>失敗:</strong> {error}</p>
{/if}

{#if info}
  <Modal title={name} onclose={() => (info = false)}>
    <p class="small">SSHやファイル共有（SMB）など、Pinohub 以外のアプリケーションも、tailnet のデバイスに接続できます。</p>
    <div class="modal-actions">
      <Button variant="primary" onclick={() => (info = false)}>閉じる</Button>
    </div>
  </Modal>
{/if}
