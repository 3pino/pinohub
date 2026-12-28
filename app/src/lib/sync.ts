// Pinohub Sync: what the Rust says of the sync folders (src-tauri/src/sync), and how the screen words it.
import { plainName } from './devices';

export type SyncState =
  | 'up_to_date'
  | 'syncing'
  | 'pausing'
  | 'paused'
  | 'reverting'
  | 'confirm'
  | 'offline'
  | 'no_server'
  | 'local_missing'
  | 'remote_missing'
  | 'server_changed'
  | 'disk_full'
  | 'update_required'
  | 'unsupported'
  | 'failed'
  | 'removing'
  /** Android: the access to all files is not granted. */
  | 'no_access'
  /** Android: on a metered network, and 「モバイル通信でも同期」 is off. */
  | 'waiting';

export type ServerSyncState = 'ok' | 'unset' | 'unsupported' | 'update_required' | 'offline';

export interface Confirm {
  token: string;
  /** Whose files changed: this device's, what arrives from others, or writes to the share. */
  source: 'this' | 'server' | 'share';
  deleted: number;
  changed: number;
  /** New files of a change of the share, which 「元に戻す」 takes off the share. */
  added: number;
  /** The server is in an earlier state than this device has seen. */
  rolledBack: boolean;
}

export type ConflictPolicy = 'manual' | 'latest' | 'unknown';

export interface SyncFolder {
  id: string;
  name: string;
  /** Under the share's `public/`. */
  path: string;
  /** The folder of this device. */
  root: string;
  state: SyncState;
  paused: boolean;
  /** It was asked to be removed. */
  removing: boolean;
  conflicts: number;
  problems: number;
  /** The files sent or received by the running cycle. */
  transferred: number;
  confirm: Confirm | null;
  policy: ConflictPolicy | null;
  lastSyncedMs: number | null;
  /** Local changes are not watched (they are synchronised at the interval). */
  watchFailed: boolean;
  /** It is 「アプリの設定」, which has no folder of the share and stays. */
  appSettings?: boolean;
  /** Of it: the apps whose settings are not synchronised here as their version is an older one. */
  outdated?: string[];
}

export interface SyncView {
  folders: SyncFolder[];
  attention: number;
  /** The list of this device's folders cannot be read. */
  unreadable: boolean;
}

export interface SyncCheck {
  exists: boolean;
  localFiles: number;
  localBytes: number;
  /** Whether the share's side is counted. */
  remoteKnown: boolean;
  remoteFiles: number;
  remoteBytes: number;
  /** Compared only when `exists`: other contents on both sides, and the files one side only has. */
  different: number;
  differentPaths: string[];
  localOnly: number;
  remoteOnly: number;
  localOnlyBytes: number;
  remoteOnlyBytes: number;
  unsyncable: number;
  /** The files of either side which are not synchronised. */
  excluded: number;
  tools: string[];
  /** The folder of the share when it is a sync folder already, and how it settles conflicts. */
  id: string | null;
  policy: ConflictPolicy | null;
}

/** What 「開始」 of 「アプリの設定」 would do. */
export interface AppSettingsCheck {
  /** The server has settings of another device. */
  exists: boolean;
  /** The files which only this device has, and which only the server has. */
  upload: number;
  download: number;
  /** The files with other contents on both sides. */
  differentPaths: string[];
  /** The apps whose settings are left alone here, as their version is an older one. */
  outdated: string[];
  tools: string[];
}

/** What a folder of this device does not synchronise, as its screen has it. */
export interface ExcludeLists {
  /**
   * The folder's lines, for all devices, which may have a condition on the device; then this device's own, under
   * `this:`.
   */
  list: string[];
  /** What 「初期値に戻す」 gives. */
  defaults: string[];
  /** The other devices whose app is of before the conditions: a condition stops them. */
  outdated: string[];
}

/** What was chosen for a folder being added: the lines for all devices (null: as the folder has it), and this device's. */
export interface Chosen {
  all: string[] | null;
  here: string[];
}

