<script lang="ts">
  import { onMount, untrack } from 'svelte';
  import ClipboardCopy from '@lucide/svelte/icons/clipboard-copy';
  import ListChecks from '@lucide/svelte/icons/list-checks';
  import Network from '@lucide/svelte/icons/network';
  import Power from '@lucide/svelte/icons/power';
  import Server from '@lucide/svelte/icons/server';
  import Shield from '@lucide/svelte/icons/shield';
  import ShieldCheck from '@lucide/svelte/icons/shield-check';
  import Toggle from '@3pino/ui-kit-web/Toggle.svelte';
  import { settings } from '../lib/settings.svelte';
  import Button from '@3pino/ui-kit-web/Button.svelte';
  import Section from '@3pino/ui-kit-web/Section.svelte';
  import SettingRow from '@3pino/ui-kit-web/SettingRow.svelte';
  import SettingChecks from '@3pino/app-kit-web/android/SettingChecks.svelte';
  import DiagnosticsRow from '@3pino/app-kit-web/diag/DiagnosticsRow.svelte';
  import UpdateSettings from '@3pino/app-kit-web/updater/UpdateSettings.svelte';
  import ThemePage from '@3pino/app-kit-web/theme/ThemePage.svelte';
  import ThemeRow from '@3pino/app-kit-web/theme/ThemeRow.svelte';
  import { theme } from '../lib/theme';
  import type { Updater } from '@3pino/app-kit-web/updater';
  import { pcTunProblem } from '../lib/checks';
  import { copyButtonDescription } from '../lib/copyStatus';
  import { errorText } from '../lib/errors';
  import { hub } from '../lib/hub.svelte';
  import { ANDROID_SETTINGS, hubSettings, isAndroid, native, SETTINGS_FILE_ACCESS, type CopyButtonStatus } from '../lib/native';
  import { permissions } from '../lib/permissions.svelte';
  import { ui } from '../lib/ui.svelte';
  import AdGuardSettings from './AdGuardSettings.svelte';
  import AndroidDisplay from './AndroidDisplay.svelte';
  import Diagnostics from './Diagnostics.svelte';
  import Page from '@3pino/ui-kit-web/Page.svelte';
  import { watchSubSlide } from '@3pino/ui-kit-web/slide.svelte';
  import ServerSettings from './ServerSettings.svelte';
  import PcTunnelSettings from './PcTunnelSettings.svelte';
  import TunnelSettings from './TunnelSettings.svelte';

  let { updater }: { updater: Updater } = $props();

  onMount(() => {
    void updater.loadVersion();
    if (isAndroid && !settings.value) void settings.load();
    if (!isAndroid) void native.autostartEnabled().then((on) => (autostart = on)).catch(() => {});
    if (!isAndroid) return;
    let reading = false;
    const readCopy = async () => {
      if (document.visibilityState !== 'visible' || copySaving || reading) return;
      reading = true;
      const revision = copyRevision;
      try {
        const current = await native.copyButton();
        if (revision === copyRevision) copyStatus = current;
      } catch {
        // Try again while Settings is visible.
      } finally {
        reading = false;
      }
    };
    void readCopy();
    const timer = setInterval(readCopy, 1000);
    document.addEventListener('visibilitychange', readCopy);
    return () => {
      clearInterval(timer);
      document.removeEventListener('visibilitychange', readCopy);
    };
  });

  let copyStatus = $state<CopyButtonStatus | null>(null);
  let copySaving = $state(false);
  let copyRevision = 0;

  async function setCopyButton(on: boolean) {
    copySaving = true;
    copyRevision += 1;
    try {
      copyStatus = await native.setCopyButton(on);
    } catch (e) {
      ui.toast(errorText(e), 'error');
    } finally {
      copySaving = false;
      // Sending needs more permissions while it is on
      void permissions.refresh();
    }
  }

  // A PC: started at login, in the tray (tauri-plugin-autostart)
  let autostart = $state<boolean | null>(null);
  async function setAutostart(on: boolean) {
    try {
      await native.setAutostart(on);
      autostart = on;
    } catch (e) {
      ui.toast(errorText(e), 'error');
    }
  }

  async function setStartOnBoot(on: boolean) {
    if (settings.value) await settings.save({ ...settings.value, startOnBoot: on }, { quiet: true });
  }

  // A sub-page closes with the back action.
  $effect(() => {
    if (!ui.settingsSub) return;
    return ui.pushLayer(() => (ui.settingsSub = null));
  });
  watchSubSlide(() => ui.settingsSub, (s) => (s ? 1 : 0));
  const closeSub = () => (ui.settingsSub = null);

  const status = $derived(hub.status);
  // Android 11 or later has Pinohub Sync; 「モバイル通信でも同期」 is its own (null: not read yet)
  const hasSync = $derived(isAndroid && (status?.sdk ?? 0) >= 30);
  let syncMobile = $state<boolean | null>(null);
  $effect(() => {
    if (hasSync) void untrack(() => native.syncMobile().then((on) => (syncMobile = on))).catch(() => {});
  });
  async function setSyncMobile(on: boolean) {
    try {
      await native.setSyncMobile(on);
      syncMobile = on;
    } catch (e) {
      ui.toast(errorText(e), 'error');
    }
  }
  // The list: what the setup asks for, and what the features in use need besides
  const androidSettings = $derived.by(() => {
    const base = (status?.sdk ?? 0) >= 30 ? [...ANDROID_SETTINGS, SETTINGS_FILE_ACCESS] : ANDROID_SETTINGS;
    return [...base, ...permissions.needed.filter((p) => !base.some((b) => b.id === p.id))];
  });
  // Asked to show the missing permissions while this page is open already
  let checks = $state<ReturnType<typeof SettingChecks>>();
  $effect(() => {
    if (!ui.permissionsRequested || !checks) return;
    untrack(() => {
      ui.permissionsRequested = false;
      void checks?.show();
    });
  });
  // A PC: what is still to be allowed for the tailnet (said by its row, whose icon takes the error color)
  const approval = $derived.by(() => {
    const problem = pcTunProblem(hub.pcTunnel);
    return problem?.approve ? problem.name : undefined;
  });

  async function act(task: () => Promise<unknown>) {
    try {
      await task();
    } catch (e) {
      ui.toast(errorText(e), 'error');
    } finally {
      setTimeout(() => void hub.refresh(), 1000);
    }
  }
