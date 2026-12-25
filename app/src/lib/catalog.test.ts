import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { BatchInstallResult, CatalogApp, InstallNotice, InstallPhase, InstallResult } from './native';

// The native side answers when the test says so (a check of the latest versions takes seconds)
type Reply = { apps: CatalogApp[]; beta: boolean };
const pending: { checkLatest: boolean; resolve: (r: Reply) => void }[] = [];
const pendingInstalls: { id: string; resolve: (r: InstallResult) => void }[] = [];
const pendingBatches: { ids: string[]; resolve: (r: { results: BatchInstallResult[] }) => void }[] = [];
const pendingStatuses: ((r: { states: Record<string, InstallPhase>; done?: BatchInstallResult[] }) => void)[] = [];
const toasts: string[] = [];
let savedBeta = true;
/** What the native side kept from before the restart, given once. */
let keptNotices: Record<string, InstallNotice> = {};

vi.mock('./native', () => ({
  isAndroid: false,
  native: {
    catalog: (checkLatest: boolean) => new Promise<Reply>((resolve) => pending.push({ checkLatest, resolve })),
    setBeta: async (value: boolean) => {
      savedBeta = value;
    },
    installApp: (id: string) => new Promise<InstallResult>((resolve) => pendingInstalls.push({ id, resolve })),
    installApps: (ids: string[]) => new Promise<{ results: BatchInstallResult[] }>((resolve) => pendingBatches.push({ ids, resolve })),
    installStatus: () =>
      new Promise<{ states: Record<string, InstallPhase>; done?: BatchInstallResult[] }>((resolve) => pendingStatuses.push(resolve)),
    takeInstallNotices: async () => {
      const left = keptNotices;
      keptNotices = {};
      return left;
    },
  },
}));
vi.mock('./ui.svelte', () => ({
  ui: {
    toast: (msg: string) => {
      toasts.push(msg);
    },
  },
}));

const { catalog } = await import('./catalog.svelte');

const app = (installed: string | null, latest: string | null): CatalogApp => ({
  id: `app-${installed}-${latest}`,
  name: 'x',
  pkg: 'dev.x.app',
  description: '',
  releasesUrl: '',
  installed,
  latest,
  latestError: null,
  icon: null,
});

/** Lets the awaits after an answer run. */
const settle = () => new Promise((r) => setTimeout(r, 0));

async function answer(apps: CatalogApp[] = []) {
  const next = pending.shift();
  if (!next) throw new Error('no read is waiting');
  next.resolve({ apps: next.checkLatest ? apps : apps.map((a) => ({ ...a, latest: null })), beta: savedBeta });
  await settle();
}

