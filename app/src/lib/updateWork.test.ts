import { describe, expect, it, vi } from 'vitest';
import type { RestartPlugin } from '@3pino/app-kit-web/updater';
import type { AppWork } from './native';
import { withOthersWork } from './updateWork';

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

const labels = (work: { label: string }[]) => work.map((w) => w.label);

describe("Pinohub's own update button", () => {
  it('asks about the other apps\' work over its tailnet with its own, under their names', async () => {
    const status = await withOthersWork(plugin(['送信中']), async () => [disnans]).status();
    expect(labels(status!.work)).toEqual(['送信中', 'Disnans: 通話中・送信中']);
    expect(status!.mark).toBe('p:1');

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
    expect(first.result === 'confirm' && labels(first.status.work)).toEqual(['Disnans: 通話中・送信中']);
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
