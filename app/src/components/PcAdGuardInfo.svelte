<script lang="ts">
  import { onMount } from 'svelte';
  import { isLinuxDesktop } from '@3pino/app-kit-web/core/platform';
  import Button from '@3pino/ui-kit-web/Button.svelte';
  import Modal from '@3pino/ui-kit-web/Modal.svelte';
  import { ui } from '../lib/ui.svelte';

  // Pinohub changes nothing in AdGuard on a PC: the user does, so the names here are the ones AdGuard's own screens
  // and commands use. README.md says the same.
  let { onclose }: { onclose: () => void } = $props();

  const linux = isLinuxDesktop();

  onMount(() => ui.pushLayer(onclose));
</script>

<Modal title="AdGuard・AdGuard VPN との併用" {onclose}>
  <div class="guide small">
    {#if linux}
      <h3 class="block-title">AdGuard</h3>
      <p>
        手動プロキシモード <code class="selectable">proxy_mode: manual</code> で使う
        <span class="muted">初期値です。自動プロキシモードでは、tailnet に接続できないことがあります</span>
      </p>
      <h3 class="block-title">AdGuard VPN</h3>
      <p>
        SOCKS5モードで使う場合のみ、<code class="selectable">100.64.0.0/10</code> を対象外にする
        <span class="muted">対象外にしない場合、SOCKS5 を指定したアプリが tailnet に接続できないことがあります</span>
      </p>
    {:else}
      <h3 class="block-title">AdGuard</h3>
      <p>
        「設定」→「本アプリの設定」→「詳細設定」→「localhostをフィルタリングする」をオフ
        <span class="muted">オンの場合、Pinohub が「接続済み」になりません</span>
      </p>
      <h3 class="block-title">AdGuard VPN</h3>
      <p>
        「設定」→「本アプリの設定」→「キルスイッチ」をオフ
        <span class="muted">オンの場合、tailnet に接続できないことがあります</span>
      </p>
      <p>
        「設定」→「本アプリの設定」→「詳細設定」→「Wintunを使用する」をオフ
        <span class="muted">オンの場合、他の VPN と競合することがあります</span>
      </p>
    {/if}
  </div>
  <div class="modal-actions">
    <Button variant="primary" onclick={onclose}>閉じる</Button>
  </div>
</Modal>

<style>
  .guide h3 {
    margin: 0 0 var(--space-2);
  }
  .guide p {
    margin: 0 0 var(--space-5);
  }
  .guide span {
    display: block;
  }
</style>