describe('catalog', () => {
  beforeEach(() => {
    pending.length = 0;
    pendingInstalls.length = 0;
    pendingBatches.length = 0;
    pendingStatuses.length = 0;
    toasts.length = 0;
    savedBeta = true;
    catalog.clearResults();
  });

  it('reads the beta switch before the check of the latest versions', async () => {
    const done = catalog.loadApps(true);
    await settle();
    expect(pending.map((p) => p.checkLatest)).toEqual([false]);
    await answer();
    // The check runs now, and the switch already shows the saved choice
    expect(catalog.beta).toBe(true);
    expect(catalog.checking).toBe(true);
    expect(pending.map((p) => p.checkLatest)).toEqual([true]);
    await answer([app('1.0.0', '1.1.0'), app('1.0.0', '1.0.0'), app(null, '1.0.0')]);
    await done;
    expect(catalog.checking).toBe(false);
    expect(catalog.checked).toBe(true);
    expect(catalog.updates).toBe(1);
  });

  it('does not turn the switch back with an answer that began before it changed', async () => {
    const check = catalog.loadApps(true);
    await settle();
    // The switch is known from the test before: the check starts at once
    expect(pending.map((p) => p.checkLatest)).toEqual([true]);
    const change = catalog.setBeta(false);
    expect(catalog.beta).toBe(false);
    await settle();
    // The old check answers with the choice it began with
    pending.shift()?.resolve({ apps: [], beta: true });
    await settle();
    expect(catalog.beta).toBe(false);
    // One more check follows, with the new choice
    expect(pending.map((p) => p.checkLatest)).toEqual([true]);
    await answer();
    await Promise.all([check, change]);
    expect(catalog.beta).toBe(false);
    expect(catalog.checking).toBe(false);
  });

  it('installs different apps concurrently, tracks phases, and ignores stale polls', async () => {
    const disnans = { ...app('1.0.0', '1.1.0'), id: 'disnans' };
    const fixplor = { ...app('1.0.0', '1.2.0'), id: 'fixplor' };

    const first = catalog.install(disnans);
    const second = catalog.install(fixplor);
    // Pressing the same app again while running is ignored
    const duplicate = catalog.install(disnans);
    expect(pendingInstalls.map((p) => p.id)).toEqual(['disnans', 'fixplor']);
    expect(catalog.installing).toBe(true);
    expect(catalog.jobs).toEqual({ disnans: 'downloading', fixplor: 'downloading' });

    // Poll updates phases independently
    const poll = catalog.pollStatus();
    pendingStatuses.shift()?.({ states: { disnans: 'installing', fixplor: 'waiting' } });
    await poll;
    expect(catalog.jobs).toEqual({ disnans: 'installing', fixplor: 'waiting' });

    // A poll starts before disnans finishes and answers afterwards: must not bring disnans back
    const stalePoll = catalog.pollStatus();
    pendingInstalls.shift()?.resolve({ ok: true, version: '1.1.0' });
    await settle();
    await answer([fixplor, { ...disnans, installed: '1.1.0' }]);
    await Promise.all([first, duplicate]);
    pendingStatuses.shift()?.({ states: { disnans: 'installing', fixplor: 'installing' } });
    await stalePoll;
    expect(catalog.jobs).toEqual({ fixplor: 'installing' });
    expect(catalog.installing).toBe(true);
    // Only installed versions were refreshed while fixplor was still running
    expect(pending).toHaveLength(0);

    // Finishing the last job refreshes installed versions and then latest versions
    pendingInstalls.shift()?.resolve({ ok: true, version: '1.2.0' });
    await settle();
    await answer([{ ...disnans, installed: '1.1.0' }, { ...fixplor, installed: '1.2.0' }]);
    await answer([{ ...disnans, installed: '1.1.0', latest: '1.1.0' }, { ...fixplor, installed: '1.2.0', latest: '1.2.0' }]);
    await second;
    expect(catalog.jobs).toEqual({});
    expect(catalog.installing).toBe(false);
  });

  it('flags when pinohub itself is updating', async () => {
    const self = { ...app('0.3.0', '0.4.0'), id: 'pinohub' };
    const done = catalog.install(self);
    expect(catalog.selfUpdating).toBe(true);
    pendingInstalls.shift()?.resolve({ ok: false, code: 'install_failed', message: 'cancelled' });
    await settle();
    await answer([self]);
    await answer([self]);
    await done;
    expect(catalog.selfUpdating).toBe(false);
  });

  it('updates all apps in one batch on desktop, skips running ones, and records per-app results', async () => {
    const disnans = { ...app('1.0.0', '1.1.0'), id: 'disnans' };
    const fixplor = { ...app('1.0.0', '1.2.0'), id: 'fixplor' };
    const kakiume = { ...app('1.0.0', '1.3.0'), id: 'kakiume' };

    const single = catalog.install(disnans);
    // disnans is already running; fixplor duplicate should also be ignored
    const batch = catalog.updateAll([disnans, fixplor, fixplor, kakiume]);
    expect(pendingBatches).toHaveLength(1);
    expect(pendingBatches[0].ids).toEqual(['fixplor', 'kakiume']);
    expect(catalog.jobs).toEqual({ disnans: 'downloading', fixplor: 'downloading', kakiume: 'downloading' });

    const poll = catalog.pollStatus();
    pendingStatuses.shift()?.({ states: { disnans: 'installing', fixplor: 'waiting', kakiume: 'downloading' } });
    await poll;
    expect(catalog.jobs).toEqual({ disnans: 'installing', fixplor: 'waiting', kakiume: 'downloading' });

    pendingBatches.shift()?.resolve({
      results: [
        { id: 'fixplor', ok: true, version: '1.2.0' },
        { id: 'kakiume', ok: false, code: 'install_failed', message: 'fcitx5 missing' },
      ],
    });
    await settle();
    await answer([disnans, { ...fixplor, installed: '1.2.0' }, kakiume]);
    await batch;
    expect(catalog.results.fixplor).toBeUndefined();
    expect(catalog.results.kakiume.ok).toBe(false);
    expect(catalog.results.kakiume.text).toContain('fcitx5 missing');
    expect(toasts.at(-1)).toBe('1 件成功、1 件失敗しました');

    pendingInstalls.shift()?.resolve({ ok: true, version: '1.1.0' });
    await settle();
    await answer([{ ...disnans, installed: '1.1.0' }, { ...fixplor, installed: '1.2.0' }, kakiume]);
    await answer([{ ...disnans, installed: '1.1.0', latest: '1.1.0' }, { ...fixplor, installed: '1.2.0', latest: '1.2.0' }, kakiume]);
    await single;
    expect(catalog.jobs).toEqual({});
    expect(catalog.results.disnans).toBeUndefined();
  });

  it('says what is left after an install, on the row and once in a toast', async () => {
    const kakiume = { ...app('1.0.0', '1.3.0'), id: 'kakiume', name: 'Kakiume' };
    const installed = { ...kakiume, installed: '1.3.0' };
    const single = catalog.install(kakiume);
    pendingInstalls.shift()?.resolve({ ok: true, version: '1.3.0', notice: 'restartFcitx5' });
    await settle();
    await answer([installed]);
    await answer([installed]);
    await single;
    expect(catalog.results.kakiume).toEqual({ ok: true, warn: true, text: 'fcitx5 の再起動が必要' });
    expect(toasts).toEqual(['Kakiume v1.3.0 をインストールしました', 'fcitx5 の再起動が必要']);

    toasts.length = 0;
    const fixplor = { ...app('1.0.0', '1.2.0'), id: 'fixplor' };
    const batch = catalog.updateAll([kakiume, fixplor]);
    pendingBatches.shift()?.resolve({
      results: [
        { id: 'kakiume', ok: true, version: '1.3.0', notice: 'restartFcitx5' },
        { id: 'fixplor', ok: true, version: '1.2.0' },
      ],
    });
    await settle();
    await answer([installed, fixplor]);
    await answer([installed, fixplor]);
    await batch;
    expect(catalog.results.kakiume.text).toBe('fcitx5 の再起動が必要');
    expect(catalog.results.fixplor).toBeUndefined();
    expect(toasts).toEqual(['2 件のアプリを更新しました', 'fcitx5 の再起動が必要']);
  });

  it('shows once, after the restart, what was left before Pinohub updated itself', async () => {
    keptNotices = { kakiume: 'restartFcitx5' };
    await catalog.showLeftNotices();
    expect(catalog.results.kakiume).toEqual({ ok: true, warn: true, text: 'fcitx5 の再起動が必要' });
    expect(toasts).toEqual(['fcitx5 の再起動が必要']);
    await catalog.showLeftNotices();
    expect(toasts).toEqual(['fcitx5 の再起動が必要']);
  });

  it('does not turn an updated app back with a read that began before its install ended', async () => {
    const disnans = { ...app('1.0.0', '1.1.0'), id: 'disnans' };
    const updated = { ...disnans, installed: '1.1.0' };
    const listed = catalog.loadApps(true);
    await settle();
    while (pending.length) await answer([disnans]);
    await listed;

    // Began while disnans was old, answered only after its update
    const stale = catalog.loadApps(false);
    const single = catalog.install(disnans);
    pendingInstalls.shift()?.resolve({ ok: true, version: '1.1.0' });
    await settle();
    expect(catalog.apps[0].installed).toBe('1.1.0');
    await answer([disnans]);
    await stale;
    expect(catalog.apps[0].installed).toBe('1.1.0');

    await answer([updated]);
    await answer([updated]);
    await single;
    expect(catalog.apps[0].installed).toBe('1.1.0');
  });

  it('leaves alone an app that was started again before its batch answered', async () => {
    const disnans = { ...app('1.0.0', '1.1.0'), id: 'disnans' };
    const fixplor = { ...app('1.0.0', '1.2.0'), id: 'fixplor' };
    const failed = { id: 'disnans', ok: false as const, code: 'download_failed', message: 'x' };
    const batch = catalog.updateAll([disnans, fixplor]);
    // disnans fails while fixplor is still going in, and the user starts it again
    const poll = catalog.pollStatus();
    pendingStatuses.shift()?.({ states: { fixplor: 'installing' }, done: [failed] });
    await poll;
    expect(catalog.jobs).toEqual({ fixplor: 'installing' });
    const again = catalog.install(disnans);

    pendingBatches.shift()?.resolve({ results: [failed, { id: 'fixplor', ok: true, version: '1.2.0' }] });
    await settle();
    expect(catalog.jobs).toEqual({ disnans: 'downloading' });
    expect(catalog.results.disnans).toBeUndefined();
    await answer([disnans, fixplor]);
    await batch;

    pendingInstalls.shift()?.resolve({ ok: true, version: '1.1.0' });
    await settle();
    await answer([disnans, fixplor]);
    await answer([disnans, fixplor]);
    await again;
    expect(catalog.jobs).toEqual({});
  });

  it('keeps the restart notice when an update requires restarting Pinohub', async () => {
    const self = { ...app('0.3.0', '0.4.0'), id: 'pinohub' };
    const batch = catalog.updateAll([self]);
    pendingBatches.shift()?.resolve({
      results: [{ id: 'pinohub', ok: true, version: '0.4.0', needsRestart: true }],
    });
    await settle();
    await answer([{ ...self, installed: '0.4.0' }]);
    await answer([{ ...self, installed: '0.4.0', latest: '0.4.0' }]);
    await batch;
    expect(catalog.results.pinohub).toEqual({ ok: true, text: '更新しました（再起動すると反映されます）' });
  });
});
