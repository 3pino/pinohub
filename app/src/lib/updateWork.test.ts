import { describe, expect, it, vi } from 'vitest';
import type { RestartPlugin } from '@3pino/app-kit-web/updater';
import type { AppWork } from './native';
import { confirmBody, withOthersWork } from './updateWork';

const disnans: AppWork = { id: 'disnans', name: 'Disnans', work: ['通話中', '送信中'], mark: 'd:1' };

/** Pinohub's own plugin, which only knows Pinohub's work. */
function plugin(own: string[]) {
  return {
    os: () => 'linux' as const,
    status: async () => ({ work: own.map((label) => ({ kind: 'send', label })), mark: 'p:1' }),
    prepare: vi.fn(async () => ({ result: 'ready' as const })),
    installDeb: vi.fn(async () => ({ result: 'installed' as const })),
  } as unknown as RestartPlugin;
}

/** The body the updater makes of a status. */
const body = (work: { label: string }[]) => confirmBody(work.map((w) => w.label).join('・'));

describe("Pinohub's own update button", () => {
  it('asks about the other apps\' work over its tailnet, each app on a line of its own', async () => {
    const others = async () => [disnans];
    const status = await withOthersWork(plugin(['送信中']), others).status();
    expect(body(status!.work)).toBe('送信中\nDisnans: 通話中・送信中');
    expect(status!.mark).toBe('p:1');

    const only = await withOthersWork(plugin([]), others).status();
    expect(body(only!.work)).toBe('Disnans: 通話中・送信中');

    const none = await withOthersWork(plugin([]), async () => []).status();
    expect(none!.work).toEqual([]);
  });

  it('asks again about work that started during the download, once', async () => {
    let found: AppWork[] = [];
    const inner = plugin([]);
    const wrapped = withOthersWork(inner, async () => found);
    await wrapped.status();

    found = [disnans];
    const first = await wrapped.installDeb(1, 'p:1');
    expect(first.result).toBe('confirm');
    expect(first.result === 'confirm' && body(first.status.work)).toBe('Disnans: 通話中・送信中');
    expect(inner.installDeb).not.toHaveBeenCalled();
    // Confirmed: the same work is not asked about again
    expect(await wrapped.installDeb(1, 'p:1')).toEqual({ result: 'installed' });
    expect(await wrapped.prepare('p:1')).toEqual({ result: 'ready' });

    found = [{ ...disnans, mark: 'd:2' }];
    expect((await wrapped.prepare('p:1')).result).toBe('confirm');
  });

  it('goes on when the other apps cannot be asked', async () => {
    const wrapped = withOthersWork(plugin([]), async () => {
      throw new Error('x');
    });
    expect((await wrapped.status())!.work).toEqual([]);
    expect(await wrapped.prepare('p:1')).toEqual({ result: 'ready' });
  });
});
