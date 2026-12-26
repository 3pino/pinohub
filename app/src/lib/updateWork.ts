// The work that an update would interrupt (a PC), as the confirmation before it says it.
import type { RestartPlugin } from '@3pino/app-kit-web/updater';
import type { AppWork } from './native';

export const CONFIRM_TITLE = '中断して更新しますか？';

/** One line for each app. */
export const workLines = (apps: AppWork[]) => apps.map((a) => `${a.name}: ${a.work.join('・')}`);

/**
 * For Pinohub's own update button. Pinohub's restart cuts its tailnet, so the other apps' calls, sends and transfers
 * over it (`others`) are asked about with Pinohub's own work, under the app's name. Those that start during the
 * download are asked about before the install, as Pinohub's own are.
 */
export function withOthersWork(plugin: RestartPlugin, others: () => Promise<AppWork[]>): RestartPlugin {
  let asked = new Set<string>();

  /** The others' work that has not been asked about yet, as entries of a status. */
  async function fresh(): Promise<{ kind: string; label: string }[]> {
    const found = (await others().catch(() => [])).filter((a) => !asked.has(`${a.id} ${a.mark}`));
    for (const a of found) asked.add(`${a.id} ${a.mark}`);
    return workLines(found).map((label, i) => ({ kind: found[i].id, label }));
  }

  return {
    ...plugin,
    async status() {
      const own = await plugin.status();
      if (!own) return own;
      asked = new Set();
      return { ...own, work: [...own.work, ...(await fresh())] };
    },
    async prepare(confirmed) {
      const work = await fresh();
      return work.length > 0 ? { result: 'confirm', status: { work, mark: confirmed } } : plugin.prepare(confirmed);
    },
    async installDeb(rid, confirmed) {
      const work = await fresh();
      return work.length > 0 ? { result: 'confirm', status: { work, mark: confirmed } } : plugin.installDeb(rid, confirmed);
    },
  };
}
