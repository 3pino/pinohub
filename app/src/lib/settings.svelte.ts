// The stored settings of the hub, loaded once and saved as a whole (both settings pages edit parts of it).
import { errorText } from './errors';
import { hub } from './hub.svelte';
import { native, type HubSettings } from './native';
import { showError } from './showError';
import { ui } from './ui.svelte';

class SettingsStore {
  value = $state<HubSettings | null>(null);
  saving = $state(false);

  async load(): Promise<void> {
    try {
      this.value = await native.getSettings();
    } catch (e) {
      ui.toast(errorText(e), 'error');
    }
  }

  /** Saves `next`; a running service restarts with it. Returns whether it was saved. */
  async save(next: HubSettings, opts: { quiet?: boolean } = {}): Promise<boolean> {
    this.saving = true;
    try {
      const { restarted } = await native.setSettings(next);
      this.value = next;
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
