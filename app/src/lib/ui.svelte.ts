import { TabUi } from '@3pino/app-kit-web/shell';
import type { Shared } from './clips';
import type { ChangedFile, HistoryEntry } from './sync';

export type Tab = 'home' | 'clips' | 'sync' | 'apps' | 'settings';
/** Sub-pages inside the sync tab, each opened from the one before. `id`: a sync folder. `add`: a new sync folder;
 *  `share`: choosing where it is on the share; `download`: a folder of the server onto this device;
 *  `appSettings`: 「開始」 of 「アプリの設定」. */
export type SyncPage =
  | { name: 'add' }
  | { name: 'share' }
  | { name: 'download'; id: string }
  | { name: 'appSettings' }
  | { name: 'folder'; id: string }
  | { name: 'exclude'; id: string | null; adding: boolean }
  | { name: 'conflicts'; id: string }
  | { name: 'conflict'; id: string; conflict: string }
  | { name: 'problems'; id: string }
  | { name: 'history'; id: string }
  | { name: 'files'; id: string }
  | { name: 'change'; id: string; change: string }
  | { name: 'diff'; id: string; entry: HistoryEntry; file: ChangedFile }
  | { name: 'versions'; id: string; path: string };
/** Sub-pages inside the settings tab. */
/** `tunnel`: Android's tailnet and proxy, a PC's tailnet core. `diag`: 診断ログ. */
export type SettingsSub = 'tunnel' | 'adguard' | 'server' | 'diag' | 'theme';
/** The steps of the first-run setup (Onboarding.svelte). */
export type OnboardingStep = 'welcome' | 'android' | 'shizuku' | 'adguardVpn' | 'adguard' | 'login' | 'server' | 'start';

/** Screen state: toasts, confirmations, the current tab and the back layers (the shared TabUi), plus pinohub's own pages. */
class Ui extends TabUi<Tab> {
  settingsSub = $state<SettingsSub | null>(null);
  /** The open sync sub-pages, the list's child first. */
  syncPages = $state<SyncPage[]>([]);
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
  /** Asked to show the missing permissions; the settings page opens their rows and takes it back. */
  permissionsRequested = $state(false);

  protected tabChanged(tab: Tab) {
    if (tab !== 'settings') this.settingsSub = null;
    if (tab !== 'sync') this.syncPages = [];
  }

  openSyncPage(page: SyncPage) {
    this.syncPages = [...this.syncPages, page];
  }

  closeSyncPage() {
    this.syncPages = this.syncPages.slice(0, -1);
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

  /** The settings' first page with the rows of the missing permissions. */
  showPermissions() {
    this.selectTab('settings');
    this.settingsSub = null;
    this.permissionsRequested = true;
  }

  openSettings(sub: SettingsSub) {
    this.selectTab('settings');
    this.settingsSub = sub;
  }
}

export const ui = new Ui('home');
