<script lang="ts">
  import { onMount, type Snippet } from 'svelte';
  import Button from '@3pino/ui-kit-web/Button.svelte';
  import Modal from '@3pino/ui-kit-web/Modal.svelte';
  import { errorText } from '../lib/errors';
  import { hub } from '../lib/hub.svelte';
  import { native, type CompanionApp } from '../lib/native';
  import { ui } from '../lib/ui.svelte';
  import OpenAppButton from './OpenAppButton.svelte';

  // Where a setting comes from, with a button to the app where it is set.
  let { title, app, onclose, children }: { title: string; app: CompanionApp['id']; onclose: () => void; children: Snippet } = $props();

  const companion = $derived(hub.apps.find((a) => a.id === app));
  const name = $derived(app === 'adguard' ? 'AdGuard' : 'AdGuard VPN');

  onMount(() => {
    void hub.refresh();
    return ui.pushLayer(onclose);
  });

  async function open() {
    try {
      await native.runAction(app === 'adguard' ? 'adguard_open' : 'adguard_vpn_open');
    } catch (e) {
      ui.toast(errorText(e), 'error');
    }
  }
</script>

<Modal {title} {onclose}>
  <div class="info small">{@render children()}</div>
  <div class="modal-actions">
    <OpenAppButton icon={companion?.icon} {name} onclick={open} />
    <Button variant="primary" onclick={onclose}>閉じる</Button>
  </div>
</Modal>

<style>
  .info :global(p) {
    margin: 0 0 var(--space-3);
  }
</style>
