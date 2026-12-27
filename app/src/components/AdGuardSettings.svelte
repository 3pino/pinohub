<script lang="ts">
  import { onMount, untrack } from 'svelte';
  import CircleAlert from '@lucide/svelte/icons/circle-alert';
  import CircleCheck from '@lucide/svelte/icons/circle-check';
  import CircleX from '@lucide/svelte/icons/circle-x';
  import FileArchive from '@lucide/svelte/icons/file-archive';
  import Info from '@lucide/svelte/icons/info';
  import IconButton from '@3pino/ui-kit-web/IconButton.svelte';
  import StatusLine from '@3pino/ui-kit-web/StatusLine.svelte';
  import InfoDialog from './InfoDialog.svelte';
  import OpenAppButton from './OpenAppButton.svelte';
  import Button from '@3pino/ui-kit-web/Button.svelte';
  import Section from '@3pino/ui-kit-web/Section.svelte';
  import SettingRow from '@3pino/ui-kit-web/SettingRow.svelte';
  import { cleanPassword } from '../lib/apps';
  import { errorText } from '../lib/errors';
  import { hub } from '../lib/hub.svelte';
  import { native, type CheckItem, type HubSettings } from '../lib/native';
  import { settings } from '../lib/settings.svelte';
  import { ui } from '../lib/ui.svelte';
  import Page from '@3pino/ui-kit-web/Page.svelte';

  let { onback }: { onback: () => void } = $props();

  let draft = $state<HubSettings | null>(null);
  let info = $state<'adguard' | 'adguardVpn' | null>(null);

  onMount(async () => {
    void hub.refresh();
    if (!settings.value) await settings.load();
    if (settings.value) draft = { ...settings.value };
  });

  // The settings file was changed outside the screen: the form takes the new values
  let revision = settings.revision;
  $effect(() => {
    if (settings.revision === revision) return;
    revision = settings.revision;
    untrack(() => settings.value && (draft = { ...settings.value }));
  });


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
        ui.toast('自動化のパスワードを設定しました');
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
    if (!draft) return;
    draft.adguardPassword = cleanPassword(draft.adguardPassword);
    draft.adguardVpnPassword = cleanPassword(draft.adguardVpnPassword);
    await settings.save(draft);
  }
</script>

<Page title="AdGuard と AdGuard VPN" {onback}>
  <Section title="AdGuard 側で必要な設定">
    <SettingRow name="設定ファイルで確認" description="AdGuard でエクスポートした zip" icon={FileArchive}>
      {#snippet control()}
        <Button disabled={reading} onclick={readBackup}>選択</Button>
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
          <Button variant="primary" disabled={reading} onclick={saveFixed}>修正したファイルを保存</Button>
        </div>
      {/if}
    {:else}
      <SettingRow name="Pinohub を対象外にする" description="アプリの管理 → Pinohub をオフ" />
      <SettingRow
        name="プロキシサーバー"
        description={`設定 → フィルタリング → ネットワーク → プロキシ: SOCKS5 127.0.0.1:${draft?.proxyPort ?? hub.status?.proxyPort ?? 1081}`}
      />
      <SettingRow name="tailnet を対象外にしない" description="ローレベル設定 →「フィルタリング対象外の IPv4 範囲」から 100.64.0.0/10 を削除" />
      <SettingRow name="HTTPS フィルタリングをオフ" description="オンだと、多くの通信が失敗します" />
      <SettingRow name="AdGuard VPN との連携をオフ" />
    {/if}
    <SettingRow name="AdGuard VPN の動作モードを SOCKS5" description="AdGuard VPN → 設定 → 一般設定 → 詳細設定 → 動作モード" />
  </Section>

  {#if draft}
    <Section title="自動化のパスワード">
      {@const d = draft}
      <div class="field">
        <span class="field-label label-info">
          <label for="ag-password">AdGuard</label>
          <IconButton label="説明" icon={Info} iconSize={16} onclick={() => (info = 'adguard')} />
        </span>
        <input
          id="ag-password"
          class="input"
          type="text"
          autocomplete="off"
          spellcheck="false"
          bind:value={d.adguardPassword}
          onchange={() => (d.adguardPassword = cleanPassword(d.adguardPassword))}
        />
      </div>
      <div class="field">
        <span class="field-label label-info">
          <label for="agvpn-password">AdGuard VPN</label>
          <IconButton label="説明" icon={Info} iconSize={16} onclick={() => (info = 'adguardVpn')} />
        </span>
        <input
          id="agvpn-password"
          class="input"
          type="text"
          autocomplete="off"
          spellcheck="false"
          bind:value={d.adguardVpnPassword}
          onchange={() => (d.adguardVpnPassword = cleanPassword(d.adguardVpnPassword))}
        />
      </div>
      <div class="row">
        <span class="grow"></span>
        <Button variant="primary" disabled={settings.saving} onclick={save}>保存</Button>
      </div>
    </Section>
  {/if}
</Page>

{#if info === 'adguard'}
  <InfoDialog title="AdGuard の自動化のパスワード" app="adguard" onclose={() => (info = null)}>
    <p>AdGuard → 設定 → 一般設定 → 詳細設定 → 自動化 → パスワード でコピーできます。</p>
  </InfoDialog>
{:else if info === 'adguardVpn'}
  <InfoDialog title="AdGuard VPN の自動化のパスワード" app="adguardVpn" onclose={() => (info = null)}>
    <p>AdGuard VPN → 設定 → 一般設定 → 詳細設定 → 自動化 → パスワード でコピーできます。</p>
  </InfoDialog>
{/if}
