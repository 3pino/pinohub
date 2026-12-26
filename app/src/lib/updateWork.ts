// The work that an update would interrupt (a PC), as the confirmation before it says it.
import type { RestartPlugin } from '@3pino/app-kit-web/updater';
import type { AppWork } from './native';

export const CONFIRM_TITLE = '中断して更新しますか？';

/** One line for each app. */
export const workLines = (apps: AppWork[]) => apps.map((a) => `${a.name}: ${a.work.join('・')}`);

/**
 * For Pinohub's own update button. Pinohub's restart cuts its tailnet, so the other apps' calls, sends and transfers
 * over it (`others`) are asked about with Pinohub's own work, each app on a line of its own (`confirmBody`). Those
 * that start during the download are asked about before the install, as Pinohub's own are.
 */
export function withOthersWork(plugin: RestartPlugin, others: () => Promise<AppWork[]>): RestartPlugin {
  let asked = new Set<string>();

  /** The others' work that has not been asked about yet, as entries of a status. */
  async function fresh(): Promise<{ kind: string; label: string }[]> {
    const found = (await others().catch(() => [])).filter((a) => !asked.has(`${a.id} ${a.mark}`));
    for (const a of found) asked.add(`${a.id} ${a.mark}`);
    // The updater joins the labels into one line: a line break in front starts each app's own
    return workLines(found).map((line, i) => ({ kind: found[i].id, label: `\n${line}` }));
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

/** The updater's body with each other app on a line of its own. */
export const confirmBody = (body: string) => body.replace(/・?\n/g, '\n').trim();
