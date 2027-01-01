import { TabUi } from '@3pino/app-kit-web/shell';
import type { Shared } from './clips';
import type { ChangedFile, HistoryEntry } from './sync';

export type Tab = 'home' | 'clips' | 'sync' | 'apps' | 'settings';
/** Each is opened from the one before. `share`: choosing where a new folder is on the share. `download`: a folder of
 *  the server onto this device. */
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
/** `tunnel`: Android's tailnet and proxy; a PC's tailnet core. */
export type SettingsSub = 'tunnel' | 'adguard' | 'server' | 'diag' | 'theme';
export type OnboardingStep = 'welcome' | 'android' | 'shizuku' | 'adguardVpn' | 'adguard' | 'login' | 'server' | 'start';

class Ui extends TabUi<Tab> {
  settingsSub = $state<SettingsSub | null>(null);
  /** The list's child first. */
  syncPages = $state<SyncPage[]>([]);
  onboarding = $state<'first' | 'again' | null>(null);
  /** null: the first. */
  onboardingStep = $state<OnboardingStep | null>(null);
  /** From `pinohub://setup`; it waits here until the user decides. */
  pendingServer = $state<string | null>(null);
  shared = $state<Shared | null>(null);
  displayDialog = $state(false);
  /** It opens on its own only once per launch (the status may still say "not done" for a moment after it). */
  onboardingOpened = false;
  /** Cleared by the settings page once it has opened the rows of the missing permissions. */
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

  openOnboarding(step: OnboardingStep | null = null) {
    this.onboardingStep = step;
    this.onboarding = 'again';
  }

  /** The user is asked before it is used. */
  offerServer(server: string) {
    this.pendingServer = server;
    this.openSettings('server');
  }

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
