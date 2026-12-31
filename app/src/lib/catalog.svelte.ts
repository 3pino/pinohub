// The apps of the アプリ screen that are installed and updated (the 3pino Works apps and, on Android, the companion
// apps): the list, the beta switch and the install under way.
// Kept here, not in the screen, so that going to another tab and back shows the same list (not an
// empty one, with the beta switch off until it is read again) and an install keeps its 「インストール中」.
import {
  isCheckDue,
  tauriRestartPlugin,
  UPDATE_CHECK_FOCUS_GAP_MS,
  UPDATE_CHECK_INTERVAL_MS,
  UPDATE_WATCH_TICK_MS,
} from '@3pino/app-kit-web/updater';
import { getItem, setItem } from '@3pino/app-kit-web/core/storage';
import { appAction, INSTALL_NOTICE_TEXT, installErrorText, keepLatest, withInstalled, type AppUpdateResult } from './apps';
import { errorText } from './errors';
import {
  isAndroid,
  native,
  type AppWork,
  type BatchInstallResult,
  type CatalogApp,
  type InstallNotice,
  type InstallOptions,
  type InstallPhase,
  type ShizukuStatus,
} from './native';
import { ui } from './ui.svelte';
import { CONFIRM_TITLE, INSTALL_WAIT_STEP_MS, saveScreen, workLines } from './updateWork';
import { WORKS_APPS } from './worksApps';

/** When the latest versions were last read by the watch (localStorage). */
export const CATALOG_CHECKED_AT_KEY = 'pinohub.catalogCheckedAt';

/** A toast for each thing left to the user, once however many apps need it; it stays longer, as it asks for an action. */
function toastNotices(notices: InstallNotice[]): void {
  for (const notice of new Set(notices)) {
    ui.toast(INSTALL_NOTICE_TEXT[notice], 'info', undefined, 10_000);
  }
}

const noticesOf = (results: BatchInstallResult[]) => results.flatMap((r) => (r.ok && r.notice ? [r.notice] : []));

/** Pinohub's own update went in and the app is ending for it (a PC says so): its row stays in progress. */
const closesApp = (r: BatchInstallResult, restarting?: boolean) => r.id === 'pinohub' && r.ok && (isAndroid || !!restarting);

/** The row of an app that left something to the user. */
const noticeResult = (notice: InstallNotice): AppUpdateResult => ({ ok: true, warn: true, text: INSTALL_NOTICE_TEXT[notice] });

/** What stays on an app's row after an install; null: nothing (also when the user cancelled it). */
function rowResult(r: BatchInstallResult): AppUpdateResult | null {
  if (r.ok) return r.notice ? noticeResult(r.notice) : null;
  return r.code === 'cancelled' ? null : { ok: false, text: installErrorText(r.code, r.message) };
}

/** The question before this one. */
let question: Promise<unknown> = Promise.resolve();

/**
 * One question at a time: the installs of 「すべて更新」 run side by side on Android, and a new dialog closes the one
 * before it.
 */
function askInTurn(title: string, body: string): Promise<boolean> {
  const answer = question.then(() => ui.confirm({ title, body, okLabel: '更新' }));
  question = answer.catch(() => {});
  return answer;
}

/** Asks before an update interrupts work. */
const askInterrupt = (apps: AppWork[]) => askInTurn(CONFIRM_TITLE, workLines(apps).join('\n'));

/** Android: asks before an app that cannot save is updated all the same. */
const askUnsaved = (name: string) =>
  askInTurn('保存せずに更新しますか？', `${name} の入力中の内容を保存できません。更新すると、未送信の内容が失われることがあります。`);

/** Asks about the work that updating the apps would interrupt, once for all of them; null when the user cancels. */
async function confirmWork(ids: string[]): Promise<InstallOptions | null> {
  // Unknown: the install asks before it interrupts anything
  const work = await native.updateWork(ids).catch(() => []);
  if (work.length > 0 && !(await askInterrupt(work))) return null;
  return { confirmed: Object.fromEntries(work.map((a) => [a.id, a.mark])), ask: askInterrupt, askUnsaved };
}