export interface ExcludeRow {
  name: string;
  path: string;
  dir: boolean;
  size: number;
  /** The files in a folder. */
  files: number;
  excluded: boolean;
  /** Not to be chosen here: by a folder above it, or under a condition by the lines of all devices. */
  locked: boolean;
  /** The other conditions under which it is not synchronised (`self`: this device). */
  tags: string[];
}

/** The rows right under a folder ("": the top). */
export interface ExcludeLevel {
  dir: string;
  rows: ExcludeRow[];
}

export interface ExcludeTree {
  levels: ExcludeLevel[];
  /** The conditions of the list to offer besides {@link CONDITIONS}. */
  conditions: string[];
  /** The device names which the list names. */
  names: string[];
}

/** What a folder of this device does not synchronise. */
export interface Excluded {
  files: number;
  /** The device names which its list names. */
  names: string[];
}

/** Under which condition files are chosen: "" for all devices, `this` for this one, or a condition of the list. */
export const CONDITIONS = [
  { value: '', label: 'すべて' },
  { value: 'this', label: 'このデバイス' },
  { value: 'desktop', label: 'デスクトップ' },
  { value: 'mobile', label: 'モバイル' },
  { value: 'android', label: 'Android' },
  { value: 'windows', label: 'Windows' },
  { value: 'linux', label: 'Linux' },
];

export const conditionLabel = (condition: string): string =>
  CONDITIONS.find((c) => c.value === condition)?.label ?? condition;

/** The names which are of no device of the tailnet; none while the tailnet's devices are not known. */
export const missingNames = (names: string[], known: string[] | null): string[] =>
  known ? names.filter((name) => !known.some((k) => k.toLowerCase() === plainName(name).toLowerCase())) : [];

/** The lines of a list written as text; the empty ones at the end are not lines. */
export function listLines(text: string): string[] {
  const lines = text.split(/\r?\n/);
  while (lines.at(-1)?.trim() === '') lines.pop();
  return lines;
}

/** The rows of the tree as shown: under each open folder its own, one step further in. */
export function treeRows(levels: ExcludeLevel[], open: string[]): { row: ExcludeRow; depth: number }[] {
  const byDir = new Map(levels.map((level) => [level.dir, level.rows]));
  const under = (dir: string, depth: number): { row: ExcludeRow; depth: number }[] =>
    (byDir.get(dir) ?? []).flatMap((row) => [
      { row, depth },
      ...(row.dir && open.includes(row.path) ? under(row.path, depth + 1) : []),
    ]);
  return under('', 0);
}

export type DeviceStatus = 'latest' | 'syncing' | 'behind' | 'paused' | 'unknown';

/** A device which has a sync folder, as the server knows it. */
export interface Device {
  id: string;
  name: string;
  /** A phone or a tablet. */
  mobile: boolean;
  status: DeviceStatus;
  /** The files changed on the server which it does not have yet. */
  pending: number;
  /** When it was last the same as the server. */
  syncedMs?: number;
}

/** A sync folder of the server. */
export interface ServerFolder {
  id: string;
  name: string;
  /** Under the share's `public/`. */
  path: string;
  files: number;
  bytes: number;
  devices: Device[];
}

/** What the server says of all sync folders. */
export interface ServerView {
  state: ServerSyncState;
  /** This device's id. */
  me: string;
  folders: ServerFolder[];
  /** 「アプリの設定」 of this user; `folder` null: no device has started it. */
  appSettings?: { state: ServerSyncState; folder: ServerFolder | null } | null;
}

/** A folder of this device: as the commands take it, and as it is shown. */
export interface Place {
  root: string;
  shown: string;
}

/** A file or folder of the share. */
export interface ShareEntry {
  name: string;
  dir: boolean;
  size: number;
  modifiedMs: number;
}

/** Whose content is taken where the two sides differ when a folder is added. */
export type JoinChoice = 'download' | 'upload';

export type RevertMode = 'undo' | 'point' | 'file';

export interface RevertResult {
  /** The files which were (for a preview: would be) put back. */
  reverted: number;
  /** Those left as they are because they changed since. */
  skipped: number;
  failed: number;
  /** Files which are (would be) taken away. */
  removed: number;
  /** Of one file: 1 when it changed again after the entry. */
  later: number;
}

