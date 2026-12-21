import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { CatalogApp } from './native';

// The native side answers when the test says so (a check of the latest versions takes seconds)
type Reply = { apps: CatalogApp[]; beta: boolean };
const pending: { checkLatest: boolean; resolve: (r: Reply) => void }[] = [];
let savedBeta = true;

vi.mock('./native', () => ({
  isAndroid: false,
  native: {
    catalog: (checkLatest: boolean) => new Promise<Reply>((resolve) => pending.push({ checkLatest, resolve })),
    setBeta: async (value: boolean) => {
      savedBeta = value;
    },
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
});
