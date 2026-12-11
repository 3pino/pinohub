<script lang="ts">
  import { onMount } from 'svelte';
  import CircleAlert from '@lucide/svelte/icons/circle-alert';
  import CircleCheck from '@lucide/svelte/icons/circle-check';
  import Send from '@lucide/svelte/icons/send';
  import Button from '@3pino/ui-kit-web/Button.svelte';
  import Section from '@3pino/ui-kit-web/Section.svelte';
  import SettingRow from '@3pino/ui-kit-web/SettingRow.svelte';
  import StatusLine from '@3pino/ui-kit-web/StatusLine.svelte';
  import { serverLabel } from '../lib/checks';
  import { errorText } from '../lib/errors';
  import { hub } from '../lib/hub.svelte';
  import { native } from '../lib/native';
  import { settings } from '../lib/settings.svelte';
  import { ui } from '../lib/ui.svelte';
  import Page from './Page.svelte';

  // 3Pino Works Server: where messages for the apps and the shared clips come from.
  let { onback }: { onback: () => void } = $props();

  let url = $state('');
  let testing = $state(false);

  onMount(() => {
    void (async () => {
      if (!settings.value) await settings.load();
      url = settings.value?.serverUrl ?? '';
    })();
    void hub.refresh();
    // The connection changes by itself (connecting, retrying): read it now and then.
    const timer = setInterval(() => void hub.refresh(), 3000);
    return () => clearInterval(timer);
  });

  const server = $derived(hub.status?.server);
  const serviceRunning = $derived(hub.status?.state === 'running');

  async function save() {
    if (!settings.value) return;
    if (await settings.save({ ...settings.value, serverUrl: url })) {
      await settings.load();
      url = settings.value?.serverUrl ?? url;
    }
  }

  // An app handed over the address it used to keep: it is used only after the user says yes.
  async function useOffered() {
    const offered = ui.pendingServer;
    if (!offered || !settings.value) return;
    url = offered;
    if (await settings.save({ ...settings.value, serverUrl: offered })) {
      ui.pendingServer = null;
      await settings.load();
      url = settings.value?.serverUrl ?? offered;
    }
  }

  async function test() {
    testing = true;
    try {
      await native.serverTest();
      ui.toast('テスト通知を送りました');
    } catch (e) {
      ui.toast(errorText(e), 'error');
    } finally {
      testing = false;
    }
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
  <Section title="3Pino Works Server">
    <label class="field">
      <span class="field-label">アドレス</span>
      <input class="input" type="url" autocomplete="off" spellcheck="false" placeholder="http://サーバー:8100" bind:value={url} />
    </label>
    <div class="row">
      <span class="grow"></span>
      <Button variant="primary" disabled={settings.saving} onclick={save}>保存</Button>
    </div>
  </Section>

  {#if server?.url}
    <Section title="状態">
      {#if server.state === 'connected'}
        <SettingRow name={serverLabel(server, serviceRunning)} icon={CircleCheck} class="service-ok">
          {#snippet control()}
            <Button icon={Send} disabled={testing} onclick={test}>テスト</Button>
          {/snippet}
        </SettingRow>
      {:else if server.state === 'connecting'}
        <SettingRow
          name={serverLabel(server, serviceRunning)}
          description={server.error || undefined}
          icon={server.error ? CircleAlert : undefined}
          class={server.error ? 'check-warn' : ''}
        />
      {:else}
        <StatusLine>{serverLabel(server, serviceRunning)}</StatusLine>
      {/if}
    </Section>
  {/if}
</Page>
