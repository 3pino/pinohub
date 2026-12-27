<script lang="ts">
  import { onMount, untrack } from 'svelte';
  import Info from '@lucide/svelte/icons/info';
  import Button from '@3pino/ui-kit-web/Button.svelte';
  import IconButton from '@3pino/ui-kit-web/IconButton.svelte';
  import Section from '@3pino/ui-kit-web/Section.svelte';
  import SegmentedButton from '@3pino/ui-kit-web/SegmentedButton.svelte';
  import SettingRow from '@3pino/ui-kit-web/SettingRow.svelte';
  import Toggle from '@3pino/ui-kit-web/Toggle.svelte';
  import { parsePort } from '../lib/checks';
  import { hub } from '../lib/hub.svelte';
  import type { CompanionApp, HubSettings, PowerMode } from '../lib/native';
  import { settings } from '../lib/settings.svelte';
  import { ui } from '../lib/ui.svelte';
  import InfoDialog from './InfoDialog.svelte';
  import Page from '@3pino/ui-kit-web/Page.svelte';

  let { onback }: { onback: () => void } = $props();

  // The form edits a copy; ports are edited as text and checked on save.
  // The device name is asked at login (LoginDialog); no auth key: the login is always in the browser.
  let draft = $state<HubSettings | null>(null);
  let proxyPort = $state('');
  let exitPort = $state('');
  let info = $state<'proxy' | 'vpn' | null>(null);

  function fill(s: HubSettings) {
    draft = { ...s };
    proxyPort = String(s.proxyPort);
    exitPort = String(s.exitPort);
  }

  onMount(async () => {
    if (!settings.value) await settings.load();
    if (settings.value) fill(settings.value);
  });

  // The settings file was changed outside the screen: the form takes the new values
  let revision = settings.revision;
  $effect(() => {
    if (settings.revision === revision) return;
    revision = settings.revision;
    untrack(() => settings.value && fill(settings.value));
  });

  // From the least battery use to the most.
  const POWER: { value: PowerMode; label: string }[] = [
    { value: 'derp', label: '省電力' },
    { value: 'auto', label: '推奨' },
    { value: 'relaxed', label: 'バランス' },
    { value: 'stock', label: 'Tailscale 準拠' },
  ];
  const POWER_HINT: Record<PowerMode, string> = {
    derp: 'デバイス間の通信を、常に Tailscale のサーバー経由にします（速度は遅め）',
    auto: 'モバイル回線では省電力、Wi-Fi ではバランス',
    relaxed: 'デバイス間の直接接続を探す回数を減らします',
    stock: 'Tailscale 公式アプリと同じ動作です',
  };

  // A companion app that is not installed is not used, whatever the switch says.
  const missing = (id: CompanionApp['id']) => (hub.apps.find((a) => a.id === id)?.installed === false ? '未導入' : undefined);

  async function save() {
    if (!draft) return;
    const pp = parsePort(proxyPort, 1024);
    const ep = parsePort(exitPort);
    if (pp === null) return ui.toast('プロキシのポートは 1024〜65535 で指定してください', 'error');
    if (ep === null) return ui.toast('AdGuard VPN のポートは 1〜65535 で指定してください', 'error');
    await settings.save({ ...draft, proxyPort: pp, exitPort: ep });
  }
</script>

<Page title="tailnet とプロキシ" {onback}>
  {#if draft}
    <Section title="tailnet">
      <label class="field">
        <span class="field-label">コントロールサーバー</span>
        <input class="input" type="url" autocomplete="off" placeholder="Tailscale" bind:value={draft.controlUrl} />
      </label>
      <div class="field">
        <span class="field-label">通信</span>
        <SegmentedButton label="通信" options={POWER} bind:value={draft.powerMode} />
        <span class="small muted">{POWER_HINT[draft.powerMode]}</span>
      </div>
    </Section>

    <Section title="AdGuard">
      <SettingRow name="AdGuard を経由" description={missing('adguard')}>
        {#snippet control()}
          <Toggle label="AdGuard を経由" bind:checked={draft!.useAdguard} />
        {/snippet}
      </SettingRow>
      {#if draft.useAdguard}
        <div class="field">
          <span class="field-label label-info">
            <label for="proxy-port">プロキシのポート（127.0.0.1）</label>
            <IconButton label="説明" icon={Info} iconSize={16} onclick={() => (info = 'proxy')} />
          </span>
          <input id="proxy-port" class="input port" type="text" inputmode="numeric" bind:value={proxyPort} />
        </div>
      {/if}
    </Section>

    <Section title="AdGuard VPN">
      <SettingRow name="AdGuard VPN を経由" description={missing('adguardVpn')}>
        {#snippet control()}
          <Toggle label="AdGuard VPN を経由" bind:checked={draft!.exitEnabled} />
        {/snippet}
      </SettingRow>
      {#if draft.exitEnabled}
        <div class="row row-wrap fields-bottom">
          <div class="field grow">
            <span class="field-label label-info">
              <label for="exit-host">SOCKS5 のホスト</label>
              <IconButton label="説明" icon={Info} iconSize={16} onclick={() => (info = 'vpn')} />
            </span>
            <input id="exit-host" class="input" type="text" autocomplete="off" bind:value={draft.exitHost} />
          </div>
          <label class="field">
            <span class="field-label">ポート</span>
            <input class="input port" type="text" inputmode="numeric" bind:value={exitPort} />
          </label>
        </div>
        <label class="field">
          <span class="field-label">ユーザー名</span>
          <input class="input" type="text" autocomplete="off" bind:value={draft.exitUser} />
        </label>
        <label class="field">
          <span class="field-label">パスワード</span>
          <input class="input" type="text" autocomplete="off" spellcheck="false" bind:value={draft.exitPassword} />
        </label>
        <label class="field">
          <span class="field-label">AdGuard VPN を経由しないドメイン</span>
          <textarea class="textarea" rows="4" placeholder="1 行に 1 つ" bind:value={draft.excludedDomains}></textarea>
        </label>
      {/if}
    </Section>

    <div class="row">
      <span class="grow"></span>
      <Button variant="primary" disabled={settings.saving} onclick={save}>保存</Button>
    </div>
  {/if}
</Page>

{#if info === 'proxy'}
  <InfoDialog title="プロキシのポート" app="adguard" onclose={() => (info = null)}>
    <p>Pinohub が AdGuard からの通信を受け取るポートです。他のアプリと重ならなければ、そのままで構いません。</p>
    <p>AdGuard → 設定 → フィルタリング → ネットワーク → プロキシ → プロキシサーバー に、SOCKS5・127.0.0.1・このポートを追加します（ホームの［設定する］でも追加できます）。</p>
  </InfoDialog>
{:else if info === 'vpn'}
  <InfoDialog title="AdGuard VPN の SOCKS5" app="adguardVpn" onclose={() => (info = null)}>
    <p>AdGuard VPN → 設定 → 一般設定 → 詳細設定 → 動作モード で SOCKS5 を選択し、さらに SOCKS5 を開くと、ホスト・ポート・ユーザー名・パスワードが表示されます。</p>
  </InfoDialog>
{/if}

<style>
  .port {
    width: 8em;
  }
  .fields-bottom {
    align-items: flex-end;
  }
</style>
