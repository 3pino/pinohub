// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { flushSync, mount, unmount } from 'svelte';
import Sync from './Sync.svelte';
import { native } from '../../lib/native';
import { sync } from '../../lib/syncState.svelte';
import { ui } from '../../lib/ui.svelte';
import type { Confirm, SyncCheck, SyncFolder, SyncView } from '../../lib/sync';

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
    syncRevert: vi.fn(async () => true),
    syncHistory: vi.fn(),
    syncConflicts: vi.fn(),
    syncConflict: vi.fn(),
    syncResolve: vi.fn(async () => {}),
    syncVersions: vi.fn(),
    syncAffected: vi.fn(),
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
  removing: false,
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

const change = (over: Partial<Confirm>): Confirm => ({
  token: 't',
  source: 'server',
  deleted: 0,
  changed: 0,
  added: 0,
  rolledBack: false,
  joining: false,
  ...over,
});

/** A new folder of the share and an empty one of this device. */
const nothing: SyncCheck = {
  exists: false,
  localFiles: 0,
  localBytes: 0,
  remoteKnown: true,
  remoteFiles: 0,
  remoteBytes: 0,
  different: 0,
  differentPaths: [],
  localOnly: 0,
  remoteOnly: 0,
  unsyncable: 0,
  tools: [],
  policy: null,
};

let view: SyncView;
let page: ReturnType<typeof mount> | undefined;

beforeEach(() => {
  vi.mocked(native.syncRevert).mockResolvedValue(true);
  view = { folders: [], attention: 0, unreadable: false };
  vi.mocked(native.syncStatus).mockImplementation(async () => view);
  vi.mocked(native.syncServerState).mockResolvedValue('ok');
});

