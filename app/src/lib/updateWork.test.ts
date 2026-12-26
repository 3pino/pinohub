import { afterEach, describe, expect, it, vi } from 'vitest';
import type { RestartPlugin, Updater } from '@3pino/app-kit-web/updater';
import type { AppWork } from './native';
import { holdWhileWaiting, INSTALL_WAIT_STEP_MS, saveScreen, withOthersWork, type Others } from './updateWork';

const disnans: AppWork = { id: 'disnans', name: 'Disnans', work: ['通話中', '送信中'], mark: 'd:1' };

/** Pinohub's own plugin, which only knows Pinohub's work. */
function plugin(own: string[]) {
  return {
    os: () => 'linux' as const,
    status: async () => ({ work: own.map((label) => ({ kind: 'send', label })), mark: 'p:1' }),
    prepare: vi.fn(async () => ({ result: 'ready' as const })),
    installDeb: vi.fn(async () => ({ result: 'installed' as const })),
    restart: vi.fn(async () => ({ result: 'restarting' as const })),
  } as unknown as RestartPlugin;
}

/** The rest of the PC; `work` alone by default. */
function others(work: () => Promise<AppWork[]>, rest: Partial<Others> = {}): Others {
  return { work, installing: async () => false, restartWhenClear: vi.fn(async () => {}), ...rest };
}

const labels = (work: { label: string }[]) => work.map((w) => w.label);

