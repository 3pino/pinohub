<script lang="ts">
  import { onMount, untrack } from 'svelte';
  import House from '@lucide/svelte/icons/house';
  import ClipboardList from '@lucide/svelte/icons/clipboard-list';
  import LayoutGrid from '@lucide/svelte/icons/layout-grid';
  import Settings from '@lucide/svelte/icons/settings';
  import NavBar, { type NavBarItem } from '@3pino/ui-kit-web/NavBar.svelte';
  import { isBackKey, startBackNav } from '@3pino/app-kit-web/core/backNav';
  import { startContextMenuGuard } from '@3pino/app-kit-web/core/contextMenu';
  import { externalLinkHref } from '@3pino/app-kit-web/core/externalLink';
  import { isTauri } from '@3pino/app-kit-web/core/platform';
  import { startViewportSync, startZoomGuard } from '@3pino/app-kit-web/core/viewport';
  import ConfirmDialog from '@3pino/app-kit-web/shell/ConfirmDialog.svelte';
  import Toasts from '@3pino/app-kit-web/shell/Toasts.svelte';
  import { showUpdateBadge, startUpdateWatch, UPDATE_BADGE_LABEL } from '@3pino/app-kit-web/updater';
  import Apps from './components/Apps.svelte';
  import Clips from './components/Clips.svelte';
  import Home from './components/Home.svelte';
  import Onboarding from './components/Onboarding.svelte';
  import Settings_ from './components/Settings.svelte';
  import { checkSummary } from './lib/checks';
  import { hub } from './lib/hub.svelte';
  import { isAndroid, native } from './lib/native';
  import { openExternal } from './lib/open';
  import { ui, type Tab } from './lib/ui.svelte';
  import { updater } from './lib/updater.svelte';

  onMount(() => {
    // Keep the app as tall as the visible area (keyboard included); block pinch and Ctrl+wheel zoom.
    const stopViewport = startViewportSync();
    const stopZoom = startZoomGuard();
    // No WebView context menu (reload, save, print, ...).
    const stopMenu = startContextMenuGuard();
    // Check for a new version in the background and tell the user.
    const stopUpdate = startUpdateWatch({
      updater,
      keyPrefix: 'pinohub',
      notify: (version) =>
        ui.toast(`新しいバージョン v${version} があります`, 'info', { label: '設定を開く', run: () => ui.selectTab('settings') }),
    });
    const stopHub = hub.start();
    return () => {
      stopViewport();
      stopZoom();
      stopMenu();
      stopUpdate();
      stopHub();
    };
  });

  // An app can hand over the server address it used to keep (`pinohub://setup`): ask when pinohub comes to the front.
  onMount(() => {
    if (!isAndroid) return;
    const check = () => {
      if (document.visibilityState !== 'visible') return;
      void native.pendingSetup().then((server) => server && ui.offerServer(server)).catch(() => {});
      // Another app shared something to pinohub: the clips screen asks who it goes to
      void native
        .pendingShare()
        .then((shared) => {
          ui.shared = shared;
          if (shared) ui.selectTab('clips');
        })
        .catch(() => {});
    };
    check();
    document.addEventListener('visibilitychange', check);
    return () => document.removeEventListener('visibilitychange', check);
  });

  // External links open in the default browser.
  onMount(() => {
    const onClick = (e: MouseEvent) => {
      const href = externalLinkHref(e, location.origin);
      if (!href) return;
      e.preventDefault();
      void openExternal(href);
    };
    document.addEventListener('click', onClick);
    return () => document.removeEventListener('click', onClick);
  });

  // Developer tools with Ctrl+Shift+I / F12, release builds included (desktop only).
  onMount(() => {
    if (!isTauri() || isAndroid) return;
    const onKey = (e: KeyboardEvent) => {
      const ctrlShiftI = e.ctrlKey && e.shiftKey && (e.key === 'I' || e.key === 'i');
      if (!ctrlShiftI && e.key !== 'F12') return;
      e.preventDefault();
      void import('@tauri-apps/api/core').then(({ invoke }) => invoke('open_devtools'));
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  });

  // Alt+Left on a PC: same as Android's back.
  onMount(() => {
    if (isAndroid) return;
    const onKey = (e: KeyboardEvent) => {
      if (!isBackKey(e) || !ui.back()) return;
      e.preventDefault();
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  });

  // An open confirmation is cancelled by back.
  $effect(() => {
    const req = ui.shell.confirmReq;
    if (!req) return;
    return ui.pushLayer(() => req.resolve(false));
  });

  // Android back: close sub-pages one by one, then go home; at home the app goes to the background.
  $effect(() => {
    if (!isAndroid) return;
    const nav = startBackNav({ depth: () => ui.depth(), back: () => ui.back() }, history, window, { depthKey: 'pinohubDepth' });
    $effect(() => {
      void ui.depth();
      untrack(() => nav.sync());
    });
    return () => nav.stop();
  });

  // The first-run setup opens by itself once, while it has not been finished.
  $effect(() => {
    const s = hub.status;
    if (!s || s.onboarded || ui.onboardingOpened) return;
    ui.onboardingOpened = true;
    untrack(() => {
      ui.onboardingStep = null;
      ui.onboarding = 'first';
    });
  });

  const homeAlert = $derived.by(() => {
    const s = hub.status;
    if (!s || s.state !== 'running' || s.settling) return null;
    return checkSummary(s.checks).kind === 'error' ? '要対応' : null;
  });

  const items = $derived<NavBarItem[]>([
    { id: 'home', label: 'ホーム', icon: House, alert: homeAlert },
    // The clips go through pinohub's own connection to the server: Android only (the desktop app comes later)
    ...(isAndroid ? [{ id: 'clips', label: 'クリップ', icon: ClipboardList }] : []),
    { id: 'apps', label: 'アプリ', icon: LayoutGrid },
    { id: 'settings', label: '設定', icon: Settings, alert: showUpdateBadge(updater.state) ? UPDATE_BADGE_LABEL : null },
  ]);
</script>

{#if !isTauri()}
  <p class="only-tauri">pinohub は Tauri 版（Android・Windows・Linux）でのみ動作します。</p>
{:else if ui.onboarding}
  {#key ui.onboardingStep}
    <Onboarding mode={ui.onboarding} startAt={ui.onboardingStep} onclose={() => (ui.onboarding = null)} />
  {/key}
{:else}
  <div class="shell" class:shell-mobile={ui.isMobile}>
    <main class="shell-main">
      {#if ui.tab === 'home'}
        <Home />
      {:else if ui.tab === 'clips'}
        <Clips />
      {:else if ui.tab === 'apps'}
        <Apps />
      {:else}
        <Settings_ {updater} />
      {/if}
    </main>
    <NavBar
      id="nav-bar"
      class="app-nav-bar {ui.isMobile ? '' : 'nav-bar-side'}"
      label="ナビゲーション"
      {items}
      selected={ui.tab}
      onselect={(id) => ui.selectTab(id as Tab)}
    />
  </div>
{/if}
<Toasts toasts={ui.shell.toasts} dismiss={(id) => ui.shell.dismiss(id)} />
<ConfirmDialog request={ui.shell.confirmReq} />

<style>
  .only-tauri {
    padding: var(--space-8);
  }
</style>