</script>

{#if ui.settingsSub === 'tunnel'}
  {#if isAndroid}
    <TunnelSettings onback={closeSub} />
  {:else}
    <PcTunnelSettings onback={closeSub} />
  {/if}
{:else if ui.settingsSub === 'adguard'}
  <AdGuardSettings onback={closeSub} />
{:else if ui.settingsSub === 'server'}
  <ServerSettings onback={closeSub} />
{:else if ui.settingsSub === 'diag'}
  <Diagnostics onback={closeSub} />
{:else if ui.settingsSub === 'theme'}
  <ThemePage {theme} onback={closeSub} />
{:else}
  <Page title="設定" header={false}>
    {#if isAndroid}
      <Section title="はじめに">
        <SettingRow name="初期設定" icon={ListChecks}>
          {#snippet control()}
            <Button onclick={() => ui.openOnboarding()}>開く</Button>
          {/snippet}
        </SettingRow>
      </Section>

      <Section title="接続">
        <SettingRow name="tailnet とプロキシ" icon={Network} onclick={() => (ui.settingsSub = 'tunnel')} />
        <SettingRow name="AdGuard と AdGuard VPN" icon={Shield} onclick={() => (ui.settingsSub = 'adguard')} />
        <SettingRow name="サーバー" icon={Server} onclick={() => (ui.settingsSub = 'server')} />
      </Section>

      {#if settings.value}
        <Section title="拡張画面">
          <AndroidDisplay />
        </Section>
      {/if}

      {#if syncMobile !== null}
        <Section title="Sync">
          <SettingRow name="モバイル通信でも同期">
            {#snippet control()}
              <Toggle label="モバイル通信でも同期" checked={syncMobile ?? false} onchange={setSyncMobile} />
            {/snippet}
          </SettingRow>
        </Section>
      {/if}

      {#if status || copyStatus !== null}
        <Section title="Android の設定">
          {#if status && settings.value}
            {@const value = settings.value}
            <SettingRow name="自動起動" icon={Power}>
              {#snippet control()}
                <Toggle
                  label="自動起動"
                  checked={value.startOnBoot}
                  disabled={settings.saving}
                  onchange={setStartOnBoot}
                />
              {/snippet}
            </SettingRow>
          {/if}
          {#if copyStatus !== null}
            {@const cs = copyStatus}
            <SettingRow
              name="Pinohub Clip 送信"
              description={copyButtonDescription(cs)}
              icon={ClipboardCopy}
            >
              {#snippet control()}
                <Toggle label="Pinohub Clip 送信" checked={cs.on} disabled={copySaving} onchange={setCopyButton} />
              {/snippet}
            </SettingRow>
          {/if}
          {#if status}
            <SettingRow name="VPN" icon={ShieldCheck}>
              {#snippet control()}
                <Button onclick={() => act(() => native.runAction('vpn_settings'))}>開く</Button>
              {/snippet}
            </SettingRow>
            <SettingChecks
              bind:this={checks}
              items={androidSettings}
              backend={hubSettings}
              reveal={permissions.missing.length > 0}
              notify={(text, kind) => ui.toast(text, kind)}
              onchange={() => {
                void hub.refresh();
                void permissions.refresh();
                // 全ファイルへのアクセスが付いたら、設定ファイルをすぐにそろえる
                void settings.takeFileChanges();
              }}
            />
          {/if}
        </Section>
      {/if}
    {:else}
      <Section title="はじめに">
        <SettingRow name="初期設定" icon={ListChecks}>
          {#snippet control()}
            <Button onclick={() => ui.openOnboarding()}>開く</Button>
          {/snippet}
        </SettingRow>
      </Section>

      <Section title="接続">
        <SettingRow
          name="tailnet"
          icon={Network}
          description={approval}
          class={approval ? 'check-bad' : ''}
          onclick={() => (ui.settingsSub = 'tunnel')}
        />
        <SettingRow name="サーバー" icon={Server} onclick={() => (ui.settingsSub = 'server')} />
      </Section>

      <Section title="PC の設定">
        <SettingRow name="ログイン時に起動" icon={Power}>
          {#snippet control()}
            {#if autostart !== null}
              <Toggle label="ログイン時に起動" checked={autostart} onchange={setAutostart} />
            {/if}
          {/snippet}
        </SettingRow>
      </Section>
    {/if}

    {#if theme.state?.available}
      <Section title="外観">
        <ThemeRow {theme} onclick={() => (ui.settingsSub = 'theme')} />
      </Section>
    {/if}

    <Section title="アプリについて">
      <UpdateSettings {updater} appName="Pinohub" notify={(text) => ui.toast(text)} />
      <DiagnosticsRow onclick={() => (ui.settingsSub = 'diag')} />
    </Section>
  </Page>
{/if}
