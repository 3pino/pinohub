// Pinohub's own update: the work that an update would interrupt, as the confirmation before it says it, and what its
// update button does around the plugin.
import { isNewer } from '@3pino/app-kit-web/core/semver';
import type { RestartPlugin, Updater } from '@3pino/app-kit-web/updater';
import type { AppWork } from './native';

export const CONFIRM_TITLE = '中断して更新しますか？';

/** How often the installs of the apps screen are looked at while Pinohub's update waits for them. */
export const INSTALL_WAIT_STEP_MS = 1000;

/** One line for each app. */
export const workLines = (apps: AppWork[]) => apps.map((a) => `${a.name}: ${a.work.join('・')}`);

/** What Pinohub's update button needs to know of the rest of the device. */
export interface Others {
  /**
   * The work of the other apps that goes over Pinohub's tailnet. Android: also Pinohub's own work in its service, as
   * `pinohub` (its screen's plugin does not know it).
   */
  work: () => Promise<AppWork[]>;
  /** Whether the apps screen is installing something. */
  installing: () => Promise<boolean>;
  /** Linux: restarts Pinohub once that interrupts nothing but what `confirmed` names. */
  restartWhenClear: (confirmed: Record<string, string>) => Promise<void>;
  /** Android: the screen has saved, and the install follows. `confirmed`: the mark of Pinohub's service's work. */
  prepared?: (confirmed?: string) => Promise<void>;
}

/** The lines of the question in Pinohub's own button: its own work by itself, the others' under their names. */
const buttonLines = (apps: AppWork[]) =>
  apps.flatMap((a) =>
    a.id === 'pinohub' ? a.work.map((label) => ({ id: a.id, label })) : workLines([a]).map((label) => ({ id: a.id, label })),
  );

/**
 * For Pinohub's own update button. Its installer ends Pinohub (Windows), its `dpkg` would meet another one (Linux), and
 * Android ends what it installs when it replaces Pinohub: the installs of the apps screen go first. Its restart cuts its
 * tailnet, so the other apps' calls, sends and transfers over it are asked about with Pinohub's own work, under the
 * app's name. Those that start during the download are asked about before the install, as Pinohub's own are; those that
 * start later are waited for (a PC).
 */
export function withOthersWork(plugin: RestartPlugin, others: Others): RestartPlugin {
  /** The mark of each app's work that was asked about. */
  let asked = new Map<string, string>();

  /** The others' work that has not been asked about yet, as entries of a status. */
  async function fresh(): Promise<{ kind: string; label: string }[]> {
    const found = (await others.work().catch(() => [])).filter((a) => asked.get(a.id) !== a.mark);
    for (const a of found) asked.set(a.id, a.mark);
    return buttonLines(found).map(({ id, label }) => ({ kind: id, label }));
  }

  const installing = () => others.installing().catch(() => false);

  async function installsOver(): Promise<void> {
    while (await installing()) await new Promise((resolve) => setTimeout(resolve, INSTALL_WAIT_STEP_MS));
  }

  return {
    ...plugin,
    async status() {
      const own = await plugin.status();
      if (!own) return own;
      asked = new Map();
      return { ...own, work: [...own.work, ...(await fresh())] };
    },
    async prepare(confirmed) {
      await installsOver();
      const work = await fresh();
      if (work.length > 0) return { result: 'confirm', status: { work, mark: confirmed } };
      const outcome = await plugin.prepare(confirmed);
      if (outcome.result === 'ready') await others.prepared?.(asked.get('pinohub'));
      return outcome;
    },
    async installDeb(rid, confirmed) {
      await installsOver();
      const work = await fresh();
      return work.length > 0 ? { result: 'confirm', status: { work, mark: confirmed } } : plugin.installDeb(rid, confirmed);
    },
    // After the password prompt (Linux): nothing is asked any more
    async restart(confirmed) {
      const agreed = { ...Object.fromEntries(asked), pinohub: confirmed };
      const later = () => others.restartWhenClear(agreed).catch((e) => console.warn('cannot restart later:', e));
      const work = await fresh();
      if (work.length > 0 || (await installing())) {
        await later();
        return { result: 'deferred', status: { work, mark: confirmed } };
      }
      try {
        const outcome = await plugin.restart(confirmed);
        // The plugin alone would not wait for the others' work
        if (outcome.result === 'deferred') await later();
        return outcome;
      } catch (e) {
        // It could not save
        await later();
        throw e;
      }
    },
  };
}

/** Android: the screen saves what it shows before the apps screen's install replaces Pinohub. */
export async function saveScreen(plugin: RestartPlugin): Promise<void> {
  const status = await plugin.status();
  if (!status) return;
  // Its work is asked about by the core, which has Pinohub's work; the screen registers none
  const outcome = await plugin.prepare(status.mark);
  if (outcome.result !== 'ready') throw new Error(`prepare: ${outcome.result}`);
}

/**
 * Linux: a new Pinohub may be installed and waiting for the running one to restart into it (`installed`: its version,
 * null when there is none). The update button then does not offer to download and install it again, but shows that the
 * update goes on.
 */
export function holdWhileWaiting(updater: Updater, installed: () => Promise<string | null>): void {
  const check = updater.check.bind(updater);
  const install = updater.install.bind(updater);

  async function hold(): Promise<boolean> {
    if (updater.state.kind !== 'available') return false;
    const offered = updater.state.version;
    const waiting = await installed().catch(() => null);
    if (!waiting || isNewer(offered, waiting)) return false;
    updater.state = { kind: 'installing' };
    return true;
  }

  updater.check = async (opts) => {
    await check(opts);
    await hold();
  };
  updater.install = async () => {
    // Installed since the check (by the apps screen)
    if (await hold()) return;
    await install();
    // Back at the button after a cancelled question
    await hold();
  };
}