class CatalogState {
  shizuku = $state<ShizukuStatus | null>(null);
  apps = $state<CatalogApp[]>([]);
  /** Pre-releases count as the latest too. Null until read (the switch waits). */
  beta = $state<boolean | null>(null);
  checking = $state(false);
  /** Active installs and their phase (`downloading`, `waiting`, `installing`), keyed by app id. */
  jobs = $state<Record<string, InstallPhase>>({});
  /** Last failure or restart-required notice per app id, kept visible until the user checks again or retries. */
  results = $state<Record<string, AppUpdateResult>>({});
  /** True while at least one app is being installed or updated. */
  installing = $derived(Object.keys(this.jobs).length > 0);
  /** True while Pinohub itself is updating (installing it closes or restarts the app). */
  selfUpdating = $derived('pinohub' in this.jobs);
  /** The latest versions have been read once (until then, no app counts as having an update). */
  checked = $state(false);
  /** How many installed apps have a newer version (the Apps tab's badge, a PC's taskbar). */
  updates = $derived(this.apps.filter((a) => appAction(a) === 'update').length);
  /** Moves on when the beta switch changes: a read that began before it answers for the old choice, and is dropped. */
  private generation = 0;
  /** A check was asked for while one ran: one more follows it. */
  private again = false;
  private pollTimer: ReturnType<typeof setInterval> | null = null;
  private polling = false;
  private statusSeq = 0;
  /** The number of each app's last job: what answers for an earlier one is ignored. */
  private jobSeq: Record<string, number> = {};
  /** The installs that ended well, in order: a read that began before one may answer with the version from before it. */
  private ended: { id: string; version: string }[] = [];
  /** The apps whose work is being looked at or asked about: their button does nothing until then. */
  private asking = new Set<string>();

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
    const since = this.ended.length;
    try {
      const r = await native.catalog(checkLatest);
      // The switch changed meanwhile: this answer would turn it back, and a newer read follows
      if (generation !== this.generation) return;
      this.beta = r.beta;
      let apps = checkLatest ? r.apps : keepLatest(r.apps, this.apps);
      // An install that ended while this read ran may be missing from its answer
      for (const e of this.ended.slice(since)) apps = withInstalled(apps, e.id, e.version);
      this.apps = apps;
      if (checkLatest) this.checked = true;
    } catch (e) {
      if (!quiet) ui.toast(errorText(e), 'error');
    }
  }

  /** A PC: the switch may have been changed in settings.jsonc. */
  async followBeta(): Promise<void> {
    if (this.beta === null) return;
    try {
      const { beta } = await native.catalog(false);
      if (beta === this.beta) return;
      // A read that began before the change answers for the old choice
      this.generation++;
      this.beta = beta;
    } catch {
      return;
    }
    await this.loadApps(true, { quiet: true });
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

  private syncPolling(): void {
    const hasJobs = Object.keys(this.jobs).length > 0;
    if (hasJobs && this.pollTimer === null) {
      this.pollTimer = setInterval(() => void this.pollStatus(), 250);
    } else if (!hasJobs && this.pollTimer !== null) {
      clearInterval(this.pollTimer);
      this.pollTimer = null;
    }
  }

  /** Asks the backend for each active install's current phase, and for the apps of a batch that have ended. */
  async pollStatus(): Promise<void> {
    if (this.polling || !this.installing) return;
    this.polling = true;
    const seq = ++this.statusSeq;
    try {
      const r = await native.installStatus();
      for (const [id, phase] of Object.entries(r.states)) {
        // Ignore entries that already finished or were restarted after this poll began
        if (!(id in this.jobs) || (this.jobSeq[id] ?? 0) > seq) continue;
        if (this.jobs[id] !== phase) this.jobs[id] = phase;
      }
      // A PC answers a batch only once all of it is over: the apps that have ended before that are shown now
      for (const result of r.done ?? []) {
        if (!(result.id in this.jobs) || (this.jobSeq[result.id] ?? 0) > seq) continue;
        this.recordResult(result);
        delete this.jobs[result.id];
      }
      this.syncPolling();
    } catch {
      // Status polling is best-effort; the install call itself reports failures.
    } finally {
      this.polling = false;
    }
  }

  private recordResult(r: BatchInstallResult): void {
    if (r.ok) {
      // The row shows the new version from now on. Else it would show 更新 until the list is read again, which on
      // Android does not happen when Pinohub's own update follows. Pinohub's entry stays the version that runs
      if (r.id !== 'pinohub') {
        this.ended.push({ id: r.id, version: r.version });
        this.apps = withInstalled(this.apps, r.id, r.version);
      }
    }
    this.showRow(r);
  }

  private showRow(r: BatchInstallResult): void {
    const row = rowResult(r);
    if (row) this.results[r.id] = row;
    else delete this.results[r.id];
  }

  private async confirmFor(apps: CatalogApp[]): Promise<InstallOptions | null> {
    for (const app of apps) this.asking.add(app.id);
    try {
      return await confirmWork(apps.map((a) => a.id));
    } finally {
      for (const app of apps) this.asking.delete(app.id);
    }
  }

  /**
   * Android, Pinohub's own update: it ends every install under way, so it waits for them, then the screen saves what it
   * shows.
   */
  private async saveForOwnUpdate(): Promise<void> {
    const others = () => Object.keys(this.jobs).some((id) => id !== 'pinohub');
    if (others()) this.jobs.pinohub = 'waiting';
    while (others()) await new Promise((resolve) => setTimeout(resolve, INSTALL_WAIT_STEP_MS));
    await saveScreen(tauriRestartPlugin);
  }

  private async runSingle(
    app: CatalogApp,
    options: InstallOptions,
    opts: { quiet?: boolean; refresh?: boolean; results?: BatchInstallResult[] } = {},
  ): Promise<BatchInstallResult> {
    delete this.results[app.id];
    this.jobSeq[app.id] = ++this.statusSeq;
    this.jobs[app.id] = 'downloading';
    this.syncPolling();
    let result: BatchInstallResult;
    let closing = false;
    try {
      const own = isAndroid && app.id === 'pinohub';
      const r = await native.installApp(
        app.id,
        own ? { ...options, save: () => this.saveForOwnUpdate(), results: opts.results ?? [] } : options,
      );
      if (r.ok) {
        result = { id: app.id, ok: true, version: r.version, notice: r.notice };
        if (!opts.quiet) {
          ui.toast(`${app.name} v${r.version} をインストールしました`);
          toastNotices(noticesOf([result]));
        }
      } else {
        result = { id: app.id, ok: false, code: r.code, message: r.message };
        if (!opts.quiet && r.code !== 'cancelled') ui.toast(installErrorText(r.code, r.message), 'error');
      }
      this.recordResult(result);
      closing = closesApp(result, r.restarting);
    } catch (e) {
      const msg = errorText(e);
      result = { id: app.id, ok: false, code: 'install_failed', message: msg };
      this.results[app.id] = { ok: false, text: msg };
      if (!opts.quiet) ui.toast(msg, 'error');
    } finally {
      if (closing) this.jobs[app.id] = 'installing';
      else delete this.jobs[app.id];
      this.syncPolling();
      if (opts.refresh !== false) {
        await this.loadApps(false);
        if (Object.keys(this.jobs).length === 0) await this.loadApps(true);
      }
    }
    return result;
  }

  /**
   * A PC: how installs ended whose answer no screen got (Pinohub restarted for its own update, or the window was
   * closed). Each is shown once.
   */
  async showLeftResults(): Promise<void> {
    const [results, notices] = await Promise.all([
      native.takeInstallResults().catch((): BatchInstallResult[] => []),
      native.takeInstallNotices().catch((): Record<string, InstallNotice> => ({})),
    ]);
    // What a job of this window is doing is newer
    const left = results.filter((r) => !(r.id in this.jobs));
    for (const r of left) this.showRow(r);
    for (const [id, notice] of Object.entries(notices)) this.results[id] = noticeResult(notice);
    this.toastBatchSummary([], left);
    toastNotices([...noticesOf(left), ...Object.values(notices)]);
  }

  /** Clears the per-app result notices (called when the user presses 確認). */
  clearResults(): void {
    this.results = {};
  }

  /** Installs or updates; runs on while the screen is closed (the result comes as a toast). */
  async install(app: CatalogApp): Promise<void> {
    if (app.id in this.jobs || this.asking.has(app.id)) return;
    const options = await this.confirmFor([app]);
    if (options) await this.runSingle(app, options);
  }

  private toastBatchSummary(targets: CatalogApp[], all: BatchInstallResult[]): void {
    const results = all.filter((r) => r.ok || r.code !== 'cancelled');
    if (results.length === 0) return;
    const okList = results.filter((r) => r.ok);
    const failList = results.filter((r) => !r.ok);
    if (results.length === 1) {
      const only = results[0];
      const name = targets.find((a) => a.id === only.id)?.name ?? WORKS_APPS[only.id]?.name ?? only.id;
      if (only.ok) ui.toast(`${name} v${only.version} をインストールしました`);
      else ui.toast(installErrorText(only.code, only.message), 'error');
      return;
    }
    if (failList.length === 0) {
      ui.toast(`${okList.length} 件のアプリを更新しました`);
      return;
    }
    ui.toast(`${okList.length} 件成功、${failList.length} 件失敗しました`, 'error');
  }

  /**
   * Updates all given apps, skipping duplicates and apps already running.
   * On desktop, delegates to `install_apps` so Linux `.deb` packages share one `pkexec dpkg -i` call.
   * On Android, runs non-self apps concurrently (Shizuku queues only `pm install`) and runs Pinohub last.
   */
  async updateAll(targets: CatalogApp[]): Promise<void> {
    const seen = new Set<string>();
    const filtered = targets.filter((a) => {
      if (seen.has(a.id) || a.id in this.jobs || this.asking.has(a.id)) return false;
      seen.add(a.id);
      return true;
    });
    if (filtered.length === 0) return;
    const options = await this.confirmFor(filtered);
    if (!options) return;

    if (isAndroid) {
      const others = filtered.filter((a) => a.id !== 'pinohub');
      const self = filtered.find((a) => a.id === 'pinohub');
      if (self) {
        // It goes last: until then its row says that it waits, as in a PC's batch
        delete this.results[self.id];
        this.jobs[self.id] = 'waiting';
        this.syncPolling();
      }
      const results: BatchInstallResult[] = await Promise.all(
        others.map((a) => this.runSingle(a, options, { quiet: true, refresh: false })),
      );
      let finalResults: BatchInstallResult[] = results;
      if (self) {
        const failed = results.filter((r) => !r.ok);
        let selfResult: BatchInstallResult;
        if (failed.length === 0) {
          selfResult = await this.runSingle(self, options, { quiet: true, refresh: false, results });
        } else {
          // Only cancelled ones: as on a PC, Pinohub's own update is left out with them, and nothing is said
          selfResult = failed.every((r) => !r.ok && r.code === 'cancelled')
            ? { id: self.id, ok: false, code: 'cancelled', message: '' }
            : {
                id: self.id,
                ok: false,
                code: 'skipped',
                message: '他のアプリの更新に失敗したため、Pinohub の更新を中止しました',
              };
          delete this.jobs[self.id];
          this.syncPolling();
          this.recordResult(selfResult);
        }
        finalResults = [...results, selfResult];
      }
      this.toastBatchSummary(filtered, finalResults);
      await this.loadApps(false);
      if (Object.keys(this.jobs).length === 0) await this.loadApps(true);
      return;
    }

    const started: Record<string, number> = {};
    for (const app of filtered) {
      delete this.results[app.id];
      started[app.id] = this.jobSeq[app.id] = ++this.statusSeq;
      this.jobs[app.id] = 'downloading';
    }
    this.syncPolling();
    // An app that ended before the batch's answer (pollStatus) may have been started again: that job is not the batch's
    const ofThisBatch = (id: string) => id in started && this.jobSeq[id] === started[id];
    let closing = false;
    try {
      const { results, restarting } = await native.installApps(filtered.map((a) => a.id), options);
      for (const r of results) {
        if (ofThisBatch(r.id)) this.recordResult(r);
      }
      closing = results.some((r) => closesApp(r, restarting));
      this.toastBatchSummary(filtered, results);
      toastNotices(noticesOf(results));
    } catch (e) {
      const msg = errorText(e);
      for (const app of filtered) {
        if (ofThisBatch(app.id) && app.id in this.jobs) this.results[app.id] = { ok: false, text: msg };
      }
      ui.toast(msg, 'error');
    } finally {
      for (const app of filtered) {
        if (!ofThisBatch(app.id)) continue;
        if (closing && app.id === 'pinohub') this.jobs[app.id] = 'installing';
        else delete this.jobs[app.id];
      }
      this.syncPolling();
      await this.loadApps(false);
      if (Object.keys(this.jobs).length === 0) await this.loadApps(true);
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
