// The resident service's live state, polled while the screen is visible. A PC has no service to show: only the
// connection to the server.
import { tailnetNames } from './devices';
import { errorText } from './errors';
import { isAndroid, native, type CompanionApp, type HubStatus, type ServerStatus, type TunnelStatus } from './native';

const POLL_MS = 3000;

class HubState {
  status = $state<HubStatus | null>(null);
  apps = $state<CompanionApp[]>([]);
  error = $state<string | null>(null);
  /** A PC: the connection to the server (Android has it in `status`). */
  private pcServer = $state<ServerStatus | null>(null);
  /** A PC: the tailnet core pinohub runs (Android has it in `status`). */
  pcTunnel = $state<TunnelStatus | null>(null);
  private timer: ReturnType<typeof setTimeout> | null = null;
  private running = false;
  private inFlight = false;

  /** The connection to 3pino Works Server; null until read. */
  get server(): ServerStatus | null {
    return isAndroid ? (this.status?.server ?? null) : this.pcServer;
  }

  /** The names of the tailnet's devices; null while not connected. */
  get tailnetNames(): string[] | null {
    if (isAndroid) {
      const t = this.status?.tailscale;
      return t && t.state === 'Running' && !t.error ? tailnetNames(t.selfDns, t.peers) : null;
    }
    const t = this.pcTunnel;
    return t?.state === 'running' ? tailnetNames(t.selfDns, t.peers) : null;
  }

  /** Starts polling; returns the stopper. Pauses while the page is hidden. */
  start(): () => void {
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
    if (this.inFlight) return;
    this.inFlight = true;
    if (this.timer) clearTimeout(this.timer);
    try {
      if (isAndroid) {
        const [status, apps] = await Promise.all([native.status(), native.companionApps()]);
        this.status = status;
        this.apps = apps;
      } else {
        [this.pcServer, this.pcTunnel] = await Promise.all([native.serverStatus(), native.tunnelStatus()]);
      }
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
