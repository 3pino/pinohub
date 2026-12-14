<script lang="ts">
  import Button from '@3pino/ui-kit-web/Button.svelte';
  import Section from '@3pino/ui-kit-web/Section.svelte';
  import { settings } from '../lib/settings.svelte';
  import { ui } from '../lib/ui.svelte';
  import Page from '@3pino/ui-kit-web/Page.svelte';
  import ServerPicker from './ServerPicker.svelte';

  // 3pino Works Server: where messages for the apps and the shared clips come from.
  let { onback }: { onback: () => void } = $props();

  let picker = $state<ServerPicker>();

  // An app handed over the address it used to keep: it is used only after the user says yes.
  async function useOffered() {
    const offered = ui.pendingServer;
    if (!offered || !picker) return;
    if (await picker.use(offered)) ui.pendingServer = null;
  }
</script>

<Page title="サーバー" {onback}>
  {#if ui.pendingServer && ui.pendingServer !== settings.value?.serverUrl}
    <Section title="アプリからの依頼">
      <div class="field">
        <span class="field-label">このアドレスを使いますか</span>
        <span>{ui.pendingServer}</span>
      </div>
      <div class="row">
        <span class="grow"></span>
        <Button onclick={() => (ui.pendingServer = null)}>やめる</Button>
        <Button variant="primary" disabled={settings.saving} onclick={useOffered}>使う</Button>
      </div>
    </Section>
  {/if}
  <ServerPicker bind:this={picker} test />
</Page>
