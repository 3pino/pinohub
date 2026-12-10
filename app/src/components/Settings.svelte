<script lang="ts">
  import { onMount } from 'svelte';
  import BatteryCharging from '@lucide/svelte/icons/battery-charging';
  import Bell from '@lucide/svelte/icons/bell';
  import Network from '@lucide/svelte/icons/network';
  import Shield from '@lucide/svelte/icons/shield';
  import Button from '@3pino/ui-kit-web/Button.svelte';
  import Section from '@3pino/ui-kit-web/Section.svelte';
  import SettingRow from '@3pino/ui-kit-web/SettingRow.svelte';
  import UpdateSettings from '@3pino/app-kit-web/updater/UpdateSettings.svelte';
  import type { Updater } from '@3pino/app-kit-web/updater';
  import { errorText } from '../lib/errors';
  import { hub } from '../lib/hub.svelte';
  import { isAndroid, native } from '../lib/native';
  import { ui } from '../lib/ui.svelte';
  import AdGuardSettings from './AdGuardSettings.svelte';
  import Page from './Page.svelte';
  import TunnelSettings from './TunnelSettings.svelte';

  let { updater }: { updater: Updater } = $props();

  onMount(() => {
    void updater.loadVersion();
  });

  // A sub-page closes with the back action.
  $effect(() => {
    if (!ui.settingsSub) return;
    return ui.pushLayer(() => (ui.settingsSub = null));
  });
  const closeSub = () => (ui.settingsSub = null);

  const status = $derived(hub.status);
  const missingApps = $derived(hub.apps.filter((a) => !a.installed).length);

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
  <TunnelSettings onback={closeSub} />
{:else if ui.settingsSub === 'adguard'}
  <AdGuardSettings onback={closeSub} />
{:else}
  <Page title="設定" header={false}>
    {#if isAndroid}
      <Section title="つなぎ方">
        <SettingRow name="tailnet とプロキシ" description="認証キー・ポート・出口・除外するドメイン" icon={Network} onclick={() => (ui.settingsSub = 'tunnel')} />
        <SettingRow name="AdGuard と AdGuard VPN" description="アプリを開く・オートメーションのパスワード" icon={Shield} onclick={() => (ui.settingsSub = 'adguard')}>
          {#snippet control()}
            {#if missingApps > 0}<span class="pill pill-bad">未導入 {missingApps}</span>{/if}
          {/snippet}
        </SettingRow>
      </Section>

      {#if status}
        <Section title="Android の設定">
          <SettingRow name="通知" description="常駐サービスと、tailnet のログインの知らせに使います" icon={Bell}>
            {#snippet control()}
              {#if status.notifications}
                <span class="pill pill-ok">許可済み</span>
              {:else}
                <Button variant="primary" onclick={() => act(native.requestNotifications)}>許可する</Button>
              {/if}
            {/snippet}
          </SettingRow>
          <SettingRow name="電池の最適化から除外" description="画面を消している間も、tailnet を保ちます" icon={BatteryCharging}>
            {#snippet control()}
              {#if status.batteryUnrestricted}
                <span class="pill pill-ok">除外済み</span>
              {:else}
                <Button variant="primary" onclick={() => act(() => native.runAction('battery'))}>許可する</Button>
              {/if}
            {/snippet}
          </SettingRow>
        </Section>
      {/if}
    {/if}

    <Section title="このアプリ">
      <UpdateSettings {updater} appName="pinohub" notify={(text) => ui.toast(text)} />
    </Section>
  </Page>
{/if}
