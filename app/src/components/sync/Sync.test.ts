// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { flushSync, mount, unmount } from 'svelte';
import Sync from './Sync.svelte';
import { native } from '../../lib/native';
import { sync } from '../../lib/syncState.svelte';
import { ui } from '../../lib/ui.svelte';
import type {
  AppSettingsCheck,
  ChangedFile,
  Confirm,
  Device,
  ExcludeLists,
  ExcludeRow,
  ExcludeTree,
  HistoryEntry,
  ServerFolder,
  ServerView,
  SyncCheck,
  SyncFolder,
  SyncView,
} from '../../lib/sync';

vi.mock('../../lib/native', () => ({
  isAndroid: false,
  native: {
    syncStatus: vi.fn(),
    syncServer: vi.fn(),
    syncShareEntries: vi.fn(),
    syncDefaultFolder: vi.fn(),
    syncPickFolder: vi.fn(),
    syncCheck: vi.fn(),
    syncAdd: vi.fn(),
    syncCancelAdd: vi.fn(async () => {}),
    syncExcludes: vi.fn(),
    syncExcluded: vi.fn(),
    syncSetExcludes: vi.fn(),
    syncParted: vi.fn(),
    syncTree: vi.fn(),
    syncTurn: vi.fn(),
    syncCheckList: vi.fn(async () => []),
    syncApprove: vi.fn(async () => {}),
    syncRevert: vi.fn(async () => true),
    syncRevertChange: vi.fn(),
    syncFiles: vi.fn(),
    syncChanges: vi.fn(),
    syncChange: vi.fn(),
    syncCompare: vi.fn(),
    syncConflicts: vi.fn(),
    syncConflict: vi.fn(),
    syncResolve: vi.fn(async () => {}),
    syncVersions: vi.fn(),
    syncAffected: vi.fn(),
    syncRestore: vi.fn(async () => {}),
    syncSetPaused: vi.fn(async () => {}),
    syncRemove: vi.fn(async () => {}),
    syncRemoveAll: vi.fn(async () => {}),
    syncAppSettingsCheck: vi.fn(),
    syncAppSettingsStart: vi.fn(),
  },
}));
vi.mock('../../lib/hub.svelte', () => ({
  hub: { server: { url: 'http://s', state: 'connected' }, tailnetNames: ['nucbox'] },
}));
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
  lastSyncedMs: 0,
  watchFailed: false,
  unconfirmed: false,
  ...over,
});

const change = (over: Partial<Confirm>): Confirm => ({
  token: 't',
  source: 'server',
  deleted: 0,
  changed: 0,
  added: 0,
  rolledBack: false,
  ...over,
});

const device = (over: Partial<Device> = {}): Device => ({
  id: 'me',
  name: 'NucBox',
  mobile: false,
  status: 'latest',
  pending: 0,
  ...over,
});

const serverFolder = (over: Partial<ServerFolder> = {}): ServerFolder => ({
  id: 'f',
  name: 'notes',
  path: 'notes',
  files: 3,
  bytes: 30,
  devices: [device()],
  ...over,
});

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
  localOnlyBytes: 0,
  remoteOnlyBytes: 0,
  unsyncable: 0,
  excluded: 0,
  tools: [],
  id: null,
  policy: null,
};

const checked = (over: Partial<AppSettingsCheck> = {}): AppSettingsCheck => ({
  exists: false,
  upload: 0,
  download: 0,
  differentPaths: [],
  outdated: [],
  tools: [],
  ...over,
});

const excludeLists = (over: Partial<ExcludeLists> = {}): ExcludeLists => ({
  list: ['*.tmp'],
  defaults: ['*.tmp'],
  outdated: [],
  ...over,
});

const tree = (row: Partial<ExcludeRow> = {}, over: Partial<ExcludeTree> = {}): ExcludeTree => ({
  levels: [
    {
      dir: '',
      rows: [
        { name: 'a.mp4', path: 'a.mp4', dir: false, size: 5, files: 1, excluded: false, locked: false, tags: [], ...row },
      ],
    },
  ],
  conditions: [],
  names: [],
  ...over,
});

let view: SyncView;
let server: ServerView;
let page: ReturnType<typeof mount> | undefined;

beforeEach(() => {
  view = { folders: [], attention: 0, unreadable: false };
  server = { state: 'ok', me: 'me', folders: [] };
  vi.mocked(native.syncStatus).mockImplementation(async () => view);
  vi.mocked(native.syncServer).mockImplementation(async () => server);
  vi.mocked(native.syncRevert).mockResolvedValue(true);
  vi.mocked(native.syncCancelAdd).mockResolvedValue(undefined);
  vi.mocked(native.syncExcluded).mockResolvedValue({ files: 0, names: [] });
  vi.mocked(native.syncSetExcludes).mockResolvedValue(undefined);
  vi.mocked(native.syncAppSettingsCheck).mockResolvedValue(checked());
  vi.mocked(native.syncAppSettingsStart).mockResolvedValue(true);
  vi.mocked(native.syncCheckList).mockResolvedValue([]);
});

