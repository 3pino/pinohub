// The sync folders as the Rust tells them: read at the start and on every `pinohub://sync` (the navigation bar's
// number and the Sync screens). Android's Rust is in the core's process, which tells nothing: the view is read now and
// then while the screen shows. What the server says of all folders is asked while the Sync screens are open.
import { errorText } from './errors';
import { isAndroid, native } from './native';
import type { JoinChoice, Place, ServerView, SyncView } from './sync';

/** A folder being added or downloaded: kept while another screen (the share's folders) is in front of it. */
export interface Setup {
  /** The folder of this device. */
  place: Place | null;
  /** Under the share's `public/`. */
  path: string;
  /** The path was picked: another folder of this device does not change it. */
  named: boolean;
  /** Whose content is taken where the two sides differ. */
  choice: JoinChoice;
  /** What no device synchronises, once chosen here; null: as the folder of the share has it. */
  all: string[] | null;
  /** What this device leaves out besides. */
  here: string[];
}

/** Android: how often the view is read while the screen shows and there are folders. */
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

  /** Starts the screen of a new folder, or of a download of the server folder at `path`. */
  begin(path = '') {
    this.setup = { ...blank(), path, named: path !== '' };
  }

  /** Asks the server again; an older answer does not replace a newer one. */
  async askServer(): Promise<void> {
    const mine = ++this.asked;
    const server = await native.syncServer();
    if (mine === this.asked) this.server = server;
  }

  /** Follows the changes; returns the stopper. */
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