afterEach(async () => {
  if (page) await unmount(page);
  page = undefined;
  ui.syncPages = [];
  sync.view = null;
  document.body.innerHTML = '';
  vi.restoreAllMocks();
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
      unreadable: false,
      folders: [
        folder({ state: 'confirm', confirm: change({ token: 't1', source: 'this', deleted: 240 }) }),
      ],
    };
    const asked = vi.spyOn(ui, 'confirm');
    const told = vi.spyOn(ui, 'toast');
    await open();
    expect(text()).toContain('確認が必要');
    expect(text()).toContain('このデバイス → 共有 削除 240 件');
    press('元に戻す');
    await vi.waitFor(() => expect(native.syncRevert).toHaveBeenCalledWith('f', 't1'));
    await vi.waitFor(() => expect(told).toHaveBeenCalledWith('元に戻しました'));
    // Bringing back deleted files takes nothing away: not asked
    expect(asked).not.toHaveBeenCalled();
    expect(native.syncApprove).not.toHaveBeenCalled();
  });

  it('says before 「元に戻す」 what it replaces, and not that it is done before it is', async () => {
    view = {
      attention: 1,
      unreadable: false,
      folders: [
        folder({ state: 'confirm', confirm: change({ token: 't2', source: 'server', changed: 40 }) }),
      ],
    };
    const asked = vi.spyOn(ui, 'confirm').mockResolvedValue(false);
    const told = vi.spyOn(ui, 'toast');
    vi.mocked(native.syncRevert).mockResolvedValue(false);
    await open();
    expect(text()).toContain('共有 → このデバイス 変更 40 件');
    press('元に戻す');
    await vi.waitFor(() =>
      expect(asked).toHaveBeenCalledWith(
        expect.objectContaining({
          title: '変更 40 件を元に戻しますか？',
          body: 'このデバイスの内容が、他のデバイスにも反映されます。',
        }),
      ),
    );
    expect(native.syncRevert).not.toHaveBeenCalled();
    asked.mockResolvedValue(true);
    await vi.waitFor(() => expect(button('元に戻す').disabled).toBe(false));
    press('元に戻す');
    await vi.waitFor(() => expect(native.syncRevert).toHaveBeenCalledWith('f', 't2'));
    await vi.waitFor(() => expect(button('元に戻す').disabled).toBe(false));
    expect(told).not.toHaveBeenCalled();
    // 「反映」 is made by the cycle which follows: nothing is said to be done
    press('反映');
    await vi.waitFor(() => expect(native.syncApprove).toHaveBeenCalledWith('f', 't2'));
    await vi.waitFor(() => expect(button('反映').disabled).toBe(false));
    expect(told).not.toHaveBeenCalled();
  });

  it('asks right after adding which of the two contents it is to be', async () => {
    view = {
      attention: 1,
      unreadable: false,
      folders: [folder({ state: 'confirm', confirm: change({ token: 'j', changed: 40, joining: true }) })],
    };
    const asked = vi.spyOn(ui, 'confirm').mockResolvedValue(false);
    const told = vi.spyOn(ui, 'toast');
    vi.mocked(native.syncAffected).mockResolvedValue([{ path: 'a.md', deleted: false }]);
    await open();
    expect(text()).toContain('内容が違うファイル 40 件');
    expect(() => button('反映')).toThrow();
    expect(() => button('元に戻す')).toThrow();
    // The files are asked for when the list is opened
    expect(native.syncAffected).not.toHaveBeenCalled();
    (document.querySelector('details') as HTMLDetailsElement).open = true;
    await vi.waitFor(() => expect(text()).toContain('a.md'));
    expect(native.syncAffected).toHaveBeenCalledWith('f', 'j');
    // This device's content reaches the other devices: asked first
    press('このデバイスの内容にする');
    await vi.waitFor(() =>
      expect(asked).toHaveBeenCalledWith(
        expect.objectContaining({ body: '内容が違うファイル 40 件が、他のデバイスにも反映されます。', danger: true }),
      ),
    );
    expect(native.syncRevert).not.toHaveBeenCalled();
    asked.mockResolvedValue(true);
    await vi.waitFor(() => expect(button('このデバイスの内容にする').disabled).toBe(false));
    press('このデバイスの内容にする');
    await vi.waitFor(() => expect(native.syncRevert).toHaveBeenCalledWith('f', 'j'));
    await vi.waitFor(() => expect(told).toHaveBeenCalledWith('このデバイスの内容にしました'));
    await vi.waitFor(() => expect(button('共有の内容にする').disabled).toBe(false));
    press('共有の内容にする');
    await vi.waitFor(() => expect(native.syncApprove).toHaveBeenCalledWith('f', 'j'));
  });

  it('says how many new files 「元に戻す」 takes off the share', async () => {
    view = {
      attention: 1,
      unreadable: false,
      folders: [
        folder({ state: 'confirm', confirm: change({ token: 's2', source: 'share', changed: 40, added: 3 }) }),
      ],
    };
    const asked = vi.spyOn(ui, 'confirm').mockResolvedValue(true);
    await open();
    expect(text()).toContain('共有 変更 40 件・追加 3 件');
    press('元に戻す');
    await vi.waitFor(() =>
      expect(asked).toHaveBeenCalledWith(
        expect.objectContaining({
          title: '変更 40 件を元に戻しますか？',
          body: '共有のファイルは前の内容になります。追加の 3 件は、共有から削除します。履歴から戻せます。',
          danger: true,
        }),
      ),
    );
    await vi.waitFor(() => expect(native.syncRevert).toHaveBeenCalledWith('f', 's2'));
  });

  it('has no list of files for a change of the share itself', async () => {
    view = {
      attention: 1,
      unreadable: false,
      folders: [folder({ state: 'confirm', confirm: change({ token: 's', source: 'share', deleted: 40 }) })],
    };
    await open();
    expect(document.querySelector('details')).toBeNull();
  });

  it('says that a folder is being stopped or brought back', async () => {
    view = {
      attention: 0,
      unreadable: false,
      folders: [folder({ state: 'pausing', paused: true }), folder({ id: 'g', name: 'work', state: 'reverting' })],
    };
    await open();
    expect(text()).toContain('停止処理中');
    expect(text()).toContain('元に戻す処理中');
  });

  it('keeps 「解除」 off while a folder is being removed', async () => {
    view = { attention: 0, unreadable: false, folders: [folder({ state: 'pausing', removing: true })] };
    await open();
    press('notes');
    expect(text()).toContain('停止処理中');
    expect(button('同期を解除').disabled).toBe(true);
  });

  it('does not offer to add while the list of folders cannot be read', async () => {
    view = { attention: 0, unreadable: true, folders: [] };
    await open();
    expect(text()).toContain('同期の設定を読み込めません');
    expect(text()).not.toContain('同期フォルダはありません');
    expect(button('追加').disabled).toBe(true);
  });

  it('lists the history in steps, all of it', async () => {
    view = { attention: 0, unreadable: false, folders: [folder()] };
    vi.mocked(native.syncHistory).mockResolvedValue(
      Array.from({ length: 450 }, (_, i) => ({
        path: `${i}.md`,
        atMs: 0,
        deleted: false,
        device: 'NucBox',
        thisDevice: true,
      })),
    );
    ui.syncPages = [{ name: 'history', id: 'f' }];
    await open();
    await vi.waitFor(() => expect(text()).toContain('199.md'));
    expect(text()).not.toContain('200.md');
    press('続きを表示');
    press('続きを表示');
    expect(text()).toContain('449.md');
    expect(text()).not.toContain('続きを表示');
  });

  it('leads from a conflict to the two versions, and keeps the chosen one', async () => {
    view = { attention: 1, unreadable: false, folders: [folder({ conflicts: 1 })] };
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
    view = { attention: 0, unreadable: false, folders: [folder()] };
    vi.mocked(native.syncVersions).mockResolvedValue({
      versions: [
        { version: 'v2', atMs: 0, size: 10, current: true, device: 'NucBox', thisDevice: true },
        { version: 'v1', atMs: 0, size: 5, current: false, device: '', thisDevice: false },
      ],
      next: null,
    });
    ui.syncPages = [{ name: 'versions', id: 'f', path: 'dir/a.md' }];
    await open();
    await vi.waitFor(() => expect(text()).toContain('共有から'));
    flushSync();
    press('戻す');
    await vi.waitFor(() => expect(native.syncRestore).toHaveBeenCalledWith('f', 'dir/a.md', 'v1', 'v2'));
  });

  it('reads the older versions when they are asked for', async () => {
    view = { attention: 0, unreadable: false, folders: [folder()] };
    const version = (n: number) => ({ version: `v${n}`, atMs: 0, size: n, current: n === 2, device: '', thisDevice: false });
    vi.mocked(native.syncVersions).mockImplementation(async (_, __, before) =>
      before === null ? { versions: [version(2)], next: 'v2' } : { versions: [version(1)], next: null },
    );
    ui.syncPages = [{ name: 'versions', id: 'f', path: 'a.md' }];
    await open();
    await vi.waitFor(() => expect(text()).toContain('続きを表示'));
    flushSync();
    press('続きを表示');
    await vi.waitFor(() => expect(native.syncVersions).toHaveBeenLastCalledWith('f', 'a.md', 'v2'));
    await vi.waitFor(() => expect(text()).not.toContain('続きを表示'));
    flushSync();
    // The version of the older page is compared with the current one of the newest
    press('戻す');
    await vi.waitFor(() => expect(native.syncRestore).toHaveBeenCalledWith('f', 'a.md', 'v1', 'v2'));
  });

  it('shows what stops a folder on its page', async () => {
    view = { attention: 1, unreadable: false, folders: [folder({ state: 'server_changed', policy: null })] };
    await open();
    press('notes');
    expect(text()).toContain('サーバーが変更されました');
    expect(text()).toContain('同期を解除');
  });

  it('shows the counts of both sides and another tool before a folder is added', async () => {
    vi.mocked(native.syncPickFolder).mockResolvedValue('/home/u/notes');
    vi.mocked(native.syncCheck).mockResolvedValue({
      ...nothing,
      localFiles: 525,
      localBytes: 222 * 1024 * 1024,
      // A server which cannot count a folder before it is registered
      remoteKnown: false,
      unsyncable: 4,
      tools: ['Syncthing'],
      policy: null,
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
    // What could not be counted has no 「0 件」
    expect([...document.querySelectorAll('.modal dt')].map((d) => d.textContent)).toEqual([
      'このデバイス',
      '同期できないファイル',
    ]);
    press('開始');
    await vi.waitFor(() => expect(native.syncAdd).toHaveBeenCalledWith('/home/u/notes', 'notes', true));
    await vi.waitFor(() => expect(document.querySelector('.modal')).toBeNull());
    // Another name which was tried before may be left registered
    expect(native.syncCancelAdd).toHaveBeenCalled();
  });

  it('says what 「開始」 replaces and how the folder of the share settles conflicts', async () => {
    vi.mocked(native.syncPickFolder).mockResolvedValue('/home/u/notes');
    vi.mocked(native.syncCheck).mockResolvedValue({
      ...nothing,
      exists: true,
      localFiles: 3,
      localBytes: 30,
      remoteFiles: 5,
      remoteBytes: 50,
      different: 2,
      differentPaths: ['a.md', 'b/c.md'],
      localOnly: 1,
      remoteOnly: 3,
      policy: 'manual',
    });
    await open();
    await vi.waitFor(() => expect(button('追加').disabled).toBe(false));
    press('追加');
    (document.querySelector('.modal .btn') as HTMLButtonElement).click();
    await vi.waitFor(() => expect(text()).toContain('共有の内容に置き換え'));
    flushSync();
    expect(text()).toMatch(/共有の内容に置き換え ?2 件/);
    expect(text()).toMatch(/競合したとき ?手動で選択/);
    expect(text()).toMatch(/共有 ?5 件/);
    expect(text()).toMatch(/共有に追加 ?1 件/);
    expect(text()).toMatch(/このデバイスに追加 ?3 件/);
    (document.querySelector('.modal details') as HTMLDetailsElement).open = true;
    await vi.waitFor(() => expect(text()).toContain('b/c.md'));
    // What was compared is added as it is
    vi.mocked(native.syncAdd).mockResolvedValue(true);
    press('開始');
    await vi.waitFor(() => expect(native.syncAdd).toHaveBeenCalledWith('/home/u/notes', 'notes', false));
  });

  it('shows what would be replaced before adding a folder of the share which holds files', async () => {
    vi.mocked(native.syncPickFolder).mockResolvedValue('/home/u/notes');
    const share = { ...nothing, localFiles: 2, localBytes: 20, remoteFiles: 7, remoteBytes: 70 };
    // Not registered: the two sides are compared only after it is
    vi.mocked(native.syncCheck)
      .mockResolvedValueOnce(share)
      .mockResolvedValue({ ...share, exists: true, different: 1, differentPaths: ['a.md'], remoteOnly: 6, policy: 'manual' });
    vi.mocked(native.syncAdd).mockResolvedValue(false);
    await open();
    await vi.waitFor(() => expect(button('追加').disabled).toBe(false));
    press('追加');
    (document.querySelector('.modal .btn') as HTMLButtonElement).click();
    await vi.waitFor(() => expect(text()).toMatch(/共有 ?7 件/));
    flushSync();
    press('開始');
    await vi.waitFor(() => expect(native.syncAdd).toHaveBeenCalledWith('/home/u/notes', 'notes', true));
    await vi.waitFor(() => expect(text()).toMatch(/共有の内容に置き換え ?1 件/));
    expect(document.querySelector('.modal')).not.toBeNull();
  });

  it('names the share after the folder chosen last, until a name is typed', async () => {
    vi.mocked(native.syncCheck).mockReturnValue(new Promise(() => {}));
    await open();
    await vi.waitFor(() => expect(button('追加').disabled).toBe(false));
    press('追加');
    const pick = async (path: string) => {
      vi.mocked(native.syncPickFolder).mockResolvedValue(path);
      (document.querySelector('.modal .btn') as HTMLButtonElement).click();
      await vi.waitFor(() => expect(document.querySelector('.modal output')!.textContent).toBe(path));
      flushSync();
    };
    const name = () => (document.querySelector('#sync-share') as HTMLInputElement).value;
    await pick('/home/u/a');
    expect(name()).toBe('a');
    await pick('/home/u/b');
    expect(name()).toBe('b');
    const input = document.querySelector('#sync-share') as HTMLInputElement;
    input.value = 'mine';
    input.dispatchEvent(new Event('input', { bubbles: true }));
    flushSync();
    await pick('/home/u/c');
    expect(name()).toBe('mine');
  });

  it('unregisters what a closed dialog left', async () => {
    await open();
    await vi.waitFor(() => expect(button('追加').disabled).toBe(false));
    press('追加');
    press('キャンセル');
    await vi.waitFor(() => expect(native.syncCancelAdd).toHaveBeenCalled());
  });
});