export interface Who {
  /** Empty: a write to the share. */
  device: string;
  thisDevice: boolean;
}

export type ChangeKind = 'sync' | 'share' | 'resolve' | 'version' | 'undo' | 'point' | 'file' | 'unknown';

export interface ChangeCounts {
  added: number;
  changed: number;
  deleted: number;
  moved: number;
}

/** An entry of a folder's history. */
export interface HistoryEntry extends Who {
  id: string;
  kind: ChangeKind;
  atMs: number;
  counts: ChangeCounts;
  /** The first of its paths, and how many it has. */
  path: string;
  files: number;
  /** For an undo and for putting back: when the entry which it took back was made. */
  targetMs: number | null;
  /** Later changes are in no entry: the folder cannot be put back to right after it. */
  gapAfter: boolean;
}

export interface HistoryPage {
  changes: HistoryEntry[];
  /** What to ask the older ones with; null: there are no more. */
  next: string | null;
}

export interface FileContent {
  hash: string;
  size: number;
}

export type FileAction = 'added' | 'changed' | 'deleted' | 'moved' | 'unknown';

/** What one entry of the history did to one path. */
export interface ChangedFile {
  path: string;
  action: FileAction;
  dir: boolean;
  /** The old path of a move. */
  from?: string;
  /** Absent: there was no file. */
  before?: FileContent;
  after?: FileContent;
}

export interface EntryFiles {
  change: HistoryEntry;
  files: ChangedFile[];
  next: string | null;
}

/** The two sides of a changed file; null: there was no file. `image`: `data:` URLs. */
export type Compare = { kind: 'text' | 'image'; before: string | null; after: string | null } | { kind: 'other' };

/** A file of a folder, by when it last changed. */
export interface ListedFile extends Who {
  path: string;
  atMs: number;
  deleted: boolean;
}

export interface SyncVersion extends Who {
  version: string;
  atMs: number;
  /** null: the deletion. */
  size: number | null;
  current: boolean;
}

export interface ConflictSummary extends Who {
  id: string;
  path: string;
  atMs: number;
}

export interface ConflictSide extends Who {
  timeMs: number;
  size: number;
  /** null: not a small text. */
  text: string | null;
}

export interface ConflictDetail {
  id: string;
  path: string;
  /** The content which was kept aside. */
  kept: ConflictSide;
  /** The current content; null: deleted. */
  current: ConflictSide | null;
  currentVersion: string | null;
}

export interface SyncVersions {
  versions: SyncVersion[];
  /** What to ask the older ones with; null: there are no more. */
  next: string | null;
}

/** One file of a large change which waits, or which adding a folder would replace. */
export interface AffectedFile {
  path: string;
  deleted?: boolean;
}

export interface SyncProblem {
  path: string;
  kind: string;
}

export type ConflictChoice = 'current' | 'conflict' | 'both';

const STATE_TEXT: Record<SyncState, string> = {
  up_to_date: '最新',
  syncing: '同期中',
  pausing: '停止処理中',
  paused: '一時停止中',
  reverting: '元に戻す処理中',
  confirm: '確認が必要',
  offline: '接続できません',
  no_server: 'サーバー未設定',
  local_missing: 'フォルダが見つかりません',
  remote_missing: '共有のフォルダが見つかりません',
  server_changed: 'サーバーが変更されました',
  disk_full: '空き容量不足',
  update_required: '更新が必要',
  unsupported: 'サーバーが未対応',
  failed: '同期エラー',
  removing: '解除中',
  no_access: '権限が必要',
  waiting: 'Wi-Fi 接続待ち',
};

const STOPPED: readonly SyncState[] = [
  'local_missing',
  'remote_missing',
  'server_changed',
  'disk_full',
  'update_required',
  'unsupported',
  'failed',
  'no_access',
];

const WORKING: readonly SyncState[] = ['pausing', 'reverting'];

/** Nothing is synchronised until a person does something. */
export const stopped = (state: SyncState) => STOPPED.includes(state);

