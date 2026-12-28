<script lang="ts">
  import { onMount } from 'svelte';
  import CircleCheck from '@lucide/svelte/icons/circle-check';
  import LogIn from '@lucide/svelte/icons/log-in';
  import Power from '@lucide/svelte/icons/power';
  import X from '@lucide/svelte/icons/x';
  import { isLinuxDesktop } from '@3pino/app-kit-web/core/platform';
  import Button from '@3pino/ui-kit-web/Button.svelte';
  import IconButton from '@3pino/ui-kit-web/IconButton.svelte';
  import Loader from '@3pino/ui-kit-web/Loader.svelte';
  import Section from '@3pino/ui-kit-web/Section.svelte';
  import SettingRow from '@3pino/ui-kit-web/SettingRow.svelte';
  import Toggle from '@3pino/ui-kit-web/Toggle.svelte';
  import { pcTunnelLabel } from '../lib/checks';
  import { shortName } from '../lib/devices';
  import { errorText } from '../lib/errors';
  import { hub } from '../lib/hub.svelte';
  import { native } from '../lib/native';
  import { ui } from '../lib/ui.svelte';
  import PcLoginDialog from './PcLoginDialog.svelte';
  import PcOtherApps from './PcOtherApps.svelte';
  import ServerPicker from './ServerPicker.svelte';

  // A PC's first-run setup, one step per screen. The steps whose result can be read move on by themselves once
  // done; the others are confirmed by the user (the last two have nothing to wait for: 次へ is open).
  let { mode, onclose }: { mode: 'first' | 'again'; onclose: () => void } = $props();

  type StepId = 'welcome' | 'login' | 'server' | 'apps' | 'startup';
  type Step = { id: StepId; title: string; auto?: boolean };
  // Windows asks for the administrator rights right after the login; on Linux the .deb has given them
  const STEPS: Step[] = [
    { id: 'welcome', title: 'Pinohub' },
    { id: 'login', title: 'tailnet にログイン', auto: true },
    ...(isLinuxDesktop() ? [] : [{ id: 'apps', title: '他のアプリケーション' } satisfies Step]),
    { id: 'server', title: 'サーバー', auto: true },
    { id: 'startup', title: 'ログイン時に起動' },
  ];

  let step = $state(0);
  const current = $derived(STEPS[step]);
  const last = $derived(step === STEPS.length - 1);
  const tunnel = $derived(hub.pcTunnel);
  const server = $derived(hub.server);

  let loginUrl = $state<string | null>(null);
  let working = $state(false);
  let autostart = $state<boolean | null>(null);

  onMount(() => {
    void native.autostartEnabled().then((on) => (autostart = on)).catch(() => {});
    void hub.refresh();
    const timer = setInterval(() => void hub.refresh(), 2000);
    return () => clearInterval(timer);
  });

  const done = $derived.by(() => {
    switch (current.id) {
      case 'login':
        return tunnel?.state === 'running';
      case 'server':
        // Not the address alone: the connection must work
        return server?.state === 'connected';
      case 'apps':
        // Allowed, or nothing to allow (not an administrator, the Tailscale app)
        return tunnel?.tun === 'on' || tunnel?.tun === 'unavailable' || tunnel?.state === 'conflict';
      default:
        return true;
    }
  });
  // Both connections can also be configured later: e.g. a custom control server is set outside the wizard.
  const canSkip = $derived(current.id === 'login' || current.id === 'apps' || current.id === 'server');
  const loaded = $derived(current.id === 'login' || current.id === 'apps' ? !!tunnel : current.id === 'server' ? !!server : true);

  // A step that becomes done while it is shown moves on by itself. One that was done already when it was first
  // read does not (set up before, or going back): the user presses 次へ.
  let seenStep = -1;
  let wasDone: boolean | null = null;
  $effect(() => {
    const d = done;
    const s = step;
    if (s !== seenStep) {
      seenStep = s;
      wasDone = null;
    }
    if (!loaded) return;
    if (wasDone === null) {
      wasDone = d;
      return;
    }
    const advance = d && !wasDone && current.auto;
    wasDone = d;
    if (advance) {
      const timer = setTimeout(() => {
        if (step === s && done) step = Math.min(s + 1, STEPS.length - 1);
      }, 700);
      return () => clearTimeout(timer);
    }
  });

  async function stopTailscale() {
    working = true;
    try {
      await native.tunnelStopOsTailscale();
    } catch (e) {
      ui.toast(errorText(e), 'error');
    } finally {
      working = false;
      void hub.refresh();
    }
  }

  async function setAutostart(on: boolean) {
    try {
      await native.setAutostart(on);
      autostart = on;
    } catch (e) {
      ui.toast(errorText(e), 'error');
    }
  }

  async function finish() {
    try {
      await native.setPcOnboarded(true);
    } catch (e) {
      ui.toast(errorText(e), 'error');
      return;
    }
    ui.selectTab('home');
    onclose();
  }
