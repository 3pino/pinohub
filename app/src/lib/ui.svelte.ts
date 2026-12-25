import { TabUi } from '@3pino/app-kit-web/shell';
import type { Shared } from './clips';

export type Tab = 'home' | 'clips' | 'apps' | 'settings';
/** Sub-pages inside the settings tab. */
/** `tunnel`: Android's tailnet and proxy, a PC's tailnet core. `diag`: 診断ログ. */
export type SettingsSub = 'tunnel' | 'adguard' | 'server' | 'diag';
/** The steps of the first-run setup (Onboarding.svelte). */
export type OnboardingStep = 'welcome' | 'android' | 'shizuku' | 'adguardVpn' | 'adguard' | 'login' | 'server' | 'start';

/** Screen state: toasts, confirmations, the current tab and the back layers (the shared TabUi), plus pinohub's own pages. */
class Ui extends TabUi<Tab> {
  settingsSub = $state<SettingsSub | null>(null);
  /** The first-run setup, when it is shown: on its own the first time, or opened again from the settings. */
  onboarding = $state<'first' | 'again' | null>(null);
  /** The step it opens at (null: the first). */
  onboardingStep = $state<OnboardingStep | null>(null);
  /** A server address an app asked pinohub to use (`pinohub://setup`); it waits here until the user decides. */
  pendingServer = $state<string | null>(null);
  /** What another app shared to pinohub; the clips screen asks who it goes to. */
  shared = $state<Shared | null>(null);
  /** The dialog that makes a device the extra screen of another (DisplayDialog.svelte). */
  displayDialog = $state(false);
  /** It opens on its own only once per launch (the status may still say "not done" for a moment after it). */
  onboardingOpened = false;

  protected tabChanged(tab: Tab) {
    if (tab !== 'settings') this.settingsSub = null;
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
}

export const ui = new Ui('home');
