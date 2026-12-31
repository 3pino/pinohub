// @vitest-environment jsdom
// What the rows and the list's button of the アプリ screen show while 「すべて更新」 goes on.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { flushSync, mount, unmount } from 'svelte';
import Apps from './Apps.svelte';
import { catalog } from '../lib/catalog.svelte';
import type { AppWork, BatchInstallResult, CatalogApp, InstallPhase, InstallResult } from '../lib/native';
import { updater } from '../lib/updater.svelte';

/** The device: what is installed on it, and how the installs under way are answered. */
const device = vi.hoisted(() => ({
  android: false,
  installed: {} as Record<string, string>,
  /** The Pinohub that is installed and not yet running (Linux). */
  pending: null as string | null,
  /** The companion apps on the device, and the newer versions of theirs (only when there is one). */
  companions: {} as Record<string, { installed: string; latest: string | null }>,
  shizuku: 'ready',
  /** Reads of the list are not answered. */
  hold: false,
  states: {} as Record<string, InstallPhase>,
  done: [] as BatchInstallResult[],
  installs: new Map<string, (r: InstallResult) => void>(),
  batch: null as null | ((r: { results: BatchInstallResult[]; restarting?: boolean }) => void),
  /** The work in progress an update would interrupt. */
  work: [] as AppWork[],
  confirm: vi.fn(async (_opts: { title: string; body: string; okLabel: string }) => true),
}));

/** The dependency rows' apps, as pinohub's status lists them. */
const hubMock = vi.hoisted(() => ({
  apps: [] as { id: string; name: string; installed: boolean; version: string | null; icon: null }[],
  refresh: () => {},
}));

const COMPANION_NAMES: Record<string, string> = { shizuku: 'Shizuku', adguard: 'AdGuard' };
const NAMES: Record<string, string> = { disnans: 'Disnans', fixplor: 'Fixplor', pinohub: 'Pinohub' };
const LATEST: Record<string, string> = { disnans: '1.1.0', fixplor: '1.2.0', pinohub: '0.4.0' };

vi.mock('../lib/native', () => ({
  get isAndroid() {
    return device.android;
  },
  native: {
    catalog: (checkLatest: boolean) => {
      if (device.hold) return new Promise(() => {});
      const apps: CatalogApp[] = Object.keys(NAMES).map((id) => ({
        id,
        name: NAMES[id],
        pkg: `dev.${id}.app`,
        description: '',
        releasesUrl: '',
        installed: device.installed[id],
        latest: checkLatest ? LATEST[id] : null,
        latestError: null,
        icon: null,
        pending: id === 'pinohub' ? device.pending : null,
      }));
      for (const [id, c] of Object.entries(device.companions)) {
        apps.push({
          id,
          name: COMPANION_NAMES[id],
          pkg: `dev.${id}`,
          description: '',
          releasesUrl: '',
          installed: c.installed,
          latest: checkLatest ? c.latest : null,
          latestError: null,
          icon: null,
          companion: true,
        });
      }
      return Promise.resolve({ apps, beta: false });
    },
    shizukuStatus: async () => ({ state: device.shizuku, manager: 'moe.shizuku.privileged.api', icon: null }),
    installApp: (id: string) => new Promise<InstallResult>((resolve) => device.installs.set(id, resolve)),
    installApps: () => new Promise<{ results: BatchInstallResult[]; restarting?: boolean }>((resolve) => (device.batch = resolve)),
    updateWork: async () => device.work,
    installStatus: async () => ({ states: { ...device.states }, done: [...device.done] }),
  },
}));
vi.mock('../lib/hub.svelte', () => ({ hub: hubMock }));
vi.mock('../lib/ui.svelte', () => ({ ui: { toast: vi.fn(), confirm: device.confirm, openOnboarding: vi.fn() } }));
vi.mock('../lib/open', () => ({ openExternal: vi.fn() }));

let page: ReturnType<typeof mount> | undefined;

beforeEach(() => {
  Object.assign(catalog, { apps: [], jobs: {}, results: {}, beta: null, checked: false, checking: false, shizuku: null });
  device.installed = { disnans: '1.0.0', fixplor: '1.0.0', pinohub: '0.3.0' };
  device.companions = {};
  device.shizuku = 'ready';
  hubMock.apps = [];
  device.pending = null;
  device.hold = false;
  device.states = {};
  device.done = [];
  device.installs.clear();
  device.batch = null;
  device.work = [];
  device.confirm.mockClear();
  updater.state = { kind: 'idle' };
});

afterEach(async () => {
  if (page) await unmount(page);
  page = undefined;
  document.body.innerHTML = '';
});

