<script lang="ts">
  import { onMount } from 'svelte';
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
  import UpdateSettings from '@3pino/app-kit-web/updater/UpdateSettings.svelte';
  import type { Updater } from '@3pino/app-kit-web/updater';
  import { pcTunLabel } from '../lib/checks';
  import {
    canResumeCopyWatch,
    copyButtonDescription,
    copyButtonNeedsPoll,
    needsCopyGrantConfirm,
  } from '../lib/copyStatus';
  import { errorText } from '../lib/errors';
  import { hub } from '../lib/hub.svelte';
  import { ANDROID_SETTINGS, hubSettings, isAndroid, native, type CopyButtonStatus } from '../lib/native';
  import { ui } from '../lib/ui.svelte';
  import AdGuardSettings from './AdGuardSettings.svelte';
  import AndroidDisplay from './AndroidDisplay.svelte';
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
    // The permission to draw over other apps can be taken back in Android's settings: read it again when the screen comes back
    const readCopy = () => {
      if (document.visibilityState === 'visible' && !copySaving) {
        void native.copyButton().then((s) => (copyStatus = s)).catch(() => {});
      }
    };
    readCopy();
    document.addEventListener('visibilitychange', readCopy);
    return () => document.removeEventListener('visibilitychange', readCopy);
  });

  // Android: the button shown after a copy (permissions granted once via Shizuku, then read directly via READ_LOGS)
  let copyStatus = $state<CopyButtonStatus | null>(null);
  let copySaving = $state(false);
  $effect(() => {
    if (!isAndroid || !copyStatus || !copyButtonNeedsPoll(copyStatus)) return;
    const timer = setInterval(() => {
      if (document.visibilityState === 'visible' && !copySaving) {
        void native.copyButton().then((s) => (copyStatus = s)).catch(() => {});
      }
    }, 1000);
    return () => clearInterval(timer);
  });

  async function setCopyButton(on: boolean) {
    if (!copyStatus) return;
    if (needsCopyGrantConfirm(copyStatus, on)) {
      const ok = await ui.confirm({
        title: 'コピー時に送信ボタンを表示',
        body: '初回のみ Shizuku で「他のアプリの上に重ねて表示」とログの読み取り権限を付与します。付与後は Shizuku が停止していても動作します。権限の反映のため、初回のみ Pinohub が終了します。終了後はアプリを開いてください。',
        okLabel: '許可する',
      });
      if (!ok) return;
    }
    copySaving = true;
    try {
      copyStatus = await native.setCopyButton(on);
    } catch (e) {
      ui.toast(errorText(e), 'error');
      void native.copyButton().then((s) => (copyStatus = s)).catch(() => {});
    } finally {
      copySaving = false;
    }
  }

  async function resumeCopyWatch() {
    copySaving = true;
    try {
      copyStatus = await native.copyWatchStart();
    } catch (e) {
      ui.toast(errorText(e), 'error');
    } finally {
      copySaving = false;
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

      {#if copyStatus !== null}
        {@const cs = copyStatus}
        <Section title="Pinohub Clip">
          <SettingRow
            name="コピー時に送信ボタンを表示"
            description={copyButtonDescription(cs)}
            icon={ClipboardCopy}
          >
            {#snippet control()}
              <div class="row">
                {#if canResumeCopyWatch(cs)}
                  <Button disabled={copySaving} onclick={resumeCopyWatch}>再開</Button>
                {/if}
                <Toggle label="コピー時に送信ボタンを表示" checked={cs.on} disabled={copySaving} onchange={setCopyButton} />
              </div>
            {/snippet}
          </SettingRow>
        </Section>
      {/if}

      {#if settings.value}
        <Section title="拡張画面">
          <AndroidDisplay />
        </Section>
      {/if}

      {#if status}
        <Section title="Android の設定">
          {#if settings.value}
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
          <SettingRow name="VPN" icon={ShieldCheck}>
            {#snippet control()}
              <Button onclick={() => act(() => native.runAction('vpn_settings'))}>開く</Button>
            {/snippet}
          </SettingRow>
          <SettingChecks
            items={ANDROID_SETTINGS}
            backend={hubSettings}
            notify={(text, kind) => ui.toast(text, kind)}
            onchange={() => void hub.refresh()}
          />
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
          description={hub.pcTunnel?.tun === 'setup' ? pcTunLabel(hub.pcTunnel) : undefined}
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

    <Section title="このアプリ">
      <UpdateSettings {updater} appName="Pinohub" notify={(text) => ui.toast(text)} />
    </Section>
  </Page>
{/if}
