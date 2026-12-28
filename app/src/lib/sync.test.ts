import { describe, expect, it } from 'vitest';
import {
  baseName,
  confirmText,
  dateTime,
  diffLines,
  diffRows,
  conditionLabel,
  missingNames,
  entryTitle,
  listLines,
  treeRows,
  type ExcludeRow,
  rowIcon,
  rowStatus,
  type HistoryEntry,
  type SyncFolder,
} from './sync';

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
  ...over,
});

describe('a folder row', () => {
  it('says what wants the user first', () => {
    const confirm = {
      token: 't',
      source: 'this' as const,
      deleted: 1,
      changed: 0,
      added: 0,
      rolledBack: false,
    };
    expect(rowStatus(folder()).text).toBe('最新');
    expect(rowStatus(folder({ conflicts: 2 })).text).toBe('競合 2 件');
    expect(rowStatus(folder({ state: 'confirm', confirm, conflicts: 2 })).text).toBe('確認が必要');
    expect(rowStatus(folder({ state: 'local_missing', conflicts: 2 })).text).toBe('フォルダが見つかりません');
    expect(rowStatus(folder({ state: 'syncing', transferred: 128 })).text).toBe('同期中 128 件');
    expect(rowStatus(folder({ state: 'offline' }))).toEqual({ text: '接続できません', tone: 'muted' });
    // Android
    expect(rowStatus(folder({ state: 'no_access' }))).toEqual({ text: '権限が必要', tone: 'warn' });
    expect(rowStatus(folder({ state: 'waiting' }))).toEqual({ text: 'Wi-Fi 接続待ち', tone: 'muted' });
    // What runs and is to be waited for comes before the rest
    expect(rowStatus(folder({ state: 'pausing', conflicts: 2 })).text).toBe('停止処理中');
    expect(rowStatus(folder({ state: 'reverting', conflicts: 2 }))).toEqual({ text: '元に戻す処理中', tone: 'busy' });
  });

  it('marks files which cannot be synchronised while the folder is up to date', () => {
    expect(rowIcon(folder())).toBe('ok');
    expect(rowIcon(folder({ problems: 2 }))).toBe('alert');
    expect(rowStatus(folder({ problems: 2 })).text).toBe('最新');
    expect(rowIcon(folder({ state: 'paused', paused: true }))).toBe('folder');
  });
});

it('words a waiting change', () => {
  const confirm = { token: 't', deleted: 0, changed: 0, added: 0, rolledBack: false };
  expect(confirmText({ ...confirm, source: 'this', deleted: 240 })).toBe('このデバイス → 共有　削除 240 件');
  // The same changes, asked about again as they arrive here, are not taken for the share's own
  expect(confirmText({ ...confirm, source: 'server', deleted: 3 })).toBe('共有 → このデバイス　削除 3 件');
  expect(confirmText({ ...confirm, source: 'share', deleted: 3, changed: 40 })).toBe('共有　削除 3 件・変更 40 件');
  expect(confirmText({ ...confirm, source: 'share', changed: 40, added: 2 })).toBe('共有　変更 40 件・追加 2 件');
});

it('writes a date with the year only when it is another one', () => {
  const at = new Date(2026, 11, 26, 9, 5).getTime();
  expect(dateTime(at, at)).toBe('12/26 09:05');
  expect(dateTime(at, new Date(2027, 0, 1).getTime())).toBe('2026/12/26 09:05');
});

it('names a share folder after the local one', () => {
  expect(baseName('/home/u/obsidian-vault/')).toBe('obsidian-vault');
  expect(baseName('C:\\Users\\u\\notes')).toBe('notes');
});

describe('diffLines', () => {
  const marked = (side: { text: string; diff: boolean }[]) => side.filter((l) => l.diff).map((l) => l.text);

  it('marks the lines the other version does not have', () => {
    const { a, b } = diffLines('# t\n- 10:00\n- room B\n- bring\n- booked\n', '# t\r\n- 10:00\r\n- online\r\n- bring\r\n');
    expect(marked(a)).toEqual(['- room B', '- booked']);
    expect(marked(b)).toEqual(['- online']);
    expect(a).toHaveLength(5);
  });

  it('keeps lines which only moved apart from added ones', () => {
    const { a, b } = diffLines('a\nb\nc', 'x\na\nb\ny\nc');
    expect(marked(a)).toEqual([]);
    expect(marked(b)).toEqual(['x', 'y']);
  });

  it('marks nothing for the same text', () => {
    expect(marked(diffLines('same\n', 'same').a)).toEqual([]);
  });
});