/** What runs now and is to be waited for. */
export const working = (state: SyncState) => WORKING.includes(state);

export const stateText = (state: SyncState, appSettings = false) =>
  appSettings && state === 'remote_missing' ? 'サーバーのフォルダが見つかりません' : (STATE_TEXT[state] ?? state);

/** 「アプリの設定」 whose other side is gone, so that 「開始」 is taken again. */
export const startsAgain = (folder: SyncFolder) =>
  !!folder.appSettings && ['local_missing', 'remote_missing', 'server_changed'].includes(folder.state);

const APP_NAMES: Record<string, string> = { fixplor: 'Fixplor', disnans: 'Disnans', widfull: 'Widfull', kakiume: 'Kakiume' };

/** `kakiume-layout`: its files have not moved yet, which it does when opened after signing in anew. */
const UNMOVED_TEXT: Record<string, string> = { 'kakiume-layout': 'サインインし直して Kakiume を開くと同期開始' };

/** What is left alone here: 「Fixplor の更新が必要」, and what starts the synchronisation of one which has not moved its
 * files. Empty: every app is synchronised. */
export function outdatedTexts(apps: string[] | undefined): string[] {
  const older = (apps ?? []).filter((app) => !UNMOVED_TEXT[app]).map((app) => APP_NAMES[app] ?? app);
  const unmoved = (apps ?? []).flatMap((app) => UNMOVED_TEXT[app] ?? []);
  return [...(older.length ? [`${older.join('・')} の更新が必要`] : []), ...unmoved];
}

export type Tone = 'ok' | 'warn' | 'busy' | 'muted';

/** The word at the right of a folder's row. */
export function rowStatus(folder: SyncFolder): { text: string; tone: Tone } {
  if (folder.state === 'removing') return { text: stateText('removing'), tone: 'muted' };
  if (WORKING.includes(folder.state)) return { text: stateText(folder.state), tone: 'busy' };
  if (folder.confirm) return { text: stateText('confirm'), tone: 'warn' };
  if (stopped(folder.state)) return { text: stateText(folder.state, folder.appSettings), tone: 'warn' };
  if (folder.conflicts > 0) return { text: `競合 ${folder.conflicts} 件`, tone: 'warn' };
  const [outdated] = outdatedTexts(folder.outdated);
  if (outdated && folder.state === 'up_to_date') return { text: outdated, tone: 'warn' };
  if (folder.state === 'syncing') {
    return { text: folder.transferred > 0 ? `同期中 ${folder.transferred} 件` : '同期中', tone: 'busy' };
  }
  if (folder.state === 'up_to_date') return { text: stateText('up_to_date'), tone: 'ok' };
  return { text: stateText(folder.state), tone: 'muted' };
}

export type RowIcon = 'alert' | 'ok' | 'busy' | 'folder';

export function rowIcon(folder: SyncFolder): RowIcon {
  const { tone } = rowStatus(folder);
  if (tone === 'warn' || (folder.problems > 0 && folder.state !== 'removing')) return 'alert';
  if (tone === 'ok') return 'ok';
  return tone === 'busy' ? 'busy' : 'folder';
}

/** Where the changes come from, and for those between this device and the share, where 「反映」 takes them. */
const SOURCE_TEXT: Record<Confirm['source'], string> = {
  this: 'このデバイス → 共有',
  server: '共有 → このデバイス',
  share: '共有',
};

/** 「このデバイス → 共有　削除 240 件」. 「アプリの設定」 goes to the server instead. */
export function confirmText(confirm: Confirm, appSettings = false): string {
  const counts = [
    confirm.deleted > 0 ? `削除 ${confirm.deleted} 件` : '',
    confirm.changed > 0 ? `変更 ${confirm.changed} 件` : '',
    confirm.added > 0 ? `追加 ${confirm.added} 件` : '',
  ]
    .filter(Boolean)
    .join('・');
  const source = SOURCE_TEXT[confirm.source];
  return [appSettings ? source.replace('共有', 'サーバー') : source, counts].filter(Boolean).join('　');
}

export const whoText = (who: Who) => who.device || '共有から';