afterEach(async () => {
  if (page) await unmount(page);
  page = undefined;
  ui.syncPages = [];
  sync.view = null;
  sync.server = null;
  sync.begin();
  document.body.innerHTML = '';
  vi.restoreAllMocks();
  vi.clearAllMocks();
});

const text = () => document.body.textContent!.replace(/\s+/g, ' ');
const button = (name: string, within: string = 'body'): HTMLButtonElement => {
  const found = [...document.querySelector(within)!.querySelectorAll('button')].find(
    (b) => (b.getAttribute('aria-label') ?? b.textContent?.trim()) === name,
  );
  if (!found) throw new Error(`no button: ${name}\n${text()}`);
  return found;
};
const press = (name: string, within?: string) => {
  button(name, within).click();
  flushSync();
};
const card = (name: string) => {
  const found = [...document.querySelectorAll<HTMLButtonElement>('.sync-card .main')].find(
    (b) => b.querySelector('.name')!.textContent === name,
  );
  if (!found) throw new Error(`no folder: ${name}\n${text()}`);
  found.click();
  flushSync();
};

async function open(): Promise<void> {
  page = mount(Sync, { target: document.body });
  flushSync();
  await vi.waitFor(() => expect(sync.view).not.toBeNull());
  await vi.waitFor(() => expect(sync.server).not.toBeNull());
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
    server.state = 'unsupported';
    await open();
    await vi.waitFor(() => expect(text()).toContain('サーバーが未対応です'));
    expect(button('追加').disabled).toBe(true);
  });

  it('lists every folder with the devices which have it', async () => {
    view.folders = [folder()];
    server.folders = [
      serverFolder({
        devices: [
          device({ id: 'x', name: 'MINI-S' }),
          device(),
          device({ id: 'p', name: 'Pixel 8', mobile: true, status: 'behind', pending: 12, syncedMs: Date.now() - 3 * 86_400_000 }),
        ],
      }),
      serverFolder({ id: 'g', name: 'vault', path: 'vault', devices: [device({ id: 'x', name: 'MINI-S' })] }),
    ];
    await open();
    await vi.waitFor(() => expect(text()).toContain('vault'));
    const names = [...document.querySelectorAll('.sync-card .name')].map((n) => n.textContent);
    expect(names).toEqual(['notes', 'vault']);
    const chips = [...document.querySelector('.sync-card')!.querySelectorAll('.device')].map((d) =>
      d.textContent!.replace(/\s+/g, ' ').trim(),
    );
    expect(chips).toEqual(['NucBox', 'MINI-S', 'Pixel 8 3 日前']);
    expect(document.querySelectorAll('.sync-card')[1]!.textContent).toContain('ダウンロード');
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
    // 「反映」 is made by the cycle which follows
    press('反映');
    await vi.waitFor(() => expect(native.syncApprove).toHaveBeenCalledWith('f', 't2'));
    await vi.waitFor(() => expect(button('反映').disabled).toBe(false));
    expect(told).not.toHaveBeenCalled();
  });

  it('lists the files of a waiting change when they are asked for', async () => {
    view = {
      attention: 1,
      unreadable: false,
      folders: [folder({ state: 'confirm', confirm: change({ token: 'l', deleted: 2 }) })],
    };
    vi.mocked(native.syncAffected).mockResolvedValue([{ path: 'a.md', deleted: true }]);
    await open();
    expect(native.syncAffected).not.toHaveBeenCalled();
    (document.querySelector('details') as HTMLDetailsElement).open = true;
    await vi.waitFor(() => expect(text()).toContain('a.md'));
    expect(native.syncAffected).toHaveBeenCalledWith('f', 'l');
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
      folders: [folder({ state: 'pausing', paused: true }), folder({ id: 'g', name: 'work', path: 'work', state: 'reverting' })],
    };
    await open();
    expect(text()).toContain('停止処理中');
    expect(text()).toContain('元に戻す処理中');
  });

  it('keeps 「解除」 off while a folder is being removed', async () => {
    view = { attention: 0, unreadable: false, folders: [folder({ state: 'pausing', removing: true })] };
    await open();
    card('notes');
    expect(text()).toContain('停止処理中');
    expect(button('このデバイスで解除').disabled).toBe(true);
    expect(button('全デバイスで解除').disabled).toBe(true);
  });

  it('shows the devices on a folder’s page, and removes the folder for all of them when asked', async () => {
    view.folders = [folder()];
    server.folders = [
      serverFolder({ devices: [device(), device({ id: 'x', name: 'MINI-S', status: 'behind', pending: 12 })] }),
    ];
    const asked = vi.spyOn(ui, 'confirm').mockResolvedValue(true);
    await open();
    card('notes');
    expect(text()).toContain('このデバイス ~/notes');
    expect(text()).toContain('MINI-S');
    expect(text()).toContain('未反映 12 件');
    expect(text()).toContain('public/notes');
    expect(text()).not.toContain('同期できないファイル');
    press('全デバイスで解除');
    await vi.waitFor(() => expect(native.syncRemoveAll).toHaveBeenCalledWith('f'));
    expect(asked).toHaveBeenCalledWith(expect.objectContaining({ title: '全デバイスで解除しますか？' }));
    expect(native.syncRemove).not.toHaveBeenCalled();
  });

  it('does not offer to add while the list of folders cannot be read', async () => {
    view = { attention: 0, unreadable: true, folders: [] };
    await open();
    expect(text()).toContain('同期の設定を読み込めません');
    expect(text()).not.toContain('同期フォルダはありません');
    expect(button('追加').disabled).toBe(true);
  });

  const entry = (over: Partial<HistoryEntry> = {}): HistoryEntry => ({
    id: 'c1',
    kind: 'sync',
    device: 'NucBox',
    thisDevice: true,
    atMs: Date.now(),
    counts: { added: 0, changed: 1, deleted: 0, moved: 0 },
    path: 'a.md',
    files: 1,
    targetMs: null,
    gapAfter: false,
    ...over,
  });

  it('lists the history by day, the older entries when they are asked for', async () => {
    view = { attention: 0, unreadable: false, folders: [folder()] };
    const old = new Date(2000, 11, 26, 19, 18).getTime();
    vi.mocked(native.syncChanges).mockImplementation(async (_, before) =>
      before === null
        ? { changes: [entry({ path: '日記/a.md', files: 4, counts: { added: 1, changed: 2, deleted: 0, moved: 1 } })], next: 'c1' }
        : {
            changes: [entry({ id: 'c0', kind: 'share', device: '', thisDevice: false, atMs: old, path: 'b.md' })],
            next: null,
          },
    );
    ui.syncPages = [{ name: 'history', id: 'f' }];
    await open();
    await vi.waitFor(() => expect(text()).toContain('日記/a.md 他 3 件'));
    expect(text()).toMatch(/今日.*NucBox ?追加 1 ?変更 2 ?移動 1/);
    press('続きを表示');
    await vi.waitFor(() => expect(text()).toContain('b.md'));
    expect(native.syncChanges).toHaveBeenLastCalledWith('f', 'c1');
    expect(text()).toContain('2000/12/26');
    expect(text()).toContain('19:18 共有');
    expect(text()).not.toContain('続きを表示');
  });

  it('leads from an entry to the difference of a file, and brings that file back', async () => {
    view = { attention: 0, unreadable: false, folders: [folder()] };
    vi.mocked(native.syncChanges).mockResolvedValue({ changes: [entry()], next: null });
    const before = { hash: 'h1', size: 9 };
    const after = { hash: 'h2', size: 10 };
    vi.mocked(native.syncChange).mockResolvedValue({
      change: entry(),
      files: [{ path: 'dir/a.md', action: 'changed', dir: false, before, after }],
      next: null,
    });
    vi.mocked(native.syncCompare).mockResolvedValue({ kind: 'text', before: 't\nroom B\n', after: 't\nonline\n' });
    vi.mocked(native.syncRevertChange).mockResolvedValue({ reverted: 1, skipped: 0, failed: 0, removed: 0, later: 0 });
    vi.spyOn(ui, 'confirm').mockResolvedValue(true);
    ui.syncPages = [{ name: 'history', id: 'f' }];
    await open();
    await vi.waitFor(() => expect(text()).toContain('a.md'));
    document.querySelector<HTMLButtonElement>('.entry')!.click();
    await vi.waitFor(() => expect(text()).toContain('dir/a.md'));
    flushSync();
    document.querySelector<HTMLButtonElement>('.files button')!.click();
    await vi.waitFor(() => expect(document.querySelector('.diff .add')).not.toBeNull());
    expect(native.syncCompare).toHaveBeenCalledWith('f', 'dir/a.md', before, after);
    expect(document.querySelector('.diff .del span')!.textContent).toBe('room B');
    expect(document.querySelector('.diff .add span')!.textContent).toBe('online');
    press('復元');
    await vi.waitFor(() => expect(native.syncRevertChange).toHaveBeenLastCalledWith('f', 'c1', 'file', 'dir/a.md', false));
  });

  it('takes an entry back after saying how many files it is about, and returns to the history', async () => {
    view = { attention: 0, unreadable: false, folders: [folder()] };
    vi.mocked(native.syncChanges).mockResolvedValue({ changes: [entry()], next: null });
    vi.mocked(native.syncChange).mockResolvedValue({ change: entry(), files: [], next: null });
    vi.mocked(native.syncRevertChange).mockResolvedValue({ reverted: 3, skipped: 1, failed: 0, removed: 2, later: 0 });
    const asked = vi.spyOn(ui, 'confirm').mockResolvedValue(true);
    ui.syncPages = [
      { name: 'history', id: 'f' },
      { name: 'change', id: 'f', change: 'c1' },
    ];
    await open();
    await vi.waitFor(() => expect(text()).toContain('この時点を復元'));
    press('取り消し');
    await vi.waitFor(() => expect(ui.syncPages.map((p) => p.name)).toEqual(['history']));
    expect(asked).toHaveBeenCalledWith(
      expect.objectContaining({
        title: expect.stringContaining('の変更 3 件を取り消しますか？'),
        body: '2 件を削除します。後で変更された 1 件は除きます。',
      }),
    );
    expect(native.syncRevertChange).toHaveBeenLastCalledWith('f', 'c1', 'undo', null, false);
  });

  const diffOf = (file: ChangedFile) => {
    view = { attention: 0, unreadable: false, folders: [folder()] };
    vi.mocked(native.syncCompare).mockResolvedValue({ kind: 'other' });
    ui.syncPages = [{ name: 'diff', id: 'f', entry: entry(), file }];
  };

  it('says before restoring a file that it deletes, and that later changes go', async () => {
    diffOf({ path: 'dir/new.md', action: 'moved', dir: false, from: 'old.md', before: { hash: 'h1', size: 1 }, after: { hash: 'h1', size: 1 } });
    vi.mocked(native.syncRevertChange).mockResolvedValue({ reverted: 1, skipped: 0, failed: 0, removed: 1, later: 1 });
    const asked = vi.spyOn(ui, 'confirm').mockResolvedValue(false);
    await open();
    press('復元');
    await vi.waitFor(() =>
      expect(asked).toHaveBeenCalledWith({
        title: 'new.md を復元しますか？',
        body: '1 件を削除します。後の変更があります。',
        okLabel: '復元',
      }),
    );
    expect(native.syncRevertChange).toHaveBeenCalledTimes(1);
  });

  it('calls it 「削除」 for a file which the entry added', async () => {
    diffOf({ path: 'a.md', action: 'added', dir: false, after: { hash: 'h2', size: 2 } });
    vi.mocked(native.syncRevertChange).mockResolvedValue({ reverted: 1, skipped: 0, failed: 0, removed: 1, later: 1 });
    const asked = vi.spyOn(ui, 'confirm').mockResolvedValue(true);
    const told = vi.spyOn(ui, 'toast');
    await open();
    expect(() => button('復元')).toThrow();
    press('削除');
    await vi.waitFor(() => expect(told).toHaveBeenCalledWith('削除しました'));
    expect(asked).toHaveBeenCalledWith({
      title: 'a.md を削除しますか？',
      body: '後の変更があります。',
      okLabel: '削除',
    });
  });

  it('has nothing to restore for a file which came and went within the entry', async () => {
    diffOf({ path: 'a.md', action: 'deleted', dir: false });
    await open();
    await vi.waitFor(() => expect(text()).toContain('すべての版'));
    expect(() => button('復元')).toThrow();
  });

  it('does not offer to put the folder back to a point which later changes are missing after', async () => {
    view = { attention: 0, unreadable: false, folders: [folder()] };
    vi.mocked(native.syncChange).mockResolvedValue({ change: entry({ gapAfter: true }), files: [], next: null });
    ui.syncPages = [{ name: 'change', id: 'f', change: 'c1' }];
    await open();
    await vi.waitFor(() => expect(button('取り消し')).toBeDefined());
    expect(text()).not.toContain('この時点を復元');
  });

  it('reaches the versions of every file from the history, also where there is no history', async () => {
    view = { attention: 0, unreadable: false, folders: [folder()] };
    vi.mocked(native.syncChanges).mockRejectedValue('サーバーが未対応です');
    vi.mocked(native.syncFiles).mockResolvedValue([
      { path: 'old/a.md', atMs: 0, deleted: true, device: 'NucBox', thisDevice: true },
    ]);
    vi.mocked(native.syncVersions).mockResolvedValue({ versions: [], next: null });
    ui.syncPages = [{ name: 'history', id: 'f' }];
    await open();
    await vi.waitFor(() => expect(text()).toContain('サーバーが未対応です'));
    const row = (name: string) =>
      [...document.querySelectorAll('button')].find((b) => b.textContent!.includes(name))!;
    row('ファイルの版').click();
    await vi.waitFor(() => expect(text()).toContain('old/a.md'));
    expect(native.syncFiles).toHaveBeenCalledWith('f');
    row('old/a.md').click();
    await vi.waitFor(() => expect(native.syncVersions).toHaveBeenCalledWith('f', 'old/a.md', null));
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
    card('notes');
    press('競合 1 件');
    await vi.waitFor(() => expect(text()).toContain('両方を残す'));
    flushSync();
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
    card('notes');
    expect(text()).toContain('サーバーが変更されました');
    expect(text()).toContain('このデバイスで解除');
  });
});

