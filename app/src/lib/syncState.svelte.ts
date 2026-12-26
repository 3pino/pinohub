// The sync folders as the PC's Rust tells them: read at the start and on every `pinohub://sync` (the navigation
// bar's number and the Sync screens).
import { errorText } from './errors';
import { native } from './native';
import type { SyncView } from './sync';

class SyncStore {
  view = $state<SyncView | null>(null);
  error = $state<string | null>(null);
  /** Counts the changes told, for the screens which read more than the view. */
  revision = $state(0);
  private inFlight = false;
  private again = false;

  /** Follows the changes; returns the stopper. */
  start(): () => void {
    let stopped = false;
    let unlisten: (() => void) | undefined;
    void import('@tauri-apps/api/event')
      .then(({ listen }) =>
        listen('pinohub://sync', () => {
          this.revision++;
          void this.refresh();
        }),
      )
      .then((stop) => {
        if (stopped) stop();
        else unlisten = stop;
      })
      .catch(() => {});
    const onVisible = () => {
      if (document.visibilityState === 'visible') void this.refresh();
    };
    document.addEventListener('visibilitychange', onVisible);
    void this.refresh();
    return () => {
      stopped = true;
      unlisten?.();
      document.removeEventListener('visibilitychange', onVisible);
    };
  }

  async refresh(): Promise<void> {
    // A change told while reading is read once more
    if (this.inFlight) {
      this.again = true;
      return;
    }
    this.inFlight = true;
    try {
      do {
        this.again = false;
        this.view = await native.syncStatus();
        this.error = null;
      } while (this.again);
    } catch (e) {
      this.error = errorText(e);
    } finally {
      this.inFlight = false;
    }
  }
}

export const sync = new SyncStore();
