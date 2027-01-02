<script lang="ts">
  import { onMount } from 'svelte';
  import Info from '@lucide/svelte/icons/info';
  import { isLinuxDesktop } from '@3pino/app-kit-web/core/platform';
  import Button from '@3pino/ui-kit-web/Button.svelte';
  import IconButton from '@3pino/ui-kit-web/IconButton.svelte';
  import Page from '@3pino/ui-kit-web/Page.svelte';
  import Section from '@3pino/ui-kit-web/Section.svelte';
  import { pcTunnelLabel } from '../lib/checks';
  import { errorText } from '../lib/errors';
  import { hub } from '../lib/hub.svelte';
  import { native, type TunnelOptions } from '../lib/native';
  import { onPcSettingsChanged } from '../lib/pcSettings';
  import { ui } from '../lib/ui.svelte';
  import PcAdGuardInfo from './PcAdGuardInfo.svelte';
  import PcOtherApps from './PcOtherApps.svelte';

  let { onback }: { onback: () => void } = $props();

  let draft = $state<TunnelOptions | null>(null);
  let saving = $state(false);
  let info = $state(false);

  // What the fields were filled with: they are filled again when the saved options differ (settings.jsonc was
  // edited); a change of something else leaves what is typed
  let filled = '';
  async function load() {
    try {
      const options = await native.tunnelOptions();
      if (JSON.stringify(options) === filled) return;
      filled = JSON.stringify(options);
      draft = options;
    } catch (e) {
      ui.toast(errorText(e), 'error');
    }
  }
  onMount(() => {
    void load();
    return onPcSettingsChanged(() => void load());
  });

  const status = $derived(hub.pcTunnel);
  let working = $state(false);
  // What went wrong last (the toast goes away; this stays until the next try)
  let stopError = $state('');

  async function stopTailscale() {
    working = true;
    stopError = '';
    try {
      await native.tunnelStopOsTailscale();
      ui.toast('Tailscale を終了しました');
    } catch (e) {
      stopError = errorText(e);
      ui.toast(stopError, 'error');
    } finally {
      working = false;
      void hub.refresh();
    }
  }

  async function save() {
    if (!draft) return;
    saving = true;
    try {
      const elevated = status?.tun === 'on' || status?.tun === 'outdated';
      const before = JSON.stringify(await native.tunnelOptions());
      await native.setTunnelOptions(draft);
      // Windows: the name, the key and the server are part of the administrator's setup, which is out of date now.
      // Asked only when it was in use, not of a user who has not allowed it.
      if (elevated && !isLinuxDesktop() && JSON.stringify(await native.tunnelOptions()) !== before) await native.tunnelSetup();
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
      <!-- Not a SettingRow: the info button goes right after the name -->
      <div class="setting-row">
        <div class="setting-row-info">
          <div class="setting-row-name">
            <span class="name-with-info">tailnet<IconButton class="name-info" label="説明" icon={Info} iconSize={14} onclick={() => (info = true)} /></span>
          </div>
          {#if status}<div class="setting-row-description">{pcTunnelLabel(status)}</div>{/if}
        </div>
      </div>
      {#if status?.state === 'conflict'}
        <div class="row">
          <Button variant="primary" busy={working} onclick={stopTailscale}>Tailscale を終了</Button>
        </div>
        {#if stopError}
          <p class="small" role="alert"><strong>失敗:</strong> {stopError}</p>
        {/if}
      {/if}
      <PcOtherApps />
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

{#if info}
  <PcAdGuardInfo onclose={() => (info = false)} />
{/if}