describe('the apps’ settings', () => {
  const settings = (over: Partial<SyncFolder> = {}) =>
    folder({
      id: 's',
      name: 'アプリの設定',
      path: 'apps',
      root: '~/.3pino-works',
      policy: 'latest',
      appSettings: true,
      outdated: [],
      ...over,
    });
  async function startPage(): Promise<void> {
    await open();
    await vi.waitFor(() => expect(button('開始', '.app-settings').disabled).toBe(false));
    press('開始', '.app-settings');
    await vi.waitFor(() => expect(button('開始').disabled).toBe(false));
  }

  it('is always in the list, and shows what 「開始」 does on the first device', async () => {
    server.appSettings = { state: 'ok', folder: null };
    vi.mocked(native.syncAppSettingsCheck).mockResolvedValue(checked({ upload: 3 }));
    await startPage();
    expect(text()).toContain('このデバイスの設定を、他のデバイスで使います');
    expect(text()).toContain('アップロード 3 件');
    expect(native.syncAppSettingsStart).not.toHaveBeenCalled();
    press('開始');
    await vi.waitFor(() => expect(native.syncAppSettingsStart).toHaveBeenCalledWith(null));
    await vi.waitFor(() => expect(ui.syncPages).toEqual([]));
  });

  it('takes the others’ settings on another device, unless this one’s are chosen', async () => {
    server.appSettings = { state: 'ok', folder: serverFolder({ id: 's', path: 'apps' }) };
    vi.mocked(native.syncAppSettingsCheck).mockResolvedValue(
      checked({ exists: true, download: 1, differentPaths: ['fixplor/settings.jsonc'], tools: ['Syncthing'] }),
    );
    await startPage();
    expect(text()).toContain('内容が違う 1 件は、以前の版に残ります');
    expect(text()).toContain('Syncthing が同期しているフォルダです');
    press('開始');
    await vi.waitFor(() => expect(native.syncAppSettingsStart).toHaveBeenLastCalledWith('download'));
    await vi.waitFor(() => expect(ui.syncPages).toEqual([]));

    flushSync();
    press('開始', '.app-settings');
    await vi.waitFor(() => expect(button('開始').disabled).toBe(false));
    press('このデバイス', '.differs');
    press('開始');
    await vi.waitFor(() => expect(native.syncAppSettingsStart).toHaveBeenLastCalledWith('upload'));
  });

  it('counts again where another device started it meanwhile', async () => {
    server.appSettings = { state: 'ok', folder: null };
    vi.mocked(native.syncAppSettingsStart).mockResolvedValue(false);
    await startPage();
    vi.mocked(native.syncAppSettingsCheck).mockResolvedValue(checked({ exists: true, download: 2 }));
    press('開始');
    await vi.waitFor(() => expect(text()).toContain('他のデバイスの設定を使います'));
    expect(ui.syncPages).toEqual([{ name: 'appSettings' }]);
  });

  it('tells when the start page is left, so that a phone’s sync is let go', async () => {
    server.appSettings = { state: 'ok', folder: null };
    await startPage();
    expect(native.syncCancelAdd).not.toHaveBeenCalled();
    ui.closeSyncPage();
    flushSync();
    expect(native.syncCancelAdd).toHaveBeenCalled();
  });

  it('leads to the permission which is missing', async () => {
    server.appSettings = { state: 'ok', folder: null };
    vi.mocked(native.syncAppSettingsCheck).mockRejectedValue('権限が必要');
    const show = vi.spyOn(ui, 'showPermissions').mockImplementation(() => {});
    await open();
    await vi.waitFor(() => expect(button('開始', '.app-settings').disabled).toBe(false));
    press('開始', '.app-settings');
    await vi.waitFor(() => expect(text()).toContain('権限が必要'));
    expect(button('開始').disabled).toBe(true);
    document.querySelector<HTMLElement>('.check-warn')?.click();
    expect(show).toHaveBeenCalled();
    show.mockRestore();
  });

  it('names Widfull where it is to be updated', async () => {
    view = { attention: 0, unreadable: false, folders: [settings({ outdated: ['fixplor', 'widfull'] })] };
    await open();
    expect(text()).toContain('Fixplor・Widfull の更新が必要');
  });

  it('says what starts Kakiume, whose files have not moved yet', async () => {
    view = { attention: 0, unreadable: false, folders: [settings({ outdated: ['fixplor', 'kakiume-layout'] })] };
    server.appSettings = { state: 'ok', folder: serverFolder({ id: 's', path: 'apps' }) };
    await open();
    card('アプリの設定');
    expect(text()).toContain('Fixplor の更新が必要');
    expect(text()).toContain('サインインし直して Kakiume を開くと同期開始');
    expect(text()).not.toContain('kakiume-layout');
  });

  it('has no way to leave it, to open it or to choose what it holds', async () => {
    view = { attention: 0, unreadable: false, folders: [settings({ outdated: ['fixplor'] })] };
    server.appSettings = { state: 'ok', folder: serverFolder({ id: 's', path: 'apps' }) };
    await open();
    expect(document.querySelector('.app-settings')).toBeNull();
    expect(text()).toContain('Fixplor の更新が必要');
    card('アプリの設定');
    expect(text()).toContain('履歴');
    expect(text()).toContain('Fixplor の更新が必要');
    for (const gone of ['対象外', '共有', '解除', '開く']) expect(text()).not.toContain(gone);
    expect(native.syncExcluded).not.toHaveBeenCalled();
  });

  it('hides no folder of the share which has its path', async () => {
    view = { attention: 0, unreadable: false, folders: [settings()] };
    server.folders = [serverFolder({ id: 'g', name: 'apps', path: 'apps' })];
    server.appSettings = { state: 'ok', folder: serverFolder({ id: 's', path: 'apps' }) };
    await open();
    await vi.waitFor(() => {
      const names = [...document.querySelectorAll('.sync-card .name')].map((n) => n.textContent);
      expect(names).toEqual(['アプリの設定', 'apps']);
    });
  });

  it('is started again once what it synchronised with is gone', async () => {
    view = { attention: 1, unreadable: false, folders: [settings({ state: 'remote_missing' })] };
    await open();
    card('アプリの設定');
    expect(text()).toContain('サーバーのフォルダが見つかりません');
    press('開始');
    await vi.waitFor(() => expect(button('開始').disabled).toBe(false));
    press('開始');
    await vi.waitFor(() => expect(native.syncAppSettingsStart).toHaveBeenCalledWith(null));
    await vi.waitFor(() => expect(ui.syncPages).toEqual([]));
  });
});

