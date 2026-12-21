import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { CatalogApp, InstallPhase, InstallResult } from './native';

// The native side answers when the test says so (a check of the latest versions takes seconds)
type Reply = { apps: CatalogApp[]; beta: boolean };
const pending: { checkLatest: boolean; resolve: (r: Reply) => void }[] = [];
const pendingInstalls: { id: string; resolve: (r: InstallResult) => void }[] = [];
const pendingStatuses: ((r: { states: Record<string, InstallPhase> }) => void)[] = [];
let savedBeta = true;

vi.mock('./native', () => ({
  isAndroid: false,
  native: {
    catalog: (checkLatest: boolean) => new Promise<Reply>((resolve) => pending.push({ checkLatest, resolve })),
    setBeta: async (value: boolean) => {
      savedBeta = value;
    },
    installApp: (id: string) => new Promise<InstallResult>((resolve) => pendingInstalls.push({ id, resolve })),
    installStatus: () => new Promise<{ states: Record<string, InstallPhase> }>((resolve) => pendingStatuses.push(resolve)),
  },
}));
vi.mock('./ui.svelte', () => ({ ui: { toast: () => {} } }));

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
    pendingStatuses.length = 0;
    savedBeta = true;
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
});
