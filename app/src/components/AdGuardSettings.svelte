<script lang="ts">
  import { onMount } from 'svelte';
  import Download from '@lucide/svelte/icons/download';
  import ExternalLink from '@lucide/svelte/icons/external-link';
  import Button from '@3pino/ui-kit-web/Button.svelte';
  import Section from '@3pino/ui-kit-web/Section.svelte';
  import SettingRow from '@3pino/ui-kit-web/SettingRow.svelte';
  import { errorText } from '../lib/errors';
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

  const DESCRIPTION: Record<CompanionApp['id'], string> = {
    adguard: '広告ブロック。ただ 1 つの VPN になり、通信を pinohub のプロキシへ渡します',
    adguardVpn: 'tailnet 以外の通信の出口（SOCKS5 モードで使います）',
  };

  async function open(app: CompanionApp) {
    try {
      if (!(await native.openApp(app.id))) ui.toast(`${app.name} が入っていません`, 'error');
    } catch (e) {
      ui.toast(errorText(e), 'error');
    }
  }

  async function download(app: CompanionApp) {
    const { openUrl } = await import('@tauri-apps/plugin-opener');
    await openUrl(app.downloadUrl);
  }

  async function save() {
    if (draft) await settings.save(draft);
  }
</script>

<Page title="AdGuard と AdGuard VPN" {onback}>
  <Section title="アプリ">
    <p class="small muted">それぞれの設定は、そのアプリの中で変えます。</p>
    {#each hub.apps as app (app.id)}
      <SettingRow name={app.name} description={app.installed ? `${DESCRIPTION[app.id]}（v${app.version}）` : DESCRIPTION[app.id]}>
        {#snippet control()}
          {#if app.installed}
            <Button icon={ExternalLink} onclick={() => open(app)}>開く</Button>
          {:else}
            <Button variant="primary" icon={Download} onclick={() => download(app)}>入手先を開く</Button>
          {/if}
        {/snippet}
      </SettingRow>
    {/each}
  </Section>

  {#if draft}
    <Section title="オートメーションのパスワード">
      <p class="small muted">
        「つながりの確認」のボタン（AdGuard を始める・プロキシを pinohub にする・AdGuard VPN をつなぐ）に使います。
        それぞれのアプリの設定で「オートメーション」をオンにすると、パスワードが出ます。
      </p>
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