describe('diffRows', () => {
  const shown = (before: string | null, after: string | null) =>
    diffRows(before, after).map((r) => `${r.kind} ${r.before ?? '-'} ${r.after ?? '-'} ${r.text}`);

  it('has the removed lines before the added ones, numbered on their sides', () => {
    expect(shown('a\nb\nc\n', 'a\nB\nc\nd\n')).toEqual([
      'same 1 1 a',
      'del 2 - b',
      'add - 2 B',
      'same 3 3 c',
      'add - 4 d',
    ]);
  });

  it('leaves out the unchanged lines far from a change', () => {
    const lines = Array.from({ length: 20 }, (_, i) => `${i}`);
    const after = lines.map((l) => (l === '10' ? 'ten' : l));
    expect(diffRows(lines.join('\n'), after.join('\n')).map((r) => r.kind)).toEqual([
      'gap',
      'same',
      'same',
      'same',
      'del',
      'add',
      'same',
      'same',
      'same',
      'gap',
    ]);
  });

  it('has every line of a file which was added or deleted', () => {
    expect(shown(null, 'a\nb')).toEqual(['add - 1 a', 'add - 2 b']);
    expect(shown('a', null)).toEqual(['del 1 - a']);
  });
});

describe('entryTitle', () => {
  const entry: HistoryEntry = {
    id: 'c',
    kind: 'sync',
    device: 'NucBox',
    thisDevice: true,
    atMs: 0,
    counts: { added: 0, changed: 1, deleted: 0, moved: 0 },
    path: 'a.md',
    files: 1,
    targetMs: null,
    gapAfter: false,
  };
  const at = new Date(2026, 11, 25, 23, 10).getTime();
  const now = new Date(2026, 11, 27).getTime();

  it('names the first file and how many more there are, or what was taken back', () => {
    expect(entryTitle(entry, now)).toBe('a.md');
    expect(entryTitle({ ...entry, files: 312 }, now)).toBe('a.md 他 311 件');
    expect(entryTitle({ ...entry, kind: 'undo', targetMs: at }, now)).toBe('12/25 23:10 の取り消し');
    expect(entryTitle({ ...entry, kind: 'point', targetMs: at }, now)).toBe('12/25 23:10 の時点を復元');
    expect(entryTitle({ ...entry, kind: 'file' }, now)).toBe('a.md の復元');
  });
});

describe('what is not synchronised', () => {
  it('names its conditions, and finds the names of no device', () => {
    expect(['', 'this', 'android', 'not @desk'].map(conditionLabel)).toEqual(['すべて', 'このデバイス', 'Android', 'not @desk']);
    expect(missingNames(['Desk', 'phone', 'pinohub-desk'], ['desk'])).toEqual(['phone']);
    // not connected: nothing is said to be missing
    expect(missingNames(['phone'], null)).toEqual([]);
  });

  it('reads a list back from text', () => {
    expect(listLines('*.tmp\r\n\n# videos\n*.mp4\n \n')).toEqual(['*.tmp', '', '# videos', '*.mp4']);
    expect(listLines('')).toEqual([]);
  });

  it('shows the rows of the open folders under them', () => {
    const row = (path: string, dir: boolean): ExcludeRow => ({
      name: path.slice(path.lastIndexOf('/') + 1),
      path,
      dir,
      size: 0,
      files: 0,
      excluded: false,
      locked: false,
      tags: [],
    });
    const levels = [
      { dir: '', rows: [row('a', true), row('b', true), row('c.md', false)] },
      { dir: 'a', rows: [row('a/x', true)] },
      { dir: 'a/x', rows: [row('a/x/y.md', false)] },
      { dir: 'b', rows: [row('b/z.md', false)] },
    ];
    const shown = (open: string[]) => treeRows(levels, open).map(({ row, depth }) => [row.path, depth]);
    expect(shown(['a', 'a/x'])).toEqual([
      ['a', 0],
      ['a/x', 1],
      ['a/x/y.md', 2],
      ['b', 0],
      ['c.md', 0],
    ]);
    // one which was closed: what was read of it is not shown
    expect(shown([])).toEqual([
      ['a', 0],
      ['b', 0],
      ['c.md', 0],
    ]);
  });
});
