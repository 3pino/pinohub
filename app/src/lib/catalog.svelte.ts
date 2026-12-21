// The 3pino Works apps of the アプリ screen: the list, the beta switch and the install under way.
// Kept here, not in the screen, so that going to another tab and back shows the same list (not an
// empty one, with the beta switch off until it is read again) and an install keeps its 「インストール中」.
import { isCheckDue, UPDATE_CHECK_FOCUS_GAP_MS, UPDATE_CHECK_INTERVAL_MS, UPDATE_WATCH_TICK_MS } from '@3pino/app-kit-web/updater';
import { getItem, setItem } from '@3pino/app-kit-web/core/storage';
import { appAction, installErrorText, keepLatest } from './apps';
import { errorText } from './errors';
import { isAndroid, native, type CatalogApp, type ShizukuStatus } from './native';
import { ui } from './ui.svelte';

/** When the latest versions were last read by the watch (localStorage). */
export const CATALOG_CHECKED_AT_KEY = 'pinohub.catalogCheckedAt';

class CatalogState {
  shizuku = $state<ShizukuStatus | null>(null);
  apps = $state<CatalogApp[]>([]);
  /** Pre-releases count as the latest too. Null until read (the switch waits). */
  beta = $state<boolean | null>(null);
  checking = $state(false);
  /** The app being installed (one at a time). */
  installing = $state<string | null>(null);
  /** The latest versions have been read once (until then, no app counts as having an update). */
  checked = $state(false);
  /** How many installed apps have a newer version (the Apps tab's badge, a PC's taskbar). */
  updates = $derived(this.apps.filter((a) => appAction(a) === 'update').length);
  /** Moves on when the beta switch changes: a read that began before it answers for the old choice, and is dropped. */
  private generation = 0;
  /** A check was asked for while one ran: one more follows it. */
  private again = false;

  async loadShizuku(): Promise<void> {
    if (!isAndroid) return;
    try {
      this.shizuku = await native.shizukuStatus();
    } catch (e) {
      ui.toast(errorText(e), 'error');
    }
  }

  /**
   * Reads the list; with [checkLatest] also the latest versions (seconds of network). The switch and the installed
   * versions are read first when they are not there yet, so the switch does not show off while the check runs.
   * [quiet]: a check in the background, whose failure shows nothing.
   */
  async loadApps(checkLatest: boolean, opts: { quiet?: boolean } = {}): Promise<void> {
    if (!checkLatest) return this.read(false, opts.quiet);
    if (this.checking) {
      this.again = true;
      return;
    }
    this.checking = true;
    try {
      if (this.beta === null) await this.read(false, opts.quiet);
      do {
        this.again = false;
        await this.read(true, opts.quiet);
      } while (this.again);
    } finally {
      this.checking = false;
    }
  }

  private async read(checkLatest: boolean, quiet = false): Promise<void> {
    const generation = this.generation;
    try {
      const r = await native.catalog(checkLatest);
      // The switch changed meanwhile: this answer would turn it back, and a newer read follows
      if (generation !== this.generation) return;
      this.beta = r.beta;
      this.apps = checkLatest ? r.apps : keepLatest(r.apps, this.apps);
      if (checkLatest) this.checked = true;
    } catch (e) {
      if (!quiet) ui.toast(errorText(e), 'error');
    }
  }

  async setBeta(on: boolean): Promise<void> {
    const before = this.beta;
    this.generation++;
    this.beta = on;
    try {
      await native.setBeta(on);
    } catch (e) {
      this.beta = before;
      ui.toast(errorText(e), 'error');
    }
    // A read that began before the choice was saved answers for the old one too: read again
    this.generation++;
    await this.loadApps(true);
  }

  /** Installs or updates; runs on while the screen is closed (the result comes as a toast). */
  async install(app: CatalogApp): Promise<void> {
    if (this.installing) return;
    this.installing = app.id;
    try {
      const r = await native.installApp(app.id);
      if (r.ok) ui.toast(`${app.name} v${r.version} をインストールしました`);
      else ui.toast(installErrorText(r.code, r.message), 'error');
    } catch (e) {
      ui.toast(errorText(e), 'error');
    } finally {
      this.installing = null;
      await this.loadApps(false).then(() => this.loadApps(true));
    }
  }
}

export const catalog = new CatalogState();

/**
 * Reads the latest versions in the background as often as Pinohub's own update check (app-kit-web's
 * startUpdateWatch): at the start, every 6 hours, and when the window comes back after an hour. Returns the stop.
 */
export function startCatalogWatch(now: () => number = Date.now): () => void {
  const run = (gapMs: number) => {
    const raw = getItem(CATALOG_CHECKED_AT_KEY);
    const last = raw === null ? NaN : Number(raw);
    if (!isCheckDue(now(), Number.isFinite(last) ? last : null, gapMs)) return;
    if (catalog.checking || catalog.installing) return;
    setItem(CATALOG_CHECKED_AT_KEY, String(now()));
    void catalog.loadApps(true, { quiet: true });
  };
  // At the start always (the window and its list are new)
  run(0);
  const timer = setInterval(() => run(UPDATE_CHECK_INTERVAL_MS), UPDATE_WATCH_TICK_MS);
  const onVisible = () => {
    if (document.visibilityState === 'visible') run(UPDATE_CHECK_FOCUS_GAP_MS);
  };
  document.addEventListener('visibilitychange', onVisible);
  window.addEventListener('focus', onVisible);
  return () => {
    clearInterval(timer);
    document.removeEventListener('visibilitychange', onVisible);
    window.removeEventListener('focus', onVisible);
  };
}