const PROBLEM_TEXT: Record<string, string> = {
  invalid_name: '使えない名前',
  name_clash: '大文字と小文字のみ違う名前',
  link: 'リンク',
  special: '通常のファイルではありません',
  other_file_system: '別のドライブ',
  unreadable: '読み取れません',
  blocked: '書き込めません',
  bad_server_entry: 'サーバーの内容が不正',
  rejected: 'サーバーが拒否',
  server_no_space: 'サーバーの空き容量不足',
  server_permission: 'サーバーで書き込めません',
  server_failed: 'サーバーで失敗',
  failed: '読み書きに失敗',
};

export const problemText = (kind: string) => PROBLEM_TEXT[kind] ?? '同期できません';

/** `12/26 14:32`, with the year when it is another one. */
export function dateTime(ms: number, now = Date.now()): string {
  const d = new Date(ms);
  const two = (n: number) => String(n).padStart(2, '0');
  const day = `${d.getMonth() + 1}/${d.getDate()} ${two(d.getHours())}:${two(d.getMinutes())}`;
  return d.getFullYear() === new Date(now).getFullYear() ? day : `${d.getFullYear()}/${day}`;
}

/** `3 日前`. */
export function ago(ms: number, now = Date.now()): string {
  const minutes = Math.max(1, Math.floor((now - ms) / 60_000));
  if (minutes < 60) return `${minutes} 分前`;
  const hours = Math.floor(minutes / 60);
  return hours < 24 ? `${hours} 時間前` : `${Math.floor(hours / 24)} 日前`;
}

export const lastSyncText = (ms: number | null) => (ms === null ? '未同期' : `${ago(ms)}に同期`);

/** How another device's folder stands. */
export function deviceState(device: Device): { text: string; tone: Tone } {
  switch (device.status) {
    case 'latest':
      return { text: '最新', tone: 'ok' };
    case 'syncing':
      return { text: '同期中', tone: 'busy' };
    case 'paused':
      return { text: '一時停止中', tone: 'muted' };
    default:
      return device.pending > 0 ? { text: `未反映 ${device.pending} 件`, tone: 'warn' } : { text: '未確認', tone: 'muted' };
  }
}

export const joinPath = (folder: string, name: string) => (folder ? `${folder}/${name}` : name);

export const parentPath = (path: string) => path.slice(0, Math.max(0, path.lastIndexOf('/')));

/** What an entry of the history is listed as. */
export function entryTitle(entry: HistoryEntry, now = Date.now()): string {
  if (entry.targetMs !== null && entry.kind === 'undo') return `${dateTime(entry.targetMs, now)} の取り消し`;
  if (entry.targetMs !== null && entry.kind === 'point') return `${dateTime(entry.targetMs, now)} の時点を復元`;
  if (entry.kind === 'file' || entry.kind === 'version') return `${entry.path} の復元`;
  if (entry.kind === 'resolve') return `${entry.path} の競合の解決`;
  return entry.files > 1 ? `${entry.path} 他 ${entry.files - 1} 件` : entry.path;
}

/** Who made an entry: a device, or a write to the share. */
export const entryWho = (who: Who) => who.device || '共有';

/** `14:32`. */
export function clockTime(ms: number): string {
  const d = new Date(ms);
  return `${String(d.getHours()).padStart(2, '0')}:${String(d.getMinutes()).padStart(2, '0')}`;
}

/** The day entries of the history are listed under: 「今日」, `12/26`, with the year when it is another one. */
export function dayText(ms: number, now = Date.now()): string {
  const d = new Date(ms);
  const today = new Date(now);
  if (d.toDateString() === today.toDateString()) return '今日';
  const day = `${d.getMonth() + 1}/${d.getDate()}`;
  return d.getFullYear() === today.getFullYear() ? day : `${d.getFullYear()}/${day}`;
}

export const fileName = (path: string) => path.slice(path.lastIndexOf('/') + 1);

/** The name a local folder gets on the share unless another is typed. */
export function baseName(root: string): string {
  return root.split(/[\\/]/).filter(Boolean).at(-1) ?? '';
}

