<script lang="ts">
  import { onMount } from 'svelte';
  import CircleAlert from '@lucide/svelte/icons/circle-alert';
  import CircleCheck from '@lucide/svelte/icons/circle-check';
  import Search from '@lucide/svelte/icons/search';
  import Send from '@lucide/svelte/icons/send';
  import Button from '@3pino/ui-kit-web/Button.svelte';
  import Section from '@3pino/ui-kit-web/Section.svelte';
  import SettingRow from '@3pino/ui-kit-web/SettingRow.svelte';
  import StatusLine from '@3pino/ui-kit-web/StatusLine.svelte';
  import { foundNote, parsePort, searchNothing, serverLabel } from '../lib/checks';
  import { errorText } from '../lib/errors';
  import { hub } from '../lib/hub.svelte';
  import { native, type FoundServers } from '../lib/native';
  import { settings } from '../lib/settings.svelte';
  import { ui } from '../lib/ui.svelte';

  // The address of 3Pino Works Server: typed, or found on the tailnet, with the state of the
  // connection under it. Used in the settings and in the first-run setup.
  let { test = false }: { test?: boolean } = $props();

  let url = $state('');
  let port = $state('');
  let testing = $state(false);
  let searching = $state(false);
  let result = $state<FoundServers | null>(null);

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
  const typedPort = $derived(port.trim() === '' ? null : parsePort(port));
  const portBad = $derived(port.trim() !== '' && typedPort === null);

  // Search only when asked: the core must run and the tailnet must be logged in.
  const searchBlock = $derived(
    !serviceRunning
      ? '先に pinohub を起動してください'
      : hub.status?.tailscale?.state !== 'Running'
        ? '先に tailnet にログインしてください'
        : portBad
          ? 'ポートが正しくありません'
          : '',
  );
  const usable = $derived(result?.found.filter((f) => f.kind === 'ready') ?? []);

  async function search() {
    searching = true;
    result = null;
    try {
      result = await native.findServer(typedPort);
    } catch (e) {
      ui.toast(errorText(e), 'error');
    } finally {
      searching = false;
    }
  }

  async function saveUrl(address: string): Promise<boolean> {
    if (!settings.value) return false;
    if (await settings.save({ ...settings.value, serverUrl: address })) {
      await settings.load();
      url = settings.value?.serverUrl ?? address;
      void hub.refresh();
      return true;
    }
    return false;
  }

  /** Sets the address (found, or offered by an app and agreed to by the user). True when it was saved. */
  export async function use(address: string): Promise<boolean> {
    url = address;
    const saved = await saveUrl(address);
    if (saved) result = null;
    return saved;
  }

  async function runTest() {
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

<Section title="3Pino Works Server">
  <label class="field">
    <span class="field-label">アドレス</span>
    <input class="input" type="url" autocomplete="off" spellcheck="false" placeholder="http://サーバー:8100" bind:value={url} />
  </label>
  <div class="row">
    <input
      class="input port"
      type="text"
      inputmode="numeric"
      autocomplete="off"
      placeholder="ポート"
      aria-label="探すときのポート"
      bind:value={port}
    />
    <Button icon={Search} disabled={searching || !!searchBlock} onclick={search}>探す</Button>
    <span class="grow"></span>
    <Button variant="primary" disabled={settings.saving} onclick={() => saveUrl(url)}>保存</Button>
  </div>
  {#if searchBlock}<p class="small muted">{searchBlock}</p>{/if}
</Section>

{#if searching}
  <Section title="見つかったサーバー">
    <StatusLine busy>探しています…</StatusLine>
  </Section>
{:else if result}
  <Section title="見つかったサーバー">
    {#each result.found as f (f.url)}
      <SettingRow name={f.name} description={foundNote(f.kind) || [f.url, f.version && `v${f.version}`].filter(Boolean).join('  ')}>
        {#snippet control()}
          {#if f.kind === 'ready'}
            <Button variant="primary" disabled={settings.saving} onclick={() => use(f.url)}>使う</Button>
          {/if}
        {/snippet}
      </SettingRow>
    {/each}
    {#if usable.length === 0}<StatusLine>{searchNothing(result)}</StatusLine>{/if}
  </Section>
{/if}

{#if server?.url}
  <Section title="状態">
    {#if server.state === 'connected'}
      <SettingRow name={serverLabel(server, serviceRunning)} icon={CircleCheck} class="service-ok">
        {#snippet control()}
          {#if test}<Button icon={Send} disabled={testing} onclick={runTest}>テスト</Button>{/if}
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

<style>
  .port {
    width: 6rem;
    flex: none;
  }
</style>
