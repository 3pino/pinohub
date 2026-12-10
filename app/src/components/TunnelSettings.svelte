<script lang="ts">
  import { onMount } from 'svelte';
  import Button from '@3pino/ui-kit-web/Button.svelte';
  import Section from '@3pino/ui-kit-web/Section.svelte';
  import SegmentedButton from '@3pino/ui-kit-web/SegmentedButton.svelte';
  import SettingRow from '@3pino/ui-kit-web/SettingRow.svelte';
  import Toggle from '@3pino/ui-kit-web/Toggle.svelte';
  import { parsePort } from '../lib/checks';
  import type { HubSettings, PowerMode } from '../lib/native';
  import { settings } from '../lib/settings.svelte';
  import { ui } from '../lib/ui.svelte';
  import Page from './Page.svelte';

  let { onback }: { onback: () => void } = $props();

  // The form edits a copy; ports are edited as text and checked on save.
  let draft = $state<HubSettings | null>(null);
  let proxyPort = $state('');
  let exitPort = $state('');

  function fill(s: HubSettings) {
    draft = { ...s };
    proxyPort = String(s.proxyPort);
    exitPort = String(s.exitPort);
  }

  onMount(async () => {
    if (!settings.value) await settings.load();
    if (settings.value) fill(settings.value);
  });

  const POWER: { value: PowerMode; label: string }[] = [
    { value: 'auto', label: '自動' },
    { value: 'relaxed', label: '控えめ' },
    { value: 'derp', label: '中継だけ' },
    { value: 'stock', label: '標準' },
  ];
  const POWER_HINT: Record<PowerMode, string> = {
    auto: 'モバイル回線では中継だけ、Wi-Fi では控えめに探ります（おすすめ）',
    relaxed: '直接つなぐ道を探る回数を減らします',
    derp: 'いつも Tailscale の中継（DERP）を通します。電池にいちばんやさしい',
    stock: 'Tailscale の標準のまま',
  };

  async function save() {
    if (!draft) return;
    const pp = parsePort(proxyPort, 1024);
    const ep = parsePort(exitPort);
    if (pp === null) return ui.toast('プロキシのポートは 1024〜65535 で入れてください', 'error');
    if (ep === null) return ui.toast('出口のポートは 1〜65535 で入れてください', 'error');
    await settings.save({ ...draft, proxyPort: pp, exitPort: ep });
  }
</script>

<Page title="tailnet とプロキシ" {onback}>
  {#if draft}
    <Section title="tailnet">
      <label class="field">
        <span class="field-label">認証キー</span>
        <input class="input" type="password" autocomplete="off" placeholder="tskey-auth-…（空なら、ブラウザでログイン）" bind:value={draft.authKey} />
        <span class="small muted">Tailscale の管理画面 → Settings → Keys で作ります。公式アプリは要りません。</span>
      </label>
      <label class="field">
        <span class="field-label">このデバイスの名前</span>
        <input class="input" type="text" autocomplete="off" placeholder="空なら pinohub-（機種名）" bind:value={draft.hostname} />
      </label>
      <label class="field">
        <span class="field-label">コントロールサーバー</span>
        <input class="input" type="url" autocomplete="off" placeholder="空なら Tailscale（Headscale を使うときだけ）" bind:value={draft.controlUrl} />
      </label>
      <div class="field">
        <span class="field-label">電池の使い方</span>
        <SegmentedButton label="電池の使い方" options={POWER} bind:value={draft.powerMode} />
        <span class="small muted">{POWER_HINT[draft.powerMode]}</span>
      </div>
    </Section>

    <Section title="プロキシ">
      <label class="field">
        <span class="field-label">ポート（127.0.0.1）</span>
        <input class="input port" type="text" inputmode="numeric" bind:value={proxyPort} />
        <span class="small muted">AdGuard の「プロキシ」に、SOCKS5 127.0.0.1:このポート を設定します。</span>
      </label>
    </Section>

    <Section title="出口（tailnet 以外の通信）">
      <SettingRow name="AdGuard VPN を通す" description="切ると、tailnet 以外はそのままインターネットへ出ます">
        {#snippet control()}
          <Toggle label="AdGuard VPN を通す" bind:checked={draft!.exitEnabled} />
        {/snippet}
      </SettingRow>
      {#if draft.exitEnabled}
        <div class="row row-wrap">
          <label class="field grow">
            <span class="field-label">SOCKS5 のアドレス</span>
            <input class="input" type="text" autocomplete="off" bind:value={draft.exitHost} />
          </label>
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
          <input class="input" type="password" autocomplete="off" bind:value={draft.exitPassword} />
          <span class="small muted">AdGuard VPN → 設定 → 高度な設定 → VPN モード（SOCKS5）に出ているものです。</span>
        </label>
        <label class="field">
          <span class="field-label">出口を通さないドメイン</span>
          <textarea class="textarea" rows="4" placeholder={'example.com\n# 1 行に 1 つ。サブドメインも含みます'} bind:value={draft.excludedDomains}></textarea>
        </label>
      {/if}
    </Section>

    <Section title="起動">
      <SettingRow name="デバイスの起動時に始める" description="止めていなければ、再起動のあとに自動で始めます">
        {#snippet control()}
          <Toggle label="デバイスの起動時に始める" bind:checked={draft!.startOnBoot} />
        {/snippet}
      </SettingRow>
    </Section>

    <div class="row">
      <span class="grow"></span>
      <Button variant="primary" disabled={settings.saving} onclick={save}>保存</Button>
    </div>
  {/if}
</Page>

<style>
  .port {
    width: 8em;
  }
</style>
