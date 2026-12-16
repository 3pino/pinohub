<script lang="ts">
  import { onMount } from 'svelte';
  import { isLinuxDesktop } from '@3pino/app-kit-web/core/platform';
  import Button from '@3pino/ui-kit-web/Button.svelte';
  import Page from '@3pino/ui-kit-web/Page.svelte';
  import Section from '@3pino/ui-kit-web/Section.svelte';
  import SettingRow from '@3pino/ui-kit-web/SettingRow.svelte';
  import Toggle from '@3pino/ui-kit-web/Toggle.svelte';
  import { pcTunLabel, pcTunnelLabel } from '../lib/checks';
  import { errorText } from '../lib/errors';
  import { hub } from '../lib/hub.svelte';
  import { native, type TunnelOptions } from '../lib/native';
  import { ui } from '../lib/ui.svelte';

  // A PC: the tailnet core pinohub runs (no Tailscale of its own is needed). Saving starts the core again.
  let { onback }: { onback: () => void } = $props();

  let draft = $state<TunnelOptions | null>(null);
  let saving = $state(false);

  onMount(async () => {
    try {
      draft = await native.tunnelOptions();
    } catch (e) {
      ui.toast(errorText(e), 'error');
    }
  });

  const status = $derived(hub.pcTunnel);
  let working = $state(false);
  // What went wrong last (the toast goes away; this stays until the next try)
  let adminError = $state('');

  // Windows: the administrator's approval (asked once; the core then starts without asking again)
  async function admin(what: 'setup' | 'cleanup' | 'disableTailscale') {
    working = true;
    adminError = '';
    try {
      // The options as typed first: the setup is made for them
      if (what === 'setup' && draft) await native.setTunnelOptions(draft);
      if (what === 'setup') await native.tunnelSetup();
      else if (what === 'cleanup') await native.tunnelCleanup();
      else await native.tunnelDisableOsTailscale();
      ui.toast(
        what === 'setup' ? '設定しました' : what === 'cleanup' ? '設定を削除しました' : 'Tailscale を終了しました',
      );
    } catch (e) {
      adminError = errorText(e);
      ui.toast(adminError, 'error');
    } finally {
      working = false;
      void hub.refresh();
    }
  }

  async function save() {
    if (!draft) return;
    saving = true;
    try {
      await native.setTunnelOptions(draft);
      ui.toast('保存しました');
    } catch (e) {
      ui.toast(errorText(e), 'error');
    } finally {
      saving = false;
      void hub.refresh();
    }
  }
</script>

<Page title="tailnet" {onback}>
  {#if draft}
    <Section title="接続">
      <SettingRow name="tailnet に接続する" description={status ? pcTunnelLabel(status) : undefined}>
        {#snippet control()}
          <Toggle label="tailnet に接続する" bind:checked={draft!.enabled} />
        {/snippet}
      </SettingRow>
      <p class="small muted">
        Pinohub が、この PC の tailnet への接続を引き受けます。Tailscale を別にインストールしなくても、サーバーに接続できます。
        オフにすると、この PC のネットワーク（Tailscale がインストールしてあれば、その tailnet）を使います。
      </p>
    </Section>

    {#if draft.enabled}
      {#if status?.state === 'conflict'}
        <Section title="OS の Tailscale">
          <p class="small">
            <strong>OS の Tailscale が動作しています。</strong>Tailscale と Pinohub の接続は、同じ tailnet のアドレス（100.x.y.z）と DNS を取り合うため、
            同時には使えません。Tailscale を終了しないと、Pinohub の接続は起動しません（いまは OS の Tailscale で通信しています）。
            Tailscale が止まると、自動で起動します。
          </p>
          <div class="row">
            <Button variant="primary" disabled={working} onclick={() => admin('disableTailscale')}>
              Tailscale を終了して無効にする
            </Button>
          </div>
          {#if isLinuxDesktop()}
            <p class="small muted">
              管理者のパスワードを求めます。元に戻すには <code>sudo systemctl enable --now tailscaled</code>（snap なら
              <code>sudo snap start --enable tailscale</code>）
            </p>
          {:else}
            <p class="small muted">
              管理者の許可が必要です。元に戻すには、管理者の PowerShell で
              <code>Set-Service Tailscale -StartupType Automatic; Start-Service Tailscale</code>
            </p>
          {/if}
          {#if adminError}
            <p class="small" role="alert"><strong>失敗:</strong> {adminError}</p>
          {/if}
        </Section>
      {/if}

      <Section title="OS 全体で使う（tun）">
        <SettingRow name="すべてのプログラムから tailnet を使う" description={pcTunLabel(status) || undefined}>
          {#snippet control()}
            <Toggle label="すべてのプログラムから tailnet を使う" bind:checked={draft!.tun} />
          {/snippet}
        </SettingRow>
        <p class="small muted">
          SSH・SMB・ブラウザなど、Pinohub 以外のプログラムからも tailnet のアドレス（100.x.y.z）に接続できます。インターネットへの通信はこれまでどおりです。
          名前（MagicDNS）は、完全な名前（host.tailnet.ts.net）で接続できます。短い名前（host）は、Linux だけ対応しています。
          Linux は .deb で入れたときだけ使えます（AppImage は使えません）。Windows は、管理者の許可を 1 回だけ求めます。
        </p>
        {#if status?.tun === 'setup'}
          <div class="row">
            <Button variant="primary" disabled={working} onclick={() => admin('setup')}>管理者の許可で設定する</Button>
          </div>
        {:else if status?.tun === 'on' && !isLinuxDesktop()}
          <div class="row">
            <Button disabled={working} onclick={() => admin('cleanup')}>管理者の設定を削除する</Button>
          </div>
        {/if}
        {#if adminError && status?.state !== 'conflict'}
          <p class="small" role="alert"><strong>失敗:</strong> {adminError}</p>
        {/if}
      </Section>

      <Section title="このデバイス">
        <label class="field">
          <span class="field-label">名前</span>
          <input
            class="input"
            type="text"
            autocomplete="off"
            placeholder={status?.hostname || 'pinohub-（この PC の名前）'}
            bind:value={draft.hostname}
          />
        </label>
        <label class="field">
          <span class="field-label">認証キー</span>
          <input class="input" type="password" autocomplete="off" spellcheck="false" placeholder="空ならブラウザでログイン" bind:value={draft.authKey} />
        </label>
        <label class="field">
          <span class="field-label">コントロールサーバー</span>
          <input class="input" type="url" autocomplete="off" placeholder="Tailscale" bind:value={draft.controlUrl} />
        </label>
      </Section>
    {/if}

    <div class="row">
      <span class="grow"></span>
      <Button variant="primary" disabled={saving} onclick={save}>保存</Button>
    </div>
  {/if}
</Page>
