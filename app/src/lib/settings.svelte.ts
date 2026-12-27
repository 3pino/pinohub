// The stored settings of the hub, loaded once and saved as a whole (both settings pages edit parts of it).
import { errorText } from './errors';
import { hub } from './hub.svelte';
import { isAndroid, native, type HubSettings } from './native';
import { showError } from './showError';
import { ui } from './ui.svelte';

/** `next`, a change of `base`, made to `fresh`: what the change does not touch stays as in `fresh`. */
function onto(fresh: HubSettings, base: HubSettings, next: HubSettings): HubSettings {
  const changed = Object.entries(next).filter(([key, value]) => value !== base[key as keyof HubSettings]);
  return { ...fresh, ...Object.fromEntries(changed) };
}

class SettingsStore {
  value = $state<HubSettings | null>(null);
  saving = $state(false);
  /** Grows when settings changed outside the screen are read: a form that holds a copy takes them again. */
  revision = $state(0);
  private unreadable = false;

  async load(): Promise<void> {
    try {
      this.value = await native.getSettings();
    } catch (e) {
      ui.toast(errorText(e), 'error');
    }
  }

  /** Android: takes in what changed in the shared copy of the settings file (`.3pino-works/pinohub/`). */
  async takeFileChanges(): Promise<void> {
    if (!isAndroid) return;
    try {
      const { changed, unreadable } = await native.syncSettings();
      if (unreadable && !this.unreadable) ui.toast('設定ファイルを読み込めません', 'error');
      this.unreadable = unreadable;
      if (!changed) return;
      if (this.value) {
        await this.load();
        this.revision++;
      }
      void hub.refresh();
    } catch {
      // The core does not answer: asked again when the screen is shown next
    }
  }

  /** Saves `next`; a running service restarts with it. Returns whether it was saved. */
  async save(next: HubSettings, opts: { quiet?: boolean } = {}): Promise<boolean> {
    this.saving = true;
    try {
      // The file may have changed since `value` was read: only what this save changes goes over it
      const base = this.value;
      await this.takeFileChanges();
      const reread = !!base && !!this.value && this.value !== base;
      if (reread) next = onto(this.value!, base!, next);
      const { restarted } = await native.setSettings(next);
      // A copy: a form keeps editing what it passed
      this.value = { ...next };
      // The forms took the file's values before this save: now with what it changed
      if (reread) this.revision++;
      if (!opts.quiet) ui.toast(restarted ? '保存しました（再起動中）' : '保存しました');
      void hub.refresh();
      return true;
    } catch (e) {
      showError(e);
      return false;
    } finally {
      this.saving = false;
    }
  }
}

export const settings = new SettingsStore();