describe('a new folder', () => {
  const place = (root: string) => ({ root, shown: root.replace('/home/u', '~') });

  async function begin() {
    await open();
    await vi.waitFor(() => expect(button('追加').disabled).toBe(false));
    press('追加');
  }

  it('is named on the share as on this device, with what is sent shown first', async () => {
    vi.mocked(native.syncPickFolder).mockResolvedValue(place('/home/u/notes'));
    vi.mocked(native.syncCheck).mockResolvedValue({
      ...nothing,
      localFiles: 525,
      localBytes: 222 * 1024 * 1024,
      unsyncable: 4,
      tools: ['Syncthing'],
    });
    vi.mocked(native.syncAdd).mockResolvedValue(true);
    await begin();
    expect(button('開始').disabled).toBe(true);
    press('選択');
    await vi.waitFor(() => expect(text()).toContain('525 件'));
    flushSync();
    expect(native.syncCheck).toHaveBeenCalledWith('/home/u/notes', 'notes', null, []);
    expect(text()).toContain('~/notes');
    expect(text()).toContain('public/notes');
    expect(text()).toContain('222 MB');
    expect(text()).toContain('Syncthing が同期しているフォルダです');
    expect([...document.querySelectorAll('.counts dt')].map((d) => d.textContent)).toEqual([
      'アップロード',
      '同期できないファイル',
    ]);
    press('開始');
    await vi.waitFor(() =>
      expect(native.syncAdd).toHaveBeenCalledWith('/home/u/notes', 'notes', true, null, null, []),
    );
    await vi.waitFor(() => expect(ui.syncPages).toEqual([]));
    flushSync();
    // Another name which was tried before may be left registered
    expect(native.syncCancelAdd).toHaveBeenCalled();
  });

  it('shows the differing files of a folder of the share, and takes the chosen side', async () => {
    vi.mocked(native.syncPickFolder).mockResolvedValue(place('/home/u/notes'));
    const share = { ...nothing, localFiles: 2, localBytes: 20, remoteFiles: 7, remoteBytes: 70 };
    // Not registered: the two sides are compared only after it is
    vi.mocked(native.syncCheck)
      .mockResolvedValueOnce(share)
      .mockResolvedValue({
        ...share,
        exists: true,
        different: 1,
        differentPaths: ['a.md'],
        localOnly: 1,
        localOnlyBytes: 4,
        remoteOnly: 6,
        remoteOnlyBytes: 60,
        policy: 'manual',
      });
    vi.mocked(native.syncAdd).mockResolvedValue(false);
    await begin();
    press('選択');
    await vi.waitFor(() => expect(text()).toMatch(/共有のファイル ?7 件/));
    flushSync();
    press('開始');
    await vi.waitFor(() =>
      expect(native.syncAdd).toHaveBeenCalledWith('/home/u/notes', 'notes', true, null, null, []),
    );
    await vi.waitFor(() => expect(text()).toContain('内容が違うファイル 1 件'));
    flushSync();
    expect(text()).toMatch(/ダウンロード ?6 件/);
    expect(text()).toMatch(/アップロード ?1 件/);
    vi.mocked(native.syncAdd).mockResolvedValue(true);
    press('アップロード', '.differs');
    press('開始');
    await vi.waitFor(() =>
      expect(native.syncAdd).toHaveBeenLastCalledWith('/home/u/notes', 'notes', false, 'upload', null, []),
    );
  });

  it('is placed on the share in the chosen folder', async () => {
    vi.mocked(native.syncPickFolder).mockResolvedValue(place('/home/u/notes'));
    vi.mocked(native.syncCheck).mockResolvedValue(nothing);
    server.folders = [serverFolder({ id: 'g', name: 'vault', path: 'work/vault' })];
    vi.mocked(native.syncShareEntries).mockImplementation(async (path) =>
      path === ''
        ? [{ name: 'work', dir: true, size: 0, modifiedMs: 0 }]
        : [
            { name: 'docs', dir: true, size: 0, modifiedMs: 0 },
            { name: 'vault', dir: true, size: 0, modifiedMs: 0 },
            { name: 'a.txt', dir: false, size: 3, modifiedMs: 0 },
          ],
    );
    await begin();
    press('選択');
    await vi.waitFor(() => expect(text()).toContain('public/notes'));
    flushSync();
    press('変更');
    await vi.waitFor(() => expect(text()).toContain('work'));
    flushSync();
    press('work を開く');
    await vi.waitFor(() => expect(text()).toContain('docs'));
    flushSync();
    expect(text()).toContain('同期フォルダ');
    expect(document.querySelector('[aria-label="vault を開く"]')).toBeNull();
    // Nothing selected: the same name, here
    expect(document.querySelector('.chosen')!.textContent).toBe('public/work/notes');
    press('選択', '.footer');
    await vi.waitFor(() => expect(ui.syncPages.map((p) => p.name)).toEqual(['add']));
    await vi.waitFor(() =>
      expect(native.syncCheck).toHaveBeenLastCalledWith('/home/u/notes', 'work/notes', null, []),
    );
  });

  it('leaves out what is chosen from its files, and starts with that', async () => {
    vi.mocked(native.syncPickFolder).mockResolvedValue(place('/home/u/notes'));
    vi.mocked(native.syncCheck).mockResolvedValue({ ...nothing, localFiles: 2, localBytes: 20 });
    vi.mocked(native.syncAdd).mockResolvedValue(true);
    vi.mocked(native.syncExcludes).mockImplementation(async (_, chosen) =>
      excludeLists(chosen?.all ? { list: chosen.all } : {}),
    );
    vi.mocked(native.syncParted).mockResolvedValue({ all: ['*.tmp', '/a.mp4'], here: [] });
    vi.mocked(native.syncTree).mockImplementation(async ({ list }) => tree({ excluded: list.includes('/a.mp4') }));
    vi.mocked(native.syncTurn).mockResolvedValue(['*.tmp', '/a.mp4']);
    await begin();
    press('選択');
    await vi.waitFor(() => expect(text()).toMatch(/対象外 ?0 件/));
    flushSync();
    press('対象外');
    await vi.waitFor(() => expect(text()).toContain('a.mp4'));
    flushSync();
    expect(native.syncTree).toHaveBeenLastCalledWith(
      expect.objectContaining({ id: null, root: '/home/u/notes', selection: '', fresh: true }),
    );
    const box = () => document.querySelector<HTMLInputElement>('.tree-row .checkbox')!;
    box().click();
    await vi.waitFor(() => expect(sync.setup.all).toEqual(['*.tmp', '/a.mp4']));
    expect(native.syncTurn).toHaveBeenCalledWith(['*.tmp'], '', 'a.mp4', false, false);
    await vi.waitFor(() => expect(box().disabled).toBe(false));
    flushSync();
    expect(box().checked).toBe(true);
    // Kept with the folder being added: nothing is written yet
    expect(native.syncSetExcludes).not.toHaveBeenCalled();
    ui.closeSyncPage();
    await vi.waitFor(() => expect(button('開始').disabled).toBe(false));
    press('開始');
    await vi.waitFor(() =>
      expect(native.syncAdd).toHaveBeenCalledWith('/home/u/notes', 'notes', true, null, ['*.tmp', '/a.mp4'], []),
    );
  });

  async function excludePage(row: RegExp = /対象外/) {
    view = { attention: 0, unreadable: false, folders: [folder()] };
    ui.syncPages = [{ name: 'folder', id: 'f' }];
    await open();
    await vi.waitFor(() => expect(text()).toMatch(row));
    flushSync();
    ui.openSyncPage({ name: 'exclude', id: 'f', adding: false });
    flushSync();
    await vi.waitFor(() => expect(native.syncTree).toHaveBeenCalled());
    flushSync();
  }

  const lines = (label: string) => document.querySelector<HTMLTextAreaElement>(`textarea[aria-label="${label}"]`)!;
  const type = (label: string, value: string) => {
    lines(label).value = value;
    lines(label).dispatchEvent(new Event('input', { bubbles: true }));
    flushSync();
  };

  it('writes the one list of a folder, and shows the mistakes before it is written', async () => {
    vi.mocked(native.syncExcluded).mockResolvedValue({ files: 13, names: ['phone'] });
    vi.mocked(native.syncExcludes).mockResolvedValue(excludeLists({ defaults: ['.git/'] }));
    vi.mocked(native.syncTree).mockResolvedValue(tree());
    await excludePage(/対象外 ?tailnet に無いデバイス名: phone ?13 件/);
    press('指定');
    await vi.waitFor(() => expect(lines('対象外の指定').value).toBe('*.tmp'));

    vi.mocked(native.syncCheckList).mockResolvedValueOnce(['1 行目: 無い条件「andriod」']);
    type('対象外の指定', 'andriod: a');
    press('保存');
    await vi.waitFor(() => expect(text()).toContain('1 行目: 無い条件「andriod」'));
    expect(native.syncSetExcludes).not.toHaveBeenCalled();

    type('対象外の指定', 'android: videos/\n\n');
    press('保存');
    await vi.waitFor(() => expect(native.syncSetExcludes).toHaveBeenCalledWith('f', ['android: videos/'], ['*.tmp']));
    await vi.waitFor(() => expect(button('保存').disabled).toBe(false));
    flushSync();
    press('初期値に戻す');
    expect(lines('対象外の指定').value).toBe('.git/');
    vi.mocked(native.syncSetExcludes).mockRejectedValueOnce('他のデバイスで指定が変わりました');
    press('保存');
    await vi.waitFor(() => expect(native.syncSetExcludes).toHaveBeenLastCalledWith('f', ['.git/'], ['*.tmp']));
    await vi.waitFor(() => expect(lines('対象外の指定').value).toBe('*.tmp'));
  });

  it('reads the list again once a save which was not confirmed is looked up', async () => {
    vi.mocked(native.syncExcludes).mockResolvedValue(excludeLists({ list: ['*.tmp', 'this:', '  /own/', '  /video/'] }));
    vi.mocked(native.syncTree).mockResolvedValue(tree());
    await excludePage();
    press('指定');
    await vi.waitFor(() => expect(lines('対象外の指定').value).toContain('/own/'));
    view = { ...view, folders: [folder({ unconfirmed: true })] };
    await sync.refresh();
    flushSync();
    expect(text()).toContain('保存を確認できていません');

    vi.mocked(native.syncExcludes).mockResolvedValue(excludeLists({ list: ['*.tmp', 'this:', '  /video/'] }));
    view = { ...view, folders: [folder()] };
    await sync.refresh();
    await vi.waitFor(() => expect(lines('対象外の指定').value).toBe('*.tmp\nthis:\n  /video/'));
    expect(text()).not.toContain('保存を確認できていません');
  });

  it('has this device\'s own lines in the one list, under this:', async () => {
    const list = ['*.tmp', 'this:', '  /video/'];
    vi.mocked(native.syncExcludes).mockResolvedValue(excludeLists({ list, outdated: ['tab'] }));
    vi.mocked(native.syncTree).mockResolvedValue(tree({ tags: ['this'] }));
    await excludePage();
    expect(text()).toContain('更新前のデバイス: tab');
    expect(document.querySelector('.tree-row .tag')!.textContent).toBe('このデバイス');
    press('指定');
    await vi.waitFor(() => expect(lines('対象外の指定').value).toBe(list.join('\n')));
    type('対象外の指定', `${list.join('\n')}\n  *.mp4\n`);
    press('保存');
    await vi.waitFor(() => expect(native.syncSetExcludes).toHaveBeenCalledWith('f', [...list, '  *.mp4'], list));
  });

  it('writes what is chosen for this device from the files', async () => {
    const next = ['*.tmp', 'this:', '  /a.mp4'];
    vi.mocked(native.syncExcludes).mockResolvedValue(excludeLists());
    vi.mocked(native.syncTree).mockResolvedValue(tree({ tags: ['android'] }, { names: ['phone'] }));
    vi.mocked(native.syncTurn).mockResolvedValue(next);
    await excludePage();
    expect(text()).toContain('tailnet に無いデバイス名: phone');
    expect(document.querySelector('.tree-row .tag')!.textContent).toBe('Android');
    const select = document.querySelector<HTMLSelectElement>('select[aria-label="条件"]')!;
    select.value = 'this';
    select.dispatchEvent(new Event('change', { bubbles: true }));
    await vi.waitFor(() =>
      expect(native.syncTree).toHaveBeenLastCalledWith(expect.objectContaining({ selection: 'this' })),
    );
    flushSync();
    document.querySelector<HTMLInputElement>('.tree-row .checkbox')!.click();
    await vi.waitFor(() => expect(native.syncTurn).toHaveBeenCalledWith(['*.tmp'], 'this', 'a.mp4', false, false));
    await vi.waitFor(() => expect(native.syncSetExcludes).toHaveBeenCalledWith('f', next, ['*.tmp']));
  });
});

