import { Shell } from '@3pino/app-kit-web/shell';
import type { Shared } from './clips';

export type Tab = 'home' | 'clips' | 'apps' | 'settings';
/** Sub-pages inside the settings tab. */
export type SettingsSub = 'tunnel' | 'adguard' | 'server';
/** The steps of the first-run setup (Onboarding.svelte). */
export type OnboardingStep = 'welcome' | 'android' | 'shizuku' | 'adguardVpn' | 'adguard' | 'login' | 'server' | 'start';

/** The width breakpoint (@3pino/design-system: 767px and below is mobile). */
const MOBILE_QUERY = '(max-width: 767px)';

/** Screen state: toasts and confirmations (the shared Shell), the current tab, and the layers the back action closes. */
class Ui {
  readonly shell = new Shell();
  tab = $state<Tab>('home');
  isMobile = $state(typeof matchMedia === 'function' ? matchMedia(MOBILE_QUERY).matches : false);
  settingsSub = $state<SettingsSub | null>(null);
  /** The first-run setup, when it is shown: on its own the first time, or opened again from the settings. */
  onboarding = $state<'first' | 'again' | null>(null);
  /** The step it opens at (null: the first). */
  onboardingStep = $state<OnboardingStep | null>(null);
  /** A server address an app asked pinohub to use (`pinohub://setup`); it waits here until the user decides. */
  pendingServer = $state<string | null>(null);
  /** What another app shared to pinohub; the clips screen asks who it goes to. */
  shared = $state<Shared | null>(null);
  /** It opens on its own only once per launch (the status may still say "not done" for a moment after it). */
  onboardingOpened = false;
  // Not reactive: pushing a layer from inside an $effect must not re-run that effect.
  private layers: { close: () => void }[] = [];
  /** Bumped when layers change, so depth() readers (Android back history) update. */
  private layersChanged = $state(0);
  private changes = 0;

  constructor() {
    if (typeof matchMedia === 'function') {
      matchMedia(MOBILE_QUERY).addEventListener('change', (e) => (this.isMobile = e.matches));
    }
  }

  toast(text: string, kind: 'info' | 'error' = 'info', action?: { label: string; run: () => void }, ms: number | null = 5000) {
    return this.shell.toast(text, kind, action, ms);
  }

  confirm = (opts: Parameters<Shell['confirm']>[0]) => this.shell.confirm(opts);

  selectTab(tab: Tab) {
    this.tab = tab;
    if (tab !== 'settings') this.settingsSub = null;
    for (const l of [...this.layers].reverse()) l.close();
  }

  /** Opens the first-run setup again, at [step] or from the start. */
  openOnboarding(step: OnboardingStep | null = null) {
    this.onboardingStep = step;
    this.onboarding = 'again';
  }

  /** An app handed over a server address: shows the server settings, which ask the user. */
  offerServer(server: string) {
    this.pendingServer = server;
    this.openSettings('server');
  }

  openSettings(sub: SettingsSub) {
    this.selectTab('settings');
    this.settingsSub = sub;
  }

  /** While a sub-page is open, the back action (Android back, Alt+Left) calls `close`. Returns the remover. */
  pushLayer(close: () => void): () => void {
    const entry = { close };
    this.layers = [...this.layers, entry];
    this.layersChanged = ++this.changes;
    return () => {
      this.layers = this.layers.filter((l) => l !== entry);
      this.layersChanged = ++this.changes;
    };
  }

  /** How many times back can go: open layers, plus one to go home from another tab. */
  depth(): number {
    void this.layersChanged;
    return this.layers.length + (this.tab === 'home' ? 0 : 1);
  }

  /** Goes back one step; false when there is nothing to close (Android then sends the app to the background). */
  back(): boolean {
    const top = this.layers.at(-1);
    if (top) {
      this.layers = this.layers.slice(0, -1);
      this.layersChanged = ++this.changes;
      top.close();
      return true;
    }
    if (this.tab !== 'home') {
      this.selectTab('home');
      return true;
    }
    return false;
  }
}

export const ui = new Ui();
