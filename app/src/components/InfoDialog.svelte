<script lang="ts">
  import { onMount, type Snippet } from 'svelte';
  import ExternalLink from '@lucide/svelte/icons/external-link';
  import Button from '@3pino/ui-kit-web/Button.svelte';
  import Modal from '@3pino/ui-kit-web/Modal.svelte';
  import { errorText } from '../lib/errors';
  import { native } from '../lib/native';
  import { ui } from '../lib/ui.svelte';

  // Where a setting comes from, with buttons to the apps where it is set.
  let { title, onclose, children }: { title: string; onclose: () => void; children: Snippet } = $props();

  onMount(() => ui.pushLayer(onclose));

  async function open(action: 'adguard_open' | 'adguard_vpn_open') {
    try {
      await native.runAction(action);
    } catch (e) {
      ui.toast(errorText(e), 'error');
    }
  }
</script>

<Modal {title} {onclose}>
  <div class="info small">{@render children()}</div>
  <div class="modal-actions row-wrap">
    <Button icon={ExternalLink} onclick={() => open('adguard_open')}>AdGuard を開く</Button>
    <Button icon={ExternalLink} onclick={() => open('adguard_vpn_open')}>AdGuard VPN を開く</Button>
    <Button variant="primary" onclick={onclose}>閉じる</Button>
  </div>
</Modal>

<style>
  .info :global(p) {
    margin: 0 0 var(--space-3);
  }
</style>
