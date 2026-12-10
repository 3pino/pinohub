// The resident service's live state, polled while the screen is visible (Android only).
import { errorText } from './errors';
import { isAndroid, native, type CompanionApp, type HubStatus } from './native';

const POLL_MS = 3000;

class HubState {
  status = $state<HubStatus | null>(null);
  apps = $state<CompanionApp[]>([]);
  error = $state<string | null>(null);
  private timer: ReturnType<typeof setTimeout> | null = null;
  private running = false;
  private inFlight = false;

  /** Starts polling; returns the stopper. Pauses while the page is hidden. */
  start(): () => void {
    if (!isAndroid) return () => {};
    this.running = true;
    const onVisible = () => {
      if (document.visibilityState === 'visible') void this.refresh();
    };
    document.addEventListener('visibilitychange', onVisible);
    void this.refresh();
    return () => {
      this.running = false;
      if (this.timer) clearTimeout(this.timer);
      this.timer = null;
      document.removeEventListener('visibilitychange', onVisible);
    };
  }

  /** Reads the status (and the companion apps) now, then schedules the next read. */
  async refresh(): Promise<void> {
    if (!isAndroid || this.inFlight) return;
    this.inFlight = true;
    if (this.timer) clearTimeout(this.timer);
    try {
      const [status, apps] = await Promise.all([native.status(), native.companionApps()]);
      this.status = status;
      this.apps = apps;
      this.error = null;
    } catch (e) {
      this.error = errorText(e);
    } finally {
      this.inFlight = false;
      if (this.running && document.visibilityState === 'visible') {
        this.timer = setTimeout(() => void this.refresh(), POLL_MS);
      }
    }
  }
}

export const hub = new HubState();
