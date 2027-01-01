// Android's Rust is in the sync's process, which tells the screen nothing: there the view is read now and then while
// the screen shows, elsewhere on every `pinohub://sync`.
import { errorText } from './errors';
import { isAndroid, native } from './native';
import type { JoinChoice, Place, ServerView, SyncView } from './sync';

/** Kept here while another screen (the share's folders) is in front of it. */
export interface Setup {
  place: Place | null;
  /** Under the share's `public/`. */
  path: string;
  /** The path was picked: another folder of this device does not change it. */
  named: boolean;
  choice: JoinChoice;
  /** What no device synchronises, once chosen here; null: as the folder of the share has it. */
  all: string[] | null;
  /** Left out on this device only. */
  here: string[];
}

const READ_EVERY = 2000;

const blank = (): Setup => ({ place: null, path: '', named: false, choice: 'download', all: null, here: [] });

class SyncStore {
  view = $state<SyncView | null>(null);
  error = $state<string | null>(null);
  /** Counts the changes told, for the screens which read more than the view. */
  revision = $state(0);
  /** null: not asked yet. */
  server = $state<ServerView | null>(null);
  setup = $state<Setup>(blank());
  private inFlight = false;
  private again = false;
  private asked = 0;

  /** `path`: of the server folder to download; "": a new folder. */
  begin(path = '') {
    this.setup = { ...blank(), path, named: path !== '' };
  }

  /** An older answer does not replace a newer one. */
  async askServer(): Promise<void> {
    const mine = ++this.asked;
    const server = await native.syncServer();
    if (mine === this.asked) this.server = server;
  }

  start(): () => void {
    if (isAndroid) return this.follow();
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

  private follow(): () => void {
    // Without a folder only the screen's own actions change anything, and they read it themselves
    const read = () => {
      if (document.visibilityState === 'visible' && (this.view?.folders.length || this.error)) void this.refresh();
    };
    const onVisible = () => {
      if (document.visibilityState === 'visible') void this.refresh();
    };
    const often = setInterval(read, READ_EVERY);
    document.addEventListener('visibilitychange', onVisible);
    void this.refresh();
    return () => {
      clearInterval(often);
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
        const view = await native.syncStatus();
        // Android: nothing else tells of a change
        if (isAndroid && JSON.stringify(view) !== JSON.stringify(this.view)) this.revision++;
        this.view = view;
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
