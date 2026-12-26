<script lang="ts">
  import CircleAlert from '@lucide/svelte/icons/circle-alert';
  import CircleCheck from '@lucide/svelte/icons/circle-check';
  import Info from '@lucide/svelte/icons/info';
  import Button from '@3pino/ui-kit-web/Button.svelte';
  import IconButton from '@3pino/ui-kit-web/IconButton.svelte';
  import Modal from '@3pino/ui-kit-web/Modal.svelte';
  import SettingRow from '@3pino/ui-kit-web/SettingRow.svelte';
  import { pcTunnelLabel, pcTunProblem } from '../lib/checks';
  import { errorText } from '../lib/errors';
  import { hub } from '../lib/hub.svelte';
  import { native } from '../lib/native';
  import { ui } from '../lib/ui.svelte';

  // A PC: whether other applications (ssh, file sharing) reach the tailnet. On Windows that takes administrator rights
  // once, asked only by the button here. On the home screen and in the settings the row is there only while something
  // is to be done or they cannot. That follows `tun` alone, not the connection's state, so the row does not come and
  // go while the core starts or reconnects. The first-run setup shows it in every state (`always`): its step's result.
  let { always = false }: { always?: boolean } = $props();

  const name = '他のアプリケーション';
  const status = $derived(hub.pcTunnel);
  const problem = $derived(pcTunProblem(status));
  const connected = $derived(status?.tun === 'on' && status.state === 'running');

  let applying = $state(false);
  let error = $state('');
  let info = $state(false);

  async function approve() {
    applying = true;
    error = '';
    try {
      await native.tunnelSetup();
    } catch (e) {
      error = errorText(e);
      ui.toast(error, 'error');
    } finally {
      await hub.refresh();
      applying = false;
    }
  }
</script>

{#if problem}
  <!-- The error color only while the rights are still to be given here: what no button changes stays a warning -->
  <SettingRow
    name={problem.name}
    description={applying ? '設定中' : problem.detail || undefined}
    icon={CircleAlert}
    class={problem.approve ? 'check-bad' : 'check-warn'}
  >
    {#snippet control()}
      {#if problem.approve}
        <Button variant="primary" disabled={applying} onclick={approve}>許可</Button>
      {/if}
    {/snippet}
  </SettingRow>
  {#if error && problem.approve}
    <p class="small" role="alert"><strong>失敗:</strong> {error}</p>
  {/if}
{:else if always && status}
  <div class="setting-row" class:check-ok={connected}>
    {#if connected}<CircleCheck size={20} class="setting-row-icon" />{/if}
    <div class="setting-row-info">
      <div class="setting-row-name">
        <span class="name-with-info">{name}<IconButton class="name-info" label="説明" icon={Info} iconSize={14} onclick={() => (info = true)} /></span>
      </div>
      <div class="setting-row-description">{connected ? '接続可能' : pcTunnelLabel(status)}</div>
    </div>
  </div>
{/if}

{#if info}
  <Modal title={name} onclose={() => (info = false)}>
    <p class="small">この PC のアプリと tailnet のデバイスは、双方向に接続できます。</p>
    <div class="modal-actions">
      <Button variant="primary" onclick={() => (info = false)}>閉じる</Button>
    </div>
  </Modal>
{/if}
