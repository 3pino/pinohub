<script lang="ts">
  import { onMount } from 'svelte';
  import { isLinuxDesktop } from '@3pino/app-kit-web/core/platform';
  import Button from '@3pino/ui-kit-web/Button.svelte';
  import Page from '@3pino/ui-kit-web/Page.svelte';
  import Section from '@3pino/ui-kit-web/Section.svelte';
  import SettingRow from '@3pino/ui-kit-web/SettingRow.svelte';
  import Toggle from '@3pino/ui-kit-web/Toggle.svelte';
  import { pcTunLabel, pcTunnelLabel } from '../lib/checks';
  import { errorText } from '../lib/errors';
  import { hub } from '../lib/hub.svelte';
  import { native, type TunnelOptions } from '../lib/native';
  import { ui } from '../lib/ui.svelte';

  // A PC: the tailnet connection pinohub makes itself (no Tailscale app is needed). Saving starts it again.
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
  let working = $state(false);
  // What went wrong last (the toast goes away; this stays until the next try)
  let adminError = $state('');

  // The switch shows what works: on while administrator rights are still to be given (Windows) it shows off
  let tunChecked = $state(false);
  $effect(() => {
    tunChecked = !!draft?.tun && status?.tun !== 'setup';
  });

  // The switch acts at once: it saves, and on Windows asks for the administrator rights (once)
  async function useByOtherApps(on: boolean) {
    if (!draft) return;
    working = true;
    adminError = '';
    draft.tun = on;
    try {
      await native.setTunnelOptions(draft);
      if (on && !isLinuxDesktop()) await native.tunnelSetup();
    } catch (e) {
      adminError = errorText(e);
      ui.toast(adminError, 'error');
    } finally {
      working = false;
      await hub.refresh();
      tunChecked = !!draft?.tun && status?.tun !== 'setup';
    }
  }

  async function stopTailscale() {
    working = true;
    adminError = '';
    try {
      await native.tunnelStopOsTailscale();
      ui.toast('Tailscale を終了しました');
    } catch (e) {
      adminError = errorText(e);
      ui.toast(adminError, 'error');
    } finally {
      working = false;
      void hub.refresh();
    }
  }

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
      <SettingRow name="tailnet" description={status ? pcTunnelLabel(status) : undefined} />
      {#if status?.state === 'conflict'}
        <div class="row">
          <Button variant="primary" disabled={working} onclick={stopTailscale}>Tailscale を終了</Button>
        </div>
      {/if}
      <SettingRow name="他のアプリケーションでも使えるようにする" description={pcTunLabel(status) || undefined}>
        {#snippet control()}
          <Toggle
            label="他のアプリケーションでも使えるようにする"
            disabled={working}
            bind:checked={tunChecked}
            onchange={useByOtherApps}
          />
        {/snippet}
      </SettingRow>
      {#if adminError}
        <p class="small" role="alert"><strong>失敗:</strong> {adminError}</p>
      {/if}
    </Section>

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
        <input class="input" type="password" autocomplete="off" spellcheck="false" placeholder="空ならブラウザでログイン" bind:value={draft.authKey} />
      </label>
      <label class="field">
        <span class="field-label">コントロールサーバー</span>
        <input class="input" type="url" autocomplete="off" placeholder="Tailscale" bind:value={draft.controlUrl} />
      </label>
    </Section>

    <div class="row">
      <span class="grow"></span>
      <Button variant="primary" disabled={saving} onclick={save}>保存</Button>
    </div>
  {/if}
</Page>