const row = (name: string): HTMLElement => {
  const found = [...document.querySelectorAll<HTMLElement>('.setting-row')].find(
    (r) => r.querySelector('.setting-row-name')?.textContent?.trim().split(/\s+/)[0] === name,
  );
  if (!found) throw new Error(`no row: ${name}`);
  return found;
};
/** What the control of a row shows: its button (marked when it cannot be pressed) or its state. */
const shows = (name: string): string => {
  flushSync();
  const control = row(name).querySelector('.setting-row-control')!;
  const button = control.querySelector('button');
  if (!button) return control.textContent!.trim();
  return button.textContent!.trim() + (button.disabled ? '（押せない）' : '');
};
const rows = () => ({ Disnans: shows('Disnans'), Fixplor: shows('Fixplor'), Pinohub: shows('Pinohub') });
/** The lines under a row's name. */
const lines = (name: string) => [...row(name).querySelectorAll('.setting-row-description')].map((e) => e.textContent!.trim());
const listButton = () => [...document.querySelectorAll('button')].find((b) => b.textContent!.includes('すべて更新'));

/** The screen with the latest versions read: every app has an update. */
async function open(): Promise<void> {
  page = mount(Apps, { target: document.body });
  flushSync();
  await vi.waitFor(() => expect(rows()).toEqual({ Disnans: '更新', Fixplor: '更新', Pinohub: '更新' }));
}

/** An install on Android ends: the device has the new version, unless it failed. */
function end(id: string, result: InstallResult): void {
  if (result.ok) device.installed[id] = result.version;
  device.installs.get(id)!(result);
}

const SKIPPED = '他のアプリの更新に失敗したため、Pinohub の更新を中止しました';

describe('「すべて更新」 on Android', () => {
  beforeEach(() => {
    device.android = true;
  });

  async function updateAll(): Promise<void> {
    await open();
    listButton()!.click();
    await vi.waitFor(() => expect(device.installs.size).toBe(2));
  }

  it('leaves no 更新 that cannot be pressed on the finished apps while Pinohub updates', async () => {
    await updateAll();
    end('disnans', { ok: true, version: '1.1.0' });
    end('fixplor', { ok: true, version: '1.2.0' });
    // Pinohub's turn. Android ends the app when its new version goes in: nothing is read after this
    await vi.waitFor(() => expect(device.installs.has('pinohub')).toBe(true));
    expect(rows()).toEqual({ Disnans: '開く', Fixplor: '開く', Pinohub: 'ダウンロード中' });
    expect(lines('Disnans')).toEqual(['v1.1.0']);
    expect(lines('Fixplor')).toEqual(['v1.2.0']);
    expect(listButton()).toBeUndefined();
  });

  it('shows Pinohub as waiting, and each app as updated once it is done', async () => {
    await updateAll();
    expect(rows()).toEqual({ Disnans: 'ダウンロード中', Fixplor: 'ダウンロード中', Pinohub: '待機中' });
    expect(listButton()).toBeUndefined();

    end('disnans', { ok: true, version: '1.1.0' });
    await vi.waitFor(() => expect(shows('Disnans')).toBe('開く'));
    expect(lines('Disnans')).toEqual(['v1.1.0']);
    expect(shows('Fixplor')).toBe('ダウンロード中');
    expect(shows('Pinohub')).toBe('待機中');
    expect(listButton()).toBeUndefined();
  });

  it('leaves Pinohub out, saying nothing, when the user cancels another app', async () => {
    await updateAll();
    end('fixplor', { ok: false, code: 'cancelled', message: '' });
    end('disnans', { ok: true, version: '1.1.0' });
    await vi.waitFor(() => expect(rows()).toEqual({ Disnans: '開く', Fixplor: '更新', Pinohub: '更新' }));
    expect(lines('Fixplor')).toEqual(['v1.0.0・→ v1.2.0']);
    expect(lines('Pinohub')).not.toContain(SKIPPED);
    expect(device.installs.has('pinohub')).toBe(false);
  });

  it('tells a failed app and the Pinohub that was not updated apart from the updated one', async () => {
    await updateAll();
    end('fixplor', { ok: false, code: 'install_failed', message: 'x' });
    await vi.waitFor(() => expect(lines('Fixplor')).toContain('インストールに失敗しました（x）'));
    expect(shows('Pinohub')).toBe('待機中');

    end('disnans', { ok: true, version: '1.1.0' });
    await vi.waitFor(() => expect(rows()).toEqual({ Disnans: '開く', Fixplor: '更新', Pinohub: '更新' }));
    expect(lines('Fixplor')).toContain('インストールに失敗しました（x）');
    expect(lines('Pinohub')).toContain(SKIPPED);
    expect(device.installs.has('pinohub')).toBe(false);
  });
});

