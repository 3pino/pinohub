// The 3pino Works apps of the アプリ screen: the list, the beta switch and the install under way.
// Kept here, not in the screen, so that going to another tab and back shows the same list (not an
// empty one, with the beta switch off until it is read again) and an install keeps its 「インストール中」.
import { installErrorText, keepLatest } from './apps';
import { errorText } from './errors';
import { isAndroid, native, type CatalogApp, type ShizukuStatus } from './native';
import { ui } from './ui.svelte';

class CatalogState {
  shizuku = $state<ShizukuStatus | null>(null);
  apps = $state<CatalogApp[]>([]);
  /** Pre-releases count as the latest too. Null until read (the switch waits). */
  beta = $state<boolean | null>(null);
  checking = $state(false);
  /** The app being installed (one at a time). */
  installing = $state<string | null>(null);

  async loadShizuku(): Promise<void> {
    if (!isAndroid) return;
    try {
      this.shizuku = await native.shizukuStatus();
    } catch (e) {
      ui.toast(errorText(e), 'error');
    }
  }

  async loadApps(checkLatest: boolean): Promise<void> {
    if (checkLatest) this.checking = true;
    try {
      const r = await native.catalog(checkLatest);
      this.beta = r.beta;
      this.apps = checkLatest ? r.apps : keepLatest(r.apps, this.apps);
    } catch (e) {
      ui.toast(errorText(e), 'error');
    } finally {
      if (checkLatest) this.checking = false;
    }
  }

  async setBeta(on: boolean): Promise<void> {
    const before = this.beta;
    this.beta = on;
    try {
      await native.setBeta(on);
      await this.loadApps(true);
    } catch (e) {
      this.beta = before;
      ui.toast(errorText(e), 'error');
    }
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
