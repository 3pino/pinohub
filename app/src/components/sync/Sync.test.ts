// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { flushSync, mount, unmount } from 'svelte';
import Sync from './Sync.svelte';
import { native } from '../../lib/native';
import { sync } from '../../lib/syncState.svelte';
import { ui } from '../../lib/ui.svelte';
import type { SyncFolder, SyncView } from '../../lib/sync';

vi.mock('../../lib/native', () => ({
  isAndroid: false,
  native: {
    syncStatus: vi.fn(),
    syncServerState: vi.fn(),
    syncServerFolders: vi.fn(),
    syncPickFolder: vi.fn(),
    syncCheck: vi.fn(),
    syncAdd: vi.fn(),
    syncCancelAdd: vi.fn(async () => {}),
    syncApprove: vi.fn(async () => {}),
    syncRevert: vi.fn(async () => {}),
    syncConflicts: vi.fn(),
    syncConflict: vi.fn(),
    syncResolve: vi.fn(async () => {}),
    syncVersions: vi.fn(),
    syncRestore: vi.fn(async () => {}),
    syncSetPaused: vi.fn(async () => {}),
    syncRemove: vi.fn(async () => {}),
  },
}));
vi.mock('../../lib/hub.svelte', () => ({ hub: { server: { url: 'http://s', state: 'connected' } } }));
// jsdom has no animations
vi.mock('@3pino/ui-kit-web/slide.svelte', () => ({ watchSubSlide: () => {} }));

const folder = (over: Partial<SyncFolder> = {}): SyncFolder => ({
  id: 'f',
  name: 'notes',
  path: 'notes',
  root: '~/notes',
  state: 'up_to_date',
  paused: false,
  conflicts: 0,
  problems: 0,
  transferred: 0,
  confirm: null,
  policy: 'manual',
  excludes: [],
  lastSyncedMs: 0,
  stale: false,
  watchFailed: false,
  ...over,
});

let view: SyncView;
let page: ReturnType<typeof mount> | undefined;

beforeEach(() => {
  view = { folders: [], attention: 0 };
  vi.mocked(native.syncStatus).mockImplementation(async () => view);
  vi.mocked(native.syncServerState).mockResolvedValue('ok');
});

afterEach(async () => {
  if (page) await unmount(page);
  page = undefined;
  ui.syncPages = [];
  sync.view = null;
  document.body.innerHTML = '';
  vi.clearAllMocks();
});

const text = () => document.body.textContent!.replace(/\s+/g, ' ');
const button = (name: string): HTMLButtonElement => {
  const found = [...document.querySelectorAll('button')].find(
    (b) => (b.getAttribute('aria-label') ?? b.textContent?.trim()) === name,
  );
  if (!found) throw new Error(`no button: ${name}\n${text()}`);
  return found;
};
const press = (name: string) => {
  button(name).click();
  flushSync();
};

async function open(): Promise<void> {
  page = mount(Sync, { target: document.body });
  flushSync();
  await vi.waitFor(() => expect(sync.view).not.toBeNull());
  flushSync();
}

