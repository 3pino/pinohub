import { describe, expect, it, vi } from 'vitest';
import { installOnAndroid, type InstallCall, type InstallStep } from './androidInstall';
import type { AppWork, InstallOptions } from './native';

const disnans: AppWork = { id: 'disnans', name: 'Disnans', work: ['通話中'], mark: 'd:2' };

/** The core: answers each call with the next step, and keeps what it was called with. */
function core(...steps: InstallStep[]) {
  const calls: InstallCall[] = [];
  const discard = vi.fn(async () => {});
  return {
    calls,
    discard,
    install: async (call: InstallCall) => {
      calls.push(JSON.parse(JSON.stringify(call)) as InstallCall);
      return steps.shift()!;
    },
  };
}

const options = (rest: Partial<InstallOptions> = {}): InstallOptions => ({
  confirmed: {},
  ask: vi.fn(async () => true),
  askUnsaved: vi.fn(async () => true),
  ...rest,
});
const unsaved: InstallStep = { ok: false, code: 'unsaved', message: '入力中の内容を保存できませんでした', name: 'Disnans' };
const confirm: InstallStep = { ok: false, code: 'confirm', message: '', apps: [disnans] };
const save: InstallStep = { ok: false, code: 'save', message: '' };
const done: InstallStep = { ok: true, version: '1.1.0' };

describe('an install on Android', () => {
  it('asks about work that started meanwhile, and goes on with what was downloaded', async () => {
    const native = core(confirm, done);
    const asked = options({ confirmed: { disnans: 'd:1' } });
    expect(await installOnAndroid(native, asked)).toEqual(done);
    expect(asked.ask).toHaveBeenCalledWith([disnans]);
    expect(native.calls.map((c) => [c.resume, c.confirmed.disnans])).toEqual([
      [false, 'd:1'],
      [true, 'd:2'],
    ]);
    expect(native.discard).not.toHaveBeenCalled();
  });

  it('lets the download go when the user cancels', async () => {
    const native = core(confirm);
    expect(await installOnAndroid(native, options({ ask: async () => false }))).toEqual({
      ok: false,
      code: 'cancelled',
      message: '',
    });
    expect(native.discard).toHaveBeenCalledOnce();
    expect(native.calls).toHaveLength(1);
  });

  it('saves the screen before Pinohub replaces itself, and passes on how the others ended', async () => {
    const order: string[] = [];
    const native = core(save, done);
    const results = [{ id: 'disnans', ok: true as const, version: '1.1.0' }];
    await installOnAndroid(native, options({ results, save: async () => void order.push(`saved after ${native.calls.length}`) }));
    expect(order).toEqual(['saved after 1']);
    expect(native.calls.map((c) => [c.saved, c.resume])).toEqual([
      [false, false],
      [true, true],
    ]);
    expect(native.calls[1].results).toEqual(results);
  });

  it('installs nothing when the screen cannot be saved', async () => {
    vi.spyOn(console, 'warn').mockImplementation(() => {});
    const native = core(save, done);
    const r = await installOnAndroid(
      native,
      options({
        save: async () => {
          throw new Error('x');
        },
      }),
    );
    expect(r).toEqual({ ok: false, code: 'save_failed', message: '保存できませんでした' });
    expect(native.calls).toHaveLength(1);
    expect(native.discard).toHaveBeenCalledOnce();
    vi.restoreAllMocks();
  });

  it('updates an app that cannot save only when the user says so', async () => {
    const native = core(unsaved, done);
    const asked = options();
    expect(await installOnAndroid(native, asked)).toEqual(done);
    expect(asked.askUnsaved).toHaveBeenCalledWith('Disnans');
    expect(native.calls.map((c) => [c.resume, c.discard])).toEqual([
      [false, false],
      [true, true],
    ]);
  });

  it('keeps the app as it is when the user does not want to lose what it holds', async () => {
    const native = core(unsaved);
    const r = await installOnAndroid(native, options({ askUnsaved: async () => false }));
    expect(r).toEqual({ ok: false, code: 'cancelled', message: '' });
    expect(native.discard).toHaveBeenCalledOnce();
    expect(native.calls).toHaveLength(1);
  });

  it('answers a failure as it is', async () => {
    const failed: InstallStep = { ok: false, code: 'download_failed', message: 'HTTP 500' };
    const native = core(failed);
    expect(await installOnAndroid(native, options())).toEqual(failed);
    expect(native.discard).not.toHaveBeenCalled();
  });
});