describe('a folder of another device', () => {
  // On Android, leaving it lets the sync's process go
  it('tells that the download screen was left', async () => {
    server.folders = [serverFolder({ devices: [device({ id: 'x', name: 'MINI-S' })] })];
    vi.mocked(native.syncDefaultFolder).mockResolvedValue(null);
    await open();
    await vi.waitFor(() => expect(text()).toContain('ダウンロード'));
    flushSync();
    card('notes');
    await vi.waitFor(() => expect(native.syncDefaultFolder).toHaveBeenCalledWith('notes'));
    expect(native.syncCancelAdd).not.toHaveBeenCalled();
    ui.closeSyncPage();
    flushSync();
    expect(native.syncCancelAdd).toHaveBeenCalled();
  });

  it('is downloaded to the offered place with one press', async () => {
    server.folders = [serverFolder({ devices: [device({ id: 'x', name: 'MINI-S' })] })];
    vi.mocked(native.syncDefaultFolder).mockResolvedValue({ root: '/home/u/Documents/notes', shown: '~/Documents/notes' });
    vi.mocked(native.syncCheck).mockResolvedValue({ ...nothing, exists: true, remoteOnly: 3, remoteOnlyBytes: 30 });
    vi.mocked(native.syncAdd).mockResolvedValue(true);
    await open();
    await vi.waitFor(() => expect(text()).toContain('ダウンロード'));
    flushSync();
    card('notes');
    await vi.waitFor(() => expect(text()).toMatch(/ダウンロード ?3 件/));
    flushSync();
    expect(native.syncDefaultFolder).toHaveBeenCalledWith('notes');
    expect(text()).toContain('~/Documents/notes');
    expect(text()).toContain('MINI-S');
    press('ダウンロード', '.footer');
    await vi.waitFor(() =>
      expect(native.syncAdd).toHaveBeenCalledWith('/home/u/Documents/notes', 'notes', false, null, null, []),
    );
    await vi.waitFor(() => expect(ui.syncPages).toEqual([]));
  });
});