describe("Pinohub's own update button", () => {
  it('asks about the other apps\' work over its tailnet with its own, under their names', async () => {
    const status = await withOthersWork(plugin(['送信中']), others(async () => [disnans])).status();
    expect(labels(status!.work)).toEqual(['送信中', 'Disnans: 通話中・送信中']);
    expect(status!.mark).toBe('p:1');

    const none = await withOthersWork(plugin([]), others(async () => [])).status();
    expect(none!.work).toEqual([]);
  });

  it('asks again about work that started during the download, once', async () => {
    let found: AppWork[] = [];
    const inner = plugin([]);
    const wrapped = withOthersWork(inner, others(async () => found));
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

  it("names the work of Pinohub's service by itself, and tells it once the screen has saved (Android)", async () => {
    const service: AppWork = { id: 'pinohub', name: 'Pinohub', work: ['拡張画面の接続中'], mark: 's:1' };
    const prepared = vi.fn(async () => {});
    const inner = plugin([]);
    const wrapped = withOthersWork(inner, others(async () => [service, disnans], { prepared }));
    const status = await wrapped.status();
    expect(labels(status!.work)).toEqual(['拡張画面の接続中', 'Disnans: 通話中・送信中']);
    expect(prepared).not.toHaveBeenCalled();
    expect(await wrapped.prepare('p:1')).toEqual({ result: 'ready' });
    expect(prepared).toHaveBeenCalledOnce();
    expect(prepared).toHaveBeenCalledWith('s:1');
  });

  it('goes on when the other apps cannot be asked', async () => {
    const wrapped = withOthersWork(
      plugin([]),
      others(async () => {
        throw new Error('x');
      }),
    );
    expect((await wrapped.status())!.work).toEqual([]);
    expect(await wrapped.prepare('p:1')).toEqual({ result: 'ready' });
  });
});

describe("Pinohub's own update while the apps screen installs", () => {
  afterEach(() => vi.useRealTimers());

  it.each([
    ['prepare', (p: RestartPlugin) => p.prepare('p:1')],
    ['installDeb', (p: RestartPlugin) => p.installDeb(1, 'p:1')],
  ] as const)('waits before %s until nothing is being installed', async (name, run) => {
    vi.useFakeTimers();
    let installing = true;
    const inner = plugin([]);
    const ran = run(withOthersWork(inner, others(async () => [], { installing: async () => installing })));
    await vi.advanceTimersByTimeAsync(3 * INSTALL_WAIT_STEP_MS);
    expect(inner[name]).not.toHaveBeenCalled();

    installing = false;
    await vi.advanceTimersByTimeAsync(INSTALL_WAIT_STEP_MS);
    await ran;
    expect(inner[name]).toHaveBeenCalledOnce();
  });
});

describe("saving the screen before the apps screen replaces Pinohub (Android)", () => {
  it('saves what the screen shows with what it has in progress', async () => {
    const inner = plugin(['送信中']);
    await saveScreen(inner);
    expect(inner.prepare).toHaveBeenCalledWith('p:1');
  });

  it('fails when it cannot, and does nothing without the plugin', async () => {
    const busy = { ...plugin([]), prepare: async () => ({ result: 'busy' as const }) };
    await expect(saveScreen(busy)).rejects.toThrow('busy');
    await saveScreen({ ...plugin([]), status: async () => null });
  });
});

describe("Pinohub's restart after its install (Linux)", () => {
  const call: AppWork = { id: 'disnans', name: 'Disnans', work: ['通話中'], mark: 'd:2' };

  it('restarts at once when nothing would be cut', async () => {
    const inner = plugin([]);
    const rest = others(async () => []);
    expect(await withOthersWork(inner, rest).restart('p:1')).toEqual({ result: 'restarting' });
    expect(rest.restartWhenClear).not.toHaveBeenCalled();
  });

  it('waits, asking nothing, for work of the others that began meanwhile or an install that goes on', async () => {
    let found: AppWork[] = [disnans];
    const inner = plugin([]);
    const rest = others(async () => found);
    const wrapped = withOthersWork(inner, rest);
    await wrapped.status();

    found = [call];
    expect((await wrapped.restart('p:1')).result).toBe('deferred');
    expect(inner.restart).not.toHaveBeenCalled();
    // What was agreed to before, not the new call
    expect(rest.restartWhenClear).toHaveBeenCalledWith({ disnans: 'd:1', pinohub: 'p:1' });

    const busy = plugin([]);
    const installing = others(async () => [], { installing: async () => true });
    expect((await withOthersWork(busy, installing).restart('p:1')).result).toBe('deferred');
    expect(busy.restart).not.toHaveBeenCalled();
    expect(installing.restartWhenClear).toHaveBeenCalledOnce();
  });

  it('waits for the others too when the plugin defers or cannot save', async () => {
    const deferred = { ...plugin([]), restart: async () => ({ result: 'deferred' as const, status: { work: [], mark: 'p:2' } }) };
    const rest = others(async () => []);
    expect((await withOthersWork(deferred, rest).restart('p:1')).result).toBe('deferred');
    expect(rest.restartWhenClear).toHaveBeenCalledOnce();

    const failing = { ...plugin([]), restart: async () => Promise.reject(new Error('cannot save')) };
    const after = others(async () => []);
    await expect(withOthersWork(failing, after).restart('p:1')).rejects.toThrow('cannot save');
    expect(after.restartWhenClear).toHaveBeenCalledOnce();
  });
});

describe('the update button while the installed Pinohub waits for a restart', () => {
  /** An Updater whose check finds `latest`. */
  function updater(latest: string) {
    const fake = {
      state: { kind: 'idle' },
      check: vi.fn(async () => {
        fake.state = { kind: 'available', version: latest } as never;
      }),
      install: vi.fn(async () => {}),
    };
    return fake;
  }
  const held = (fake: ReturnType<typeof updater>, installed: string | null) => {
    const made = fake as unknown as Updater;
    holdWhileWaiting(made, async () => installed);
    return made;
  };

  it('shows the update as going on instead of offering it again', async () => {
    const fake = updater('0.4.0');
    const made = held(fake, '0.4.0');
    await made.check();
    expect(made.state).toEqual({ kind: 'installing' });

    // Installed by the apps screen since the check
    made.state = { kind: 'available', version: '0.4.0', notes: null };
    await made.install();
    expect(made.state).toEqual({ kind: 'installing' });
  });

  it('offers what is newer than the installed one, or anything when none waits', async () => {
    for (const installed of ['0.3.9', null]) {
      const fake = updater('0.4.0');
      const install = fake.install;
      const made = held(fake, installed);
      await made.check();
      expect(made.state.kind).toBe('available');
      await made.install();
      expect(install).toHaveBeenCalledOnce();
    }
  });
});