describe('the sync screen', () => {
  it('says that it is a beta, and offers to add a folder once the server can synchronise', async () => {
    await open();
    expect(text()).toContain('ベータ');
    expect(text()).toContain('同期フォルダはありません');
    await vi.waitFor(() => expect(button('追加').disabled).toBe(false));
  });

  it('keeps 「追加」 off for a server which cannot synchronise', async () => {
    vi.mocked(native.syncServerState).mockResolvedValue('unsupported');
    await open();
    await vi.waitFor(() => expect(text()).toContain('サーバーが未対応です'));
    expect(button('追加').disabled).toBe(true);
  });

  it('asks about a large change on the list, with 「反映」 and 「元に戻す」', async () => {
    view = {
      attention: 1,
      folders: [
        folder({ state: 'confirm', confirm: { token: 't1', source: 'this', deleted: 240, changed: 0, rolledBack: false } }),
      ],
    };
    await open();
    expect(text()).toContain('確認が必要');
    expect(text()).toContain('このデバイス　削除 240 件'.replace(/\s+/g, ' '));
    press('元に戻す');
    await vi.waitFor(() => expect(native.syncRevert).toHaveBeenCalledWith('f', 't1'));
    expect(native.syncApprove).not.toHaveBeenCalled();
  });

  it('leads from a conflict to the two versions, and keeps the chosen one', async () => {
    view = { attention: 1, folders: [folder({ conflicts: 1 })] };
    vi.mocked(native.syncConflicts).mockResolvedValue([
      { id: 'c1', path: 'a.md', atMs: 0, device: 'NucBox', thisDevice: true },
    ]);
    vi.mocked(native.syncConflict).mockResolvedValue({
      id: 'c1',
      path: 'a.md',
      kept: { device: 'NucBox', thisDevice: true, timeMs: 0, size: 4, text: 'here\n' },
      current: { device: 'MINI-S', thisDevice: false, timeMs: 0, size: 5, text: 'there\n' },
      currentVersion: 'v2',
    });
    await open();
    press('notes');
    press('競合 1 件');
    await vi.waitFor(() => expect(text()).toContain('両方を残す'));
    flushSync();
    // One conflict: no list in between, and this device's version is on the left
    expect(ui.syncPages.map((p) => p.name)).toEqual(['folder', 'conflict']);
    expect([...document.querySelectorAll('.version header b')].map((b) => b.textContent)).toEqual(['NucBox', 'MINI-S']);
    expect(document.querySelectorAll('.version pre span.diff')).toHaveLength(2);
    press('NucBox の版');
    await vi.waitFor(() => expect(native.syncResolve).toHaveBeenCalledWith('f', 'c1', 'conflict', 'v2'));
    await vi.waitFor(() => expect(ui.syncPages.map((p) => p.name)).toEqual(['folder']));
  });

  it('restores an earlier version against the current one', async () => {
    view = { attention: 0, folders: [folder()] };
    vi.mocked(native.syncVersions).mockResolvedValue([
      { version: 'v2', atMs: 0, size: 10, current: true, device: 'NucBox', thisDevice: true },
      { version: 'v1', atMs: 0, size: 5, current: false, device: '', thisDevice: false },
    ]);
    ui.syncPages = [{ name: 'versions', id: 'f', path: 'dir/a.md' }];
    await open();
    await vi.waitFor(() => expect(text()).toContain('共有から'));
    flushSync();
    press('戻す');
    await vi.waitFor(() => expect(native.syncRestore).toHaveBeenCalledWith('f', 'dir/a.md', 'v1', 'v2'));
  });

  it('shows what stops a folder on its page', async () => {
    view = { attention: 1, folders: [folder({ state: 'server_changed', policy: null })] };
    await open();
    press('notes');
    expect(text()).toContain('サーバーが変更されました');
    expect(text()).toContain('同期を解除');
  });

  it('shows the counts of both sides and another tool before a folder is added', async () => {
    vi.mocked(native.syncPickFolder).mockResolvedValue('/home/u/notes');
    vi.mocked(native.syncCheck).mockResolvedValue({
      exists: false,
      localFiles: 525,
      localBytes: 222 * 1024 * 1024,
      remoteFiles: 0,
      remoteBytes: 0,
      different: 0,
      unsyncable: 4,
      tools: ['Syncthing'],
    });
    vi.mocked(native.syncAdd).mockResolvedValue(true);
    await open();
    await vi.waitFor(() => expect(button('追加').disabled).toBe(false));
    press('追加');
    expect(button('開始').disabled).toBe(true);
    (document.querySelector('.modal .btn') as HTMLButtonElement).click();
    await vi.waitFor(() => expect(text()).toContain('525 件'));
    flushSync();
    expect(native.syncCheck).toHaveBeenCalledWith('/home/u/notes', 'notes');
    expect(text()).toContain('222 MB');
    expect(text()).toContain('Syncthing が同期しているフォルダです');
    press('開始');
    await vi.waitFor(() => expect(native.syncAdd).toHaveBeenCalledWith('/home/u/notes', 'notes', true));
    await vi.waitFor(() => expect(document.querySelector('.modal')).toBeNull());
    expect(native.syncCancelAdd).not.toHaveBeenCalled();
  });

  it('unregisters what a closed dialog left', async () => {
    await open();
    await vi.waitFor(() => expect(button('追加').disabled).toBe(false));
    press('追加');
    press('キャンセル');
    await vi.waitFor(() => expect(native.syncCancelAdd).toHaveBeenCalled());
  });
});