export interface DiffLine {
  text: string;
  /** Not in the other version. */
  diff: boolean;
}

/** Beyond this many pairs of differing lines, all of them are marked. */
const DIFF_CELLS = 4_000_000;

/** The lines of two texts, each marked when the other has no matching line (longest common subsequence). */
export function diffLines(a: string, b: string): { a: DiffLine[]; b: DiffLine[] } {
  const split = (text: string) => text.replace(/\r\n/g, '\n').replace(/\n$/, '').split('\n');
  const left = split(a);
  const right = split(b);
  const same = [new Array<boolean>(left.length).fill(false), new Array<boolean>(right.length).fill(false)] as const;
  let start = 0;
  while (start < left.length && start < right.length && left[start] === right[start]) {
    same[0][start] = same[1][start] = true;
    start++;
  }
  let endLeft = left.length;
  let endRight = right.length;
  while (endLeft > start && endRight > start && left[endLeft - 1] === right[endRight - 1]) {
    same[0][--endLeft] = true;
    same[1][--endRight] = true;
  }
  const rows = endLeft - start;
  const columns = endRight - start;
  if (rows > 0 && columns > 0 && rows * columns <= DIFF_CELLS) {
    // length[i][j]: the common subsequence of left[start + i..] and right[start + j..]
    const width = columns + 1;
    const length = new Uint32Array((rows + 1) * width);
    for (let i = rows - 1; i >= 0; i--) {
      for (let j = columns - 1; j >= 0; j--) {
        length[i * width + j] =
          left[start + i] === right[start + j]
            ? length[(i + 1) * width + j + 1]! + 1
            : Math.max(length[(i + 1) * width + j]!, length[i * width + j + 1]!);
      }
    }
    for (let i = 0, j = 0; i < rows && j < columns; ) {
      if (left[start + i] === right[start + j]) {
        same[0][start + i++] = true;
        same[1][start + j++] = true;
      } else if (length[(i + 1) * width + j]! >= length[i * width + j + 1]!) i++;
      else j++;
    }
  }
  const mark = (lines: string[], kept: boolean[]) => lines.map((text, i) => ({ text, diff: !kept[i] }));
  return { a: mark(left, same[0]), b: mark(right, same[1]) };
}

/** One line of a comparison shown in one column. `gap`: unchanged lines left out. */
export interface DiffRow {
  kind: 'same' | 'del' | 'add' | 'gap';
  /** The line number on each side. */
  before: number | null;
  after: number | null;
  text: string;
}

/** The unchanged lines shown around a change. */
const CONTEXT = 3;

/** The lines of a change, the removed ones before the added ones. null: there was no file on that side. */
export function diffRows(before: string | null, after: string | null): DiffRow[] {
  const marked = before !== null && after !== null ? diffLines(before, after) : null;
  const whole = (text: string | null) => (text === null ? [] : diffLines(text, text).a.map((l) => ({ ...l, diff: true })));
  const a = marked?.a ?? whole(before);
  const b = marked?.b ?? whole(after);
  const rows: DiffRow[] = [];
  for (let i = 0, j = 0; i < a.length || j < b.length; ) {
    // The unmarked lines of the two sides are each other's, in order
    if (a[i]?.diff) rows.push({ kind: 'del', before: i + 1, after: null, text: a[i++]!.text });
    else if (b[j]?.diff) rows.push({ kind: 'add', before: null, after: j + 1, text: b[j++]!.text });
    else rows.push({ kind: 'same', before: ++i, after: j + 1, text: b[j++]!.text });
  }
  const near = new Array<boolean>(rows.length).fill(false);
  rows.forEach((row, at) => {
    if (row.kind === 'same') return;
    near.fill(true, Math.max(0, at - CONTEXT), at + CONTEXT + 1);
  });
  if (!near.includes(true)) return rows;
  const shown: DiffRow[] = [];
  rows.forEach((row, at) => {
    if (near[at]) shown.push(row);
    else if (shown.at(-1)?.kind !== 'gap') shown.push({ kind: 'gap', before: null, after: null, text: '' });
  });
  return shown;
}
