import type { NamedSetting } from '@3pino/app-kit-web/android';
import { onForeground } from '@3pino/app-kit-web/core/foreground';
import { native } from './native';

class Permissions {
  needed = $state<NamedSetting[]>([]);
  missing = $state<NamedSetting[]>([]);
  private latest = 0;

  async refresh(): Promise<void> {
    const run = ++this.latest;
    try {
      const { needed, missing } = await native.permissions();
      if (run !== this.latest) return;
      this.needed = needed;
      this.missing = missing;
    } catch {
      // Keep what was read
    }
  }

  /** `onopen`: called when a permission notice opened the screen. */
  start(onopen: () => void): () => void {
    const read = () => {
      if (document.visibilityState !== 'visible') return;
      void this.refresh();
      void native
        .takePermissionRequest()
        .then((requested) => requested && onopen())
        .catch(() => {});
    };
    read();
    return onForeground(read);
  }
}

export const permissions = new Permissions();
