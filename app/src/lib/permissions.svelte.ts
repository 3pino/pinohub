// Android: the permissions the features in use need, and those missing (the Settings tab's mark and the settings' list).
// The core also tells them with notices while the screen is away (development/permissions.md).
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

  /** Reads now and whenever the screen comes to the front. `onopen`: a permission notice opened it. */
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