</script>

<section class="onboarding" aria-label="初期設定">
  <header class="ob-head">
    <div class="ob-progress" aria-hidden="true">
      {#each STEPS as s, i (s.id)}
        <span class="ob-dot" class:ob-dot-on={i <= step}></span>
      {/each}
    </div>
    <div class="ob-title-row">
      <h1 class="page-title grow">{current.title}</h1>
      <span class="small muted">{step + 1} / {STEPS.length}</span>
      {#if mode === 'again'}
        <IconButton label="閉じる" icon={X} onclick={onclose} />
      {/if}
    </div>
  </header>

  <div class="scroll ob-body">
    <div class="page-inner">
      {#if current.id === 'welcome'}
        <div class="ob-welcome">
          <img src="/icon.svg" alt="" width="96" height="96" />
          <p class="ob-lead">Pinohub へようこそ</p>
        </div>
      {:else if current.id === 'login'}
        <Section title="tailnet">
          {#if tunnel}
            <SettingRow
              name={pcTunnelLabel(tunnel)}
              description={tunnel.state === 'running' ? [shortName(tunnel.selfDns, tunnel.hostname), tunnel.network].filter(Boolean).join('  ') : undefined}
              icon={done ? CircleCheck : undefined}
              busy={tunnel.state === 'starting'}
              class={done ? 'check-ok' : ''}
            >
              {#snippet control()}
                {#if tunnel.state === 'login' && tunnel.authUrl}
                  {@const url = tunnel.authUrl}
                  <Button variant="primary" icon={LogIn} onclick={() => (loginUrl = url)}>ログイン</Button>
                {:else if tunnel.state === 'conflict'}
                  <Button variant="primary" busy={working} onclick={stopTailscale}>Tailscale を終了</Button>
                {/if}
              {/snippet}
            </SettingRow>
          {:else}
            <Loader center />
          {/if}
        </Section>
      {:else if current.id === 'server'}
        <ServerPicker />
      {:else if current.id === 'apps'}
        <Section title="tailnet">
          <PcOtherApps always />
        </Section>
      {:else if current.id === 'startup'}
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
    </div>
  </div>

  <footer class="ob-foot">
    {#if step > 0}
      <Button onclick={() => (step -= 1)}>戻る</Button>
    {/if}
    <span class="grow"></span>
    {#if canSkip && !done}
      <Button onclick={() => (step += 1)}>スキップ</Button>
    {/if}
    {#if last}
      <Button variant="primary" onclick={finish}>完了</Button>
    {:else}
      <Button variant="primary" disabled={!done} onclick={() => (step += 1)}>次へ</Button>
    {/if}
  </footer>
</section>

{#if loginUrl && tunnel}
  <PcLoginDialog authUrl={loginUrl} hostname={tunnel.hostname} onclose={() => (loginUrl = null)} />
{/if}

<style>
  .onboarding {
    height: 100%;
    display: flex;
    flex-direction: column;
  }
  .ob-head {
    padding: var(--space-4) var(--space-7) var(--space-3);
    display: flex;
    flex-direction: column;
    gap: var(--space-4);
    max-width: 720px;
    width: 100%;
    margin: 0 auto;
    box-sizing: border-box;
  }
  .ob-progress {
    display: flex;
    gap: var(--space-2);
  }
  .ob-dot {
    flex: 1;
    height: 4px;
    border-radius: 2px;
    background: var(--border);
  }
  .ob-dot-on {
    background: var(--accent);
  }
  .ob-title-row {
    display: flex;
    align-items: center;
    gap: var(--space-4);
    min-height: 36px;
  }
  .ob-body {
    flex: 1;
    min-height: 0;
  }
  .ob-foot {
    display: flex;
    align-items: center;
    gap: var(--space-4);
    padding: var(--space-4) var(--space-7) var(--space-6);
    max-width: 720px;
    width: 100%;
    margin: 0 auto;
    box-sizing: border-box;
  }
  .ob-welcome {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: var(--space-6);
    padding-top: 15vh;
  }
  .ob-welcome img {
    border-radius: 22%;
  }
  .ob-lead {
    margin: 0;
    font-size: var(--fs-lg);
    font-weight: var(--fw-bold);
  }
</style>