describe('the companion apps', () => {
  beforeEach(() => {
    device.android = true;
    device.companions = {
      shizuku: { installed: '13.5.4', latest: '13.6.0' },
      adguard: { installed: '4.16', latest: '4.16.4' },
    };
    hubMock.apps = [{ id: 'adguard', name: 'AdGuard', installed: true, version: '4.16', icon: null }];
  });

  const open = async () => {
    page = mount(Apps, { target: document.body });
    await vi.waitFor(() => expect(shows('AdGuard')).toBe('更新'));
  };

  it('update in their own rows, and with 「すべて更新」 before Pinohub', async () => {
    await open();
    await vi.waitFor(() => expect(shows('Shizuku')).toBe('更新'));
    expect(lines('Shizuku')).toEqual(['v13.5.4・→ v13.6.0']);
    expect(lines('AdGuard')).toEqual(['v4.16・→ v4.16.4']);
    // One row each: not listed again among the 3pino Works apps
    expect(document.querySelectorAll('.setting-row')).toHaveLength(2 + 1 + 3);
    expect(listButton()!.textContent).toContain('すべて更新（5）');

    listButton()!.click();
    await vi.waitFor(() => expect(device.installs.size).toBe(4));
    expect([...device.installs.keys()].sort()).toEqual(['adguard', 'disnans', 'fixplor', 'shizuku']);
    expect(shows('Pinohub')).toBe('待機中');
    expect(shows('AdGuard')).toBe('ダウンロード中');

    device.companions.adguard = { installed: '4.16.4', latest: null };
    end('adguard', { ok: true, version: '4.16.4' });
    await vi.waitFor(() => expect(lines('AdGuard')).toEqual(['v4.16.4']));
    expect(row('AdGuard').querySelector('.setting-row-control')!.textContent).not.toContain('更新');
  });

  it('keeps the button that opens Shizuku while it is stopped', async () => {
    device.shizuku = 'not_running';
    page = mount(Apps, { target: document.body });
    await vi.waitFor(() => expect(shows('AdGuard')).toBe('更新（押せない）'));
    expect(lines('Shizuku')).toEqual(['Shizuku が停止しています']);
    expect(row('Shizuku').querySelector('.setting-row-control')!.textContent).not.toContain('更新');
  });
});

describe('「すべて更新」 on a PC', () => {
  beforeEach(() => {
    device.android = false;
  });

  async function updateAll(): Promise<void> {
    await open();
    listButton()!.click();
    await vi.waitFor(() => expect(device.batch).not.toBeNull());
  }

  it('shows each app as done as soon as it is, while the batch goes on (Windows installs one after another)', async () => {
    await updateAll();
    expect(rows()).toEqual({ Disnans: 'ダウンロード中', Fixplor: 'ダウンロード中', Pinohub: 'ダウンロード中' });
    device.states = { disnans: 'installing', fixplor: 'waiting', pinohub: 'waiting' };
    await vi.waitFor(() => expect(rows()).toEqual({ Disnans: 'インストール中', Fixplor: '待機中', Pinohub: '待機中' }));

    device.installed.disnans = '1.1.0';
    device.states = { fixplor: 'installing', pinohub: 'waiting' };
    device.done = [{ id: 'disnans', ok: true, version: '1.1.0' }];
    await vi.waitFor(() => expect(shows('Disnans')).toBe('開く'));
    expect(lines('Disnans')).toEqual(['v1.1.0']);
    expect(shows('Fixplor')).toBe('インストール中');
    expect(shows('Pinohub')).toBe('待機中');

    // Failed: said at once. Its 更新 waits for the batch that still has Pinohub
    device.states = { pinohub: 'waiting' };
    device.done = [...device.done, { id: 'fixplor', ok: false, code: 'install_failed', message: 'x' }];
    await vi.waitFor(() => expect(shows('Fixplor')).toBe('更新（押せない）'));
    expect(lines('Fixplor')).toContain('インストールに失敗しました（x）');
    expect(shows('Pinohub')).toBe('待機中');

    device.batch!({ results: [...device.done, { id: 'pinohub', ok: false, code: 'skipped', message: SKIPPED }] });
    await vi.waitFor(() => expect(rows()).toEqual({ Disnans: '開く', Fixplor: '更新', Pinohub: '更新' }));
    expect(lines('Pinohub')).toContain(SKIPPED);
  });

  it('shows Pinohub as waiting, not as 更新, while it has not restarted into what is installed (Linux)', async () => {
    device.pending = '0.4.0';
    page = mount(Apps, { target: document.body });
    await vi.waitFor(() => expect(rows()).toEqual({ Disnans: '更新', Fixplor: '更新', Pinohub: '待機中' }));
    expect(listButton()!.textContent).toContain('すべて更新（2）');
    expect(catalog.updates).toBe(2);

    // A release newer than the installed one is offered
    device.pending = '0.3.5';
    await catalog.loadApps(true);
    expect(shows('Pinohub')).toBe('更新');
  });

  it('keeps Pinohub in progress while its installer ends the app (Windows)', async () => {
    await updateAll();
    device.states = { pinohub: 'installing' };
    await vi.waitFor(() => expect(shows('Pinohub')).toBe('インストール中'));
    device.installed.disnans = '1.1.0';
    device.installed.fixplor = '1.2.0';
    // The answer comes while the app is ending, and the installed versions are not read again in time
    device.hold = true;
    device.batch!({
      results: [
        { id: 'disnans', ok: true, version: '1.1.0' },
        { id: 'fixplor', ok: true, version: '1.2.0' },
        { id: 'pinohub', ok: true, version: '0.4.0' },
      ],
      restarting: true,
    });
    await vi.waitFor(() => expect(rows()).toEqual({ Disnans: '開く', Fixplor: '開く', Pinohub: 'インストール中' }));
    expect(listButton()).toBeUndefined();
  });
});

