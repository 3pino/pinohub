<script lang="ts">
  import { onMount } from 'svelte';
  import Download from '@lucide/svelte/icons/download';
  import ExternalLink from '@lucide/svelte/icons/external-link';
  import Button from '@3pino/ui-kit-web/Button.svelte';
  import Section from '@3pino/ui-kit-web/Section.svelte';
  import SettingRow from '@3pino/ui-kit-web/SettingRow.svelte';
  import { errorText } from '../lib/errors';
  import { openExternal } from '../lib/open';
  import { hub } from '../lib/hub.svelte';
  import { native, type CompanionApp, type HubSettings } from '../lib/native';
  import { settings } from '../lib/settings.svelte';
  import { ui } from '../lib/ui.svelte';
  import Page from './Page.svelte';

  let { onback }: { onback: () => void } = $props();

  let draft = $state<HubSettings | null>(null);

  onMount(async () => {
    void hub.refresh();
    if (!settings.value) await settings.load();
    if (settings.value) draft = { ...settings.value };
  });

  async function open(app: CompanionApp) {
    try {
      if (!(await native.openApp(app.id))) ui.toast(`${app.name} がインストールされていません`, 'error');
    } catch (e) {
      ui.toast(errorText(e), 'error');
    }
  }

  const download = (app: CompanionApp) => openExternal(app.downloadUrl);

  async function save() {
    if (draft) await settings.save(draft);
  }
</script>

<Page title="AdGuard と AdGuard VPN" {onback}>
  <Section title="アプリ">
    {#each hub.apps as app (app.id)}
      <SettingRow name={app.name} description={app.installed ? `v${app.version}` : '未導入'}>
        {#snippet control()}
          {#if app.installed}
            <Button icon={ExternalLink} onclick={() => open(app)}>開く</Button>
          {:else}
            <Button variant="primary" icon={Download} onclick={() => download(app)}>入手</Button>
          {/if}
        {/snippet}
      </SettingRow>
    {/each}
  </Section>

  <Section title="AdGuard 側で必要な設定">
    <SettingRow name="pinohub を対象外にする" description="アプリ管理 → pinohub" />
    <SettingRow
      name="プロキシサーバー"
      description={`設定 → フィルタリング → ネットワーク → プロキシ: SOCKS5 127.0.0.1:${draft?.proxyPort ?? hub.status?.proxyPort ?? 1081}`}
    />
    <SettingRow name="tailnet を対象外にしない" description="ローレベル設定 →「フィルタリング対象外の IPv4 範囲」から 100.64.0.0/10 を削除" />
    <SettingRow name="HTTPS フィルタリングをオフ" description="オンだと、多くの通信が失敗します" />
    <SettingRow name="AdGuard VPN の動作モードを SOCKS5" description="AdGuard VPN → 設定 → 詳細設定 → 動作モード" />
  </Section>

  {#if draft}
    <Section title="オートメーションのパスワード">
      <label class="field">
        <span class="field-label">AdGuard</span>
        <input class="input" type="password" autocomplete="off" bind:value={draft.adguardPassword} />
      </label>
      <label class="field">
        <span class="field-label">AdGuard VPN</span>
        <input class="input" type="password" autocomplete="off" bind:value={draft.adguardVpnPassword} />
      </label>
      <div class="row">
        <span class="grow"></span>
        <Button variant="primary" disabled={settings.saving} onclick={save}>保存</Button>
      </div>
    </Section>
  {/if}
</Page>
