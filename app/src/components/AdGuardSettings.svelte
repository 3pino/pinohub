<script lang="ts">
  import { onMount } from 'svelte';
  import CircleAlert from '@lucide/svelte/icons/circle-alert';
  import CircleCheck from '@lucide/svelte/icons/circle-check';
  import CircleX from '@lucide/svelte/icons/circle-x';
  import Download from '@lucide/svelte/icons/download';
  import FileArchive from '@lucide/svelte/icons/file-archive';
  import StatusLine from '@3pino/ui-kit-web/StatusLine.svelte';
  import OpenAppButton from './OpenAppButton.svelte';
  import Button from '@3pino/ui-kit-web/Button.svelte';
  import Section from '@3pino/ui-kit-web/Section.svelte';
  import SettingRow from '@3pino/ui-kit-web/SettingRow.svelte';
  import { errorText } from '../lib/errors';
  import { openExternal } from '../lib/open';
  import { hub } from '../lib/hub.svelte';
  import { native, type CheckItem, type CompanionApp, type HubSettings } from '../lib/native';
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

  // AdGuard's settings export: checked here, and a fixed copy for AdGuard to import.
  let backup = $state<{ items: CheckItem[]; needsFix: boolean } | null>(null);
  let savedPath = $state<string | null>(null);
  let reading = $state(false);

  async function readBackup() {
    reading = true;
    try {
      const r = await native.adguardReadBackup();
      if (r.cancelled) return;
      backup = { items: r.items, needsFix: r.needsFix };
      savedPath = null;
      if (r.pinSet) {
        await settings.load();
        if (settings.value) draft = { ...settings.value };
        ui.toast('オートメーションのパスワードを設定しました');
      }
    } catch (e) {
      ui.toast(errorText(e), 'error');
    } finally {
      reading = false;
    }
  }

  async function saveFixed() {
    reading = true;
    try {
      savedPath = (await native.adguardSaveFixed()).path;
    } catch (e) {
      ui.toast(errorText(e), 'error');
    } finally {
      reading = false;
    }
  }

  const levelIcon = (c: CheckItem) => (c.level === 'ok' ? CircleCheck : c.level === 'warn' ? CircleAlert : CircleX);
  const adguard = $derived(hub.apps.find((a) => a.id === 'adguard'));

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
            <OpenAppButton icon={app.icon} name={app.name} onclick={() => open(app)} />
          {:else}
            <Button variant="primary" icon={Download} onclick={() => download(app)}>入手</Button>
          {/if}
        {/snippet}
      </SettingRow>
    {/each}
  </Section>

  <Section title="AdGuard 側で必要な設定">
    <SettingRow name="設定ファイルで確認" description="AdGuard でエクスポートした zip" icon={FileArchive}>
      {#snippet control()}
        <Button disabled={reading} onclick={readBackup}>選ぶ</Button>
      {/snippet}
    </SettingRow>
    {#if backup}
      {#each backup.items as c (c.what)}
        <SettingRow name={c.what} description={c.fix || undefined} icon={levelIcon(c)} class={`check-${c.level}`} />
      {/each}
      {#if savedPath}
        <StatusLine kind="ok">{savedPath} に保存しました</StatusLine>
        <SettingRow name="AdGuard でインポート">
          {#snippet control()}
            <OpenAppButton icon={adguard?.icon} name="AdGuard" onclick={() => void native.runAction('adguard_open')} />
          {/snippet}
        </SettingRow>
      {:else if backup.needsFix}
        <div class="row">
          <span class="grow"></span>
          <Button variant="primary" disabled={reading} onclick={saveFixed}>直したファイルを保存</Button>
        </div>
      {/if}
    {:else}
      <SettingRow name="pinohub を対象外にする" description="アプリ管理 → pinohub" />
      <SettingRow
        name="プロキシサーバー"
        description={`設定 → フィルタリング → ネットワーク → プロキシ: SOCKS5 127.0.0.1:${draft?.proxyPort ?? hub.status?.proxyPort ?? 1081}`}
      />
      <SettingRow name="tailnet を対象外にしない" description="ローレベル設定 →「フィルタリング対象外の IPv4 範囲」から 100.64.0.0/10 を削除" />
      <SettingRow name="HTTPS フィルタリングをオフ" description="オンだと、多くの通信が失敗します" />
      <SettingRow name="AdGuard VPN との連携をオフ" />
    {/if}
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
