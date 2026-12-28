<script lang="ts">
  import CircleAlert from '@lucide/svelte/icons/circle-alert';
  import CircleCheck from '@lucide/svelte/icons/circle-check';
  import LogIn from '@lucide/svelte/icons/log-in';
  import LoginDialog from './LoginDialog.svelte';
  import PcLoginDialog from './PcLoginDialog.svelte';
  import PcOtherApps from './PcOtherApps.svelte';
  import Button from '@3pino/ui-kit-web/Button.svelte';
  import Loader from '@3pino/ui-kit-web/Loader.svelte';
  import Section from '@3pino/ui-kit-web/Section.svelte';
  import SettingRow from '@3pino/ui-kit-web/SettingRow.svelte';
  import StatusLine from '@3pino/ui-kit-web/StatusLine.svelte';
  import { onMount } from 'svelte';
  import TailnetDevices from './TailnetDevices.svelte';
  import { devices, shortName } from '../lib/devices';
  import { pcTunnelLabel, serverLabel, tailnetLabel, tailnetStarting } from '../lib/checks';
  import { hub } from '../lib/hub.svelte';
  import { isAndroid, native, type ServerStatus } from '../lib/native';
  import { onPcSettingsChanged } from '../lib/pcSettings';
  import { ui } from '../lib/ui.svelte';
  import Page from '@3pino/ui-kit-web/Page.svelte';
  import ServiceStatus from './ServiceStatus.svelte';

  const status = $derived(hub.status);
  const server = $derived(hub.server);
  const running = $derived(status?.state === 'running');
  const ts = $derived(status?.tailscale ?? null);

  // A control server of the user's own (not Tailscale): there is no Tailscale console for it
  let controlUrl = $state<string | null>(null);
  onMount(() => {
    const load = () => {
      const read = isAndroid ? native.getSettings() : native.tunnelOptions();
      read.then((o) => (controlUrl = o.controlUrl.trim())).catch(() => {});
    };
    load();
    return onPcSettingsChanged(load);
  });
  let loginUrl = $state<string | null>(null);
  let pcLoginUrl = $state<string | null>(null);
</script>

{#snippet serverRow(s: ServerStatus, serviceRunning: boolean)}
  {#if !s.url}
    <SettingRow name="サーバーを設定してください" icon={CircleAlert} class="check-warn">
      {#snippet control()}
        <Button variant="primary" onclick={() => ui.openSettings('server')}>設定</Button>
      {/snippet}
    </SettingRow>
  {:else}
    <SettingRow
      name={serverLabel(s, serviceRunning)}
      description={s.state === 'connected' ? undefined : s.error || undefined}
      icon={s.state === 'connected' ? CircleCheck : undefined}
      busy={s.state === 'connecting' && !s.error}
      class={s.state === 'connected' ? 'check-ok' : ''}
      onclick={() => ui.openSettings('server')}
    />
  {/if}
{/snippet}

<Page title="ホーム" header={false}>
  {#if !isAndroid}
    <Section title="サーバー">
      {#if !server}
        <Loader />
      {:else}
        {@render serverRow(server, true)}
      {/if}
    </Section>
    {#if hub.pcTunnel && hub.pcTunnel.state !== 'missing'}
      {@const t = hub.pcTunnel}
      {@const list = t.state === 'running' ? devices(t.hostname, t.selfIp, t.selfDns, t.peers) : []}
      <Section title="tailnet">
        <PcOtherApps />
        {#if list.length > 0}
          <TailnetDevices devices={list} console={controlUrl === ''} />
        {:else}
          <SettingRow
            name={pcTunnelLabel(t)}
            description={t.state === 'off' ? undefined : [shortName(t.selfDns, t.hostname), t.selfIp, t.network].filter(Boolean).join('  ')}
            icon={t.state === 'running' ? CircleCheck : undefined}
            busy={t.state === 'starting'}
            class={t.state === 'running' ? 'check-ok' : ''}
            onclick={t.state === 'login' && t.authUrl ? undefined : () => ui.openSettings('tunnel')}
          >
            {#snippet control()}
              {#if t.state === 'login' && t.authUrl}
                {@const url = t.authUrl}
                <Button variant="primary" icon={LogIn} onclick={() => (pcLoginUrl = url)}>ログイン</Button>
              {/if}
            {/snippet}
          </SettingRow>
        {/if}
      </Section>
    {/if}
  {:else if !status}
    {#if hub.error}
      <StatusLine kind="error">{hub.error}</StatusLine>
    {:else}
      <Loader center />
    {/if}
  {:else}
    <Section title="常駐サービス">
      <ServiceStatus {status} />
    </Section>

    <Section title="サーバー">
      {@render serverRow(status.server, running)}
    </Section>

    {#if running}
      {@const list = ts?.state === 'Running' && !ts.error ? devices(ts.selfName, ts.selfIps[0] ?? '', ts.selfDns, ts.peers) : []}
      <Section title="tailnet">
        {#if list.length === 0}
          <SettingRow
            name={tailnetLabel(ts)}
            description={ts && ts.selfIps.length ? `${shortName(ts.selfDns, ts.selfName)}  ${ts.selfIps[0]}` : undefined}
            busy={tailnetStarting(ts)}
          >
            {#snippet control()}
              {#if ts?.authUrl}
                {@const url = ts.authUrl}
                <Button variant="primary" icon={LogIn} onclick={() => (loginUrl = url)}>ログイン</Button>
              {/if}
            {/snippet}
          </SettingRow>
        {/if}
        {#each ts?.health ?? [] as h (h)}
          <StatusLine kind="warn">{h}</StatusLine>
        {/each}
        {#if list.length > 0}
          <TailnetDevices devices={list} console={controlUrl === ''} />
        {/if}
      </Section>
    {/if}
  {/if}
</Page>

{#if pcLoginUrl && hub.pcTunnel}
  <PcLoginDialog authUrl={pcLoginUrl} hostname={hub.pcTunnel.hostname} onclose={() => (pcLoginUrl = null)} />
{/if}

{#if loginUrl && status}
  <LoginDialog authUrl={loginUrl} hostname={status.hostname} onclose={() => (loginUrl = null)} />
{/if}
