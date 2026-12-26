import { describe, expect, it } from 'vitest';
import { baseName, confirmText, dateTime, diffLines, rowIcon, rowStatus, type SyncFolder } from './sync';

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

describe('a folder row', () => {
  it('says what wants the user first', () => {
    const confirm = {
      token: 't',
      source: 'this' as const,
      deleted: 1,
      changed: 0,
      added: 0,
      rolledBack: false,
      joining: false,
    };
    expect(rowStatus(folder()).text).toBe('最新');
    expect(rowStatus(folder({ conflicts: 2 })).text).toBe('競合 2 件');
    expect(rowStatus(folder({ state: 'confirm', confirm, conflicts: 2 })).text).toBe('確認が必要');
    expect(rowStatus(folder({ state: 'local_missing', conflicts: 2 })).text).toBe('フォルダが見つかりません');
    expect(rowStatus(folder({ state: 'syncing', transferred: 128 })).text).toBe('同期中 128 件');
    expect(rowStatus(folder({ state: 'offline' }))).toEqual({ text: '接続できません', tone: 'muted' });
    expect(rowStatus(folder({ state: 'offline', stale: true })).tone).toBe('warn');
    // What runs and is to be waited for comes before the rest
    expect(rowStatus(folder({ state: 'pausing', conflicts: 2 })).text).toBe('停止処理中');
    expect(rowStatus(folder({ state: 'reverting', stale: true }))).toEqual({ text: '元に戻す処理中', tone: 'busy' });
  });

  it('marks files which cannot be synchronised while the folder is up to date', () => {
    expect(rowIcon(folder())).toBe('ok');
    expect(rowIcon(folder({ problems: 2 }))).toBe('alert');
    expect(rowStatus(folder({ problems: 2 })).text).toBe('最新');
    expect(rowIcon(folder({ state: 'paused', paused: true }))).toBe('folder');
  });
});

it('words a large change', () => {
  const confirm = { token: 't', deleted: 0, changed: 0, added: 0, rolledBack: false, joining: false };
  expect(confirmText({ ...confirm, source: 'this', deleted: 240 })).toBe('このデバイス → 共有　削除 240 件');
  // The same changes, asked about again as they arrive here, are not taken for the share's own
  expect(confirmText({ ...confirm, source: 'server', deleted: 3 })).toBe('共有 → このデバイス　削除 3 件');
  expect(confirmText({ ...confirm, source: 'share', deleted: 3, changed: 40 })).toBe('共有　削除 3 件・変更 40 件');
  expect(confirmText({ ...confirm, source: 'share', changed: 40, added: 2 })).toBe('共有　変更 40 件・追加 2 件');
  // Right after adding, nothing was changed by anyone
  expect(confirmText({ ...confirm, source: 'server', changed: 40, joining: true })).toBe('内容が違うファイル 40 件');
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
