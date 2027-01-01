<script lang="ts">
  import { onMount, untrack } from 'svelte';
  import House from '@lucide/svelte/icons/house';
  import ClipboardList from '@lucide/svelte/icons/clipboard-list';
  import LayoutGrid from '@lucide/svelte/icons/layout-grid';
  import FolderSync from '@lucide/svelte/icons/folder-sync';
  import Settings from '@lucide/svelte/icons/settings';
  import NavBar, { type NavBarItem } from '@3pino/ui-kit-web/NavBar.svelte';
  import { watchTabSlide } from '@3pino/ui-kit-web/slide.svelte';
  import { isTauri } from '@3pino/app-kit-web/core/platform';
  import { startAppShell } from '@3pino/app-kit-web/shell';
  import ConfirmDialog from '@3pino/app-kit-web/shell/ConfirmDialog.svelte';
  import Toasts from '@3pino/app-kit-web/shell/Toasts.svelte';
  import { showUpdateBadge, UPDATE_BADGE_LABEL } from '@3pino/app-kit-web/updater';
  import Apps from './components/Apps.svelte';
  import Clips from './components/Clips.svelte';
  import DisplayDialog from './components/DisplayDialog.svelte';
  import Home from './components/Home.svelte';
  import Onboarding from './components/Onboarding.svelte';
  import PcOnboarding from './components/PcOnboarding.svelte';
  import Settings_ from './components/Settings.svelte';
  import Sync from './components/sync/Sync.svelte';
  import { catalog, startCatalogWatch } from './lib/catalog.svelte';
  import { checkSummary, pcTunProblem } from './lib/checks';
  import { hub } from './lib/hub.svelte';
  import { isAndroid, native } from './lib/native';
  import { openExternal } from './lib/open';
  import { onPcSettingsChanged } from './lib/pcSettings';
  import { permissions } from './lib/permissions.svelte';
  import { settings } from './lib/settings.svelte';
  import { sync } from './lib/syncState.svelte';
  import { ui, type Tab } from './lib/ui.svelte';
  import { updater } from './lib/updater.svelte';

  onMount(() => hub.start());

  onMount(() => {
    if (isAndroid || !isTauri()) return;
    let active = true;
    let stop: (() => void) | undefined;
    void import('@3pino/app-kit-web/dev')
      .then(({ startDevCliBridge }) => startDevCliBridge({ mobile: ui }))
      .then((unlisten) => {
        if (active) stop = unlisten;
        else unlisten();
      })
      .catch(() => {});
    return () => {
      active = false;
      stop?.();
    };
  });

  // Android: 11 or later has 「すべてのファイルへのアクセス」
  const hasSync = $derived(isTauri() && (!isAndroid || (hub.status?.sdk ?? 0) >= 30));
  $effect(() => {
    if (hasSync) return untrack(() => sync.start());
  });

  // Read also while the Apps tab is closed, for its badge
  onMount(() => (isTauri() ? startCatalogWatch() : undefined));

  onMount(() => {
    if (!isTauri()) return;
    const show = () => void catalog.showLeftResults();
    show();
    if (isAndroid) return;
    let stopped = false;
    let unlisten: (() => void) | undefined;
    void import('@tauri-apps/api/event')
      .then(({ listen }) => listen('pinohub://install-results', show))
      .then((stop) => {
        if (stopped) stop();
        else unlisten = stop;
      })
      .catch(() => {});
    return () => {
      stopped = true;
      unlisten?.();
    };
  });

  // A PC: settings.jsonc can be changed by hand. A file that cannot be read is told: its change does not apply.
  onMount(() => {
    if (isAndroid || !isTauri()) return;
    const tell = (problem: string | null) => problem && ui.toast(problem, 'error');
    void native.settingsError().then(tell).catch(() => {});
    return onPcSettingsChanged((problem) => {
      tell(problem);
      void catalog.followBeta();
      void hub.refresh();
    });
  });

  // Rust keeps the count while the window is closed. Only once the latest versions are read: a new window's empty
  // list would clear it.
  $effect(() => {
    if (isAndroid || !isTauri() || !catalog.checked) return;
    void native.setUpdateBadge(catalog.updates).catch(() => {});
  });

  startAppShell({
    nav: ui,
    depthKey: 'pinohubDepth',
    openExternal,
    confirmLayer: { request: () => ui.shell.confirmReq, pushLayer: (close) => ui.pushLayer(close) },
  });

  onMount(() => {
    if (!isAndroid) return;
    const take = () => {
      if (document.visibilityState === 'visible') void settings.takeFileChanges();
    };
    take();
    document.addEventListener('visibilitychange', take);
    return () => document.removeEventListener('visibilitychange', take);
  });

  onMount(() => (isAndroid ? permissions.start(() => ui.showPermissions()) : undefined));
  // A derived value: the status is read every few seconds, and only a change of these asks again
  const needs = $derived(
    [hub.status?.state, hub.status?.onboarded, settings.value?.startOnBoot, ui.tab, ui.onboarding].join(),
  );
  $effect(() => {
    void needs;
    if (isAndroid) untrack(() => void permissions.refresh());
  });

  onMount(() => {
    if (!isAndroid) return;
    const check = () => {
      if (document.visibilityState !== 'visible') return;
      void native.pendingSetup().then((server) => server && ui.offerServer(server)).catch(() => {});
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

  // The tap on the extra screen's notification can come before this window exists, so it is also asked at the start.
  onMount(() => {
    if (!isTauri()) return;
    const ask = () => {
      if (document.visibilityState !== 'visible') return;
      void native
        .displayDialogRequested()
        .then((requested) => requested && (ui.displayDialog = true))
        .catch(() => {});
    };
    ask();
    // Android: asked every second, as a tap with the screen already in front changes nothing. A PC: Rust says so
    document.addEventListener('visibilitychange', ask);
    const timer = isAndroid ? setInterval(ask, 1000) : undefined;
    let unlisten: (() => void) | undefined;
    if (!isAndroid) {
      void import('@tauri-apps/api/event')
        .then(({ listen }) => listen('pinohub://display-dialog', ask))
        .then((stop) => (unlisten = stop))
        .catch(() => {});
    }
    return () => {
      document.removeEventListener('visibilitychange', ask);
      if (timer) clearInterval(timer);
      unlisten?.();
    };
  });

  $effect(() => {
    const s = hub.status;
    if (!s || s.onboarded || ui.onboardingOpened) return;
    ui.onboardingOpened = true;
    untrack(() => {
      ui.onboardingStep = null;
      ui.onboarding = 'first';
    });
  });

  onMount(() => {
    if (isAndroid || !isTauri() || ui.onboardingOpened) return;
    ui.onboardingOpened = true;
    void native
      .pcOnboarded()
      .then(async (done) => {
        if (done) return;
        // Distinguish an interrupted setup from an installation that predates onboarding.
        await native.setPcOnboarded(false).catch(() => {});
        ui.onboardingStep = null;
        ui.onboarding = 'first';
      })
      .catch(() => {});
  });

  const homeAlert = $derived.by(() => {
    const s = hub.status;
    if (!s || s.state !== 'running' || s.settling) return null;
    return checkSummary(s.checks).kind === 'error' ? '要対応' : null;
  });

  // Not for what a button cannot change (a user who is not an administrator): that mark would never go away
  const approval = $derived.by(() => {
    const problem = pcTunProblem(hub.pcTunnel);
    return problem?.approve ? problem.name : null;
  });
  const lacking = $derived(permissions.missing.length > 0 ? '権限' : null);
  const settingsAlert = $derived(approval ?? lacking ?? (showUpdateBadge(updater.state) ? UPDATE_BADGE_LABEL : null));
  const items = $derived<NavBarItem[]>([
    { id: 'home', label: 'Home', icon: House, alert: homeAlert },
    { id: 'clips', label: 'Clip', icon: ClipboardList },
    ...(hasSync ? [{ id: 'sync', label: 'Sync', icon: FolderSync, badge: sync.view?.attention ?? null }] : []),
    { id: 'apps', label: 'Apps', icon: LayoutGrid, badge: catalog.checked ? catalog.updates : null },
    { id: 'settings', label: 'Settings', icon: Settings, alert: settingsAlert },
  ]);

  let mainEl = $state<HTMLElement>();
  watchTabSlide({
    host: () => mainEl,
    tab: () => ui.tab,
    order: () => items.map((i) => i.id),
    vertical: () => !ui.isMobile,
  });
</script>

{#if !isTauri()}
  <p class="only-tauri">Pinohub は Tauri 版（Android・Windows・Linux）でのみ動作します。</p>
{:else if ui.onboarding}
  {#if isAndroid}
    {#key ui.onboardingStep}
      <Onboarding mode={ui.onboarding} startAt={ui.onboardingStep} onclose={() => (ui.onboarding = null)} />
    {/key}
  {:else}
    <PcOnboarding mode={ui.onboarding} onclose={() => (ui.onboarding = null)} />
  {/if}
{:else}
  <div class="shell" class:shell-mobile={ui.isMobile}>
    <main class="shell-main" bind:this={mainEl}>
      {#if ui.tab === 'home'}
        <Home />
      {:else if ui.tab === 'clips'}
        <Clips />
      {:else if ui.tab === 'sync'}
        <Sync />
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
      onselect={(id) => (id === 'settings' && lacking ? ui.showPermissions() : ui.selectTab(id as Tab))}
    />
  </div>
{/if}
{#if ui.displayDialog && !ui.onboarding}
  <DisplayDialog onclose={() => (ui.displayDialog = false)} />
{/if}
<Toasts toasts={ui.shell.toasts} dismiss={(id) => ui.shell.dismiss(id)} />
<ConfirmDialog request={ui.shell.confirmReq} />

<style>
  .only-tauri {
    padding: var(--space-8);
  }
</style>
