<script lang="ts">
  import { onMount } from 'svelte';
  import Button from '@3pino/ui-kit-web/Button.svelte';
  import Page from '@3pino/ui-kit-web/Page.svelte';
  import Section from '@3pino/ui-kit-web/Section.svelte';
  import SettingRow from '@3pino/ui-kit-web/SettingRow.svelte';
  import Toggle from '@3pino/ui-kit-web/Toggle.svelte';
  import { pcTunnelLabel } from '../lib/checks';
  import { errorText } from '../lib/errors';
  import { hub } from '../lib/hub.svelte';
  import { native, type TunnelOptions } from '../lib/native';
  import { ui } from '../lib/ui.svelte';

  // A PC: the tailnet core pinohub runs (no Tailscale of its own is needed). Saving starts the core again.
  let { onback }: { onback: () => void } = $props();

  let draft = $state<TunnelOptions | null>(null);
  let saving = $state(false);

  onMount(async () => {
    try {
      draft = await native.tunnelOptions();
    } catch (e) {
      ui.toast(errorText(e), 'error');
    }
  });

  const status = $derived(hub.pcTunnel);

  async function save() {
    if (!draft) return;
    saving = true;
    try {
      await native.setTunnelOptions(draft);
      ui.toast('保存しました');
    } catch (e) {
      ui.toast(errorText(e), 'error');
    } finally {
      saving = false;
      void hub.refresh();
    }
  }
</script>

<Page title="tailnet" {onback}>
  {#if draft}
    <Section title="接続">
      <SettingRow name="tailnet に接続する" description={status ? pcTunnelLabel(status) : undefined}>
        {#snippet control()}
          <Toggle label="tailnet に接続する" bind:checked={draft!.enabled} />
        {/snippet}
      </SettingRow>
      <p class="small muted">
        Pinohub が、この PC の tailnet への接続を引き受けます。Tailscale を別にインストールしなくても、サーバーに接続できます。
        オフにすると、この PC のネットワーク（Tailscale がインストールしてあれば、その tailnet）を使います。
      </p>
    </Section>

    {#if draft.enabled}
      <Section title="このデバイス">
        <label class="field">
          <span class="field-label">名前</span>
          <input
            class="input"
            type="text"
            autocomplete="off"
            placeholder={status?.hostname || 'pinohub-（この PC の名前）'}
            bind:value={draft.hostname}
          />
        </label>
        <label class="field">
          <span class="field-label">認証キー</span>
          <input class="input" type="password" autocomplete="off" spellcheck="false" placeholder="空ならブラウザーでログイン" bind:value={draft.authKey} />
        </label>
        <label class="field">
          <span class="field-label">コントロールサーバー</span>
          <input class="input" type="url" autocomplete="off" placeholder="Tailscale" bind:value={draft.controlUrl} />
        </label>
      </Section>
    {/if}

    <div class="row">
      <span class="grow"></span>
      <Button variant="primary" disabled={saving} onclick={save}>保存</Button>
    </div>
  {/if}
</Page>