describe('the question before an update', () => {
  const update = (name: string) => row(name).querySelector('button')!.click();

  it('is not asked on a PC without work in progress, not even for Pinohub', async () => {
    device.android = false;
    await open();
    update('Pinohub');
    await vi.waitFor(() => expect(device.installs.has('pinohub')).toBe(true));
    expect(device.confirm).not.toHaveBeenCalled();
  });

  it('names the work on a PC', async () => {
    device.android = false;
    device.work = [{ id: 'fixplor', name: 'Fixplor', work: ['ファイル操作中'], mark: 'f:1' }];
    await open();
    update('Fixplor');
    await vi.waitFor(() => expect(device.installs.has('fixplor')).toBe(true));
    expect(device.confirm).toHaveBeenCalledWith({ title: '中断して更新しますか？', body: 'Fixplor: ファイル操作中', okLabel: '更新' });
  });

  it('is not asked on Android without work in progress, not even for Pinohub', async () => {
    device.android = true;
    await open();
    update('Pinohub');
    await vi.waitFor(() => expect(device.installs.has('pinohub')).toBe(true));
    expect(device.confirm).not.toHaveBeenCalled();
  });

  it('names the work on Android, and installs nothing when cancelled', async () => {
    device.android = true;
    device.work = [{ id: 'disnans', name: 'Disnans', work: ['通話中', '送信中'], mark: 'd:1' }];
    device.confirm.mockResolvedValueOnce(false);
    await open();
    listButton()!.click();
    await vi.waitFor(() => expect(device.confirm).toHaveBeenCalledOnce());
    expect(device.confirm).toHaveBeenCalledWith({ title: '中断して更新しますか？', body: 'Disnans: 通話中・送信中', okLabel: '更新' });
    await vi.waitFor(() => expect(rows()).toEqual({ Disnans: '更新', Fixplor: '更新', Pinohub: '更新' }));
    expect(device.installs.size).toBe(0);
  });
});

describe('while Pinohub updates from the settings screen', () => {
  const held = { Disnans: '更新（押せない）', Fixplor: '更新（押せない）', Pinohub: '更新（押せない）' };

  it('holds the installs of a PC back until the new version is in', async () => {
    device.android = false;
    await open();
    updater.state = { kind: 'installing' };
    expect(rows()).toEqual(held);
    expect(listButton()!.disabled).toBe(true);

    // dpkg is over and only the restart waits
    device.pending = '0.4.0';
    await catalog.loadApps(false);
    expect(rows()).toEqual({ Disnans: '更新', Fixplor: '更新', Pinohub: '待機中' });
    expect(listButton()!.disabled).toBe(false);
  });

  it('does not hold them on Android, where an install waits its turn', async () => {
    device.android = true;
    await open();
    updater.state = { kind: 'installing' };
    expect(rows()).toEqual({ Disnans: '更新', Fixplor: '更新', Pinohub: '更新' });
  });
});

describe('one app\'s 更新', () => {
  it('goes straight to the updated state, before the list is read again', async () => {
    device.android = false;
    await open();
    row('Disnans').querySelector('button')!.click();
    await vi.waitFor(() => expect(shows('Disnans')).toBe('ダウンロード中'));
    device.hold = true;
    end('disnans', { ok: true, version: '1.1.0' });
    await vi.waitFor(() => expect(shows('Disnans')).toBe('開く'));
    expect(lines('Disnans')).toEqual(['v1.1.0']);
  });
});
