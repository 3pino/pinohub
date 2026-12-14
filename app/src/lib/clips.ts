// The shared clipboard and files (クリップ): what the screen shows. The server is pino-works-server's
// crates/pinohub; the Kotlin side (push/Clips.kt) calls it through pinohub's proxy.

/** A clip as the server returns it (`GET /pinohub/api/clips`). */
export interface Clip {
  id: string;
  /** The sender's login name. */
  from: string;
  fromName: string;
  /** The sending device (pinohub's device ID), when the sender's pinohub said. */
  fromDevice: string | null;
  kind: 'text' | 'image' | 'file';
  mime: string;
  name: string;
  size: number;
  /** The text of a small text clip. */
  text?: string;
  /** When it was sent (ms). */
  at: number;
  /** Who it went to (the sender included). */
  to: string[];
}

/** What another app shared to pinohub, waiting to be sent. */
export interface Shared {
  text: string | null;
  files: { name: string; mime: string; size: number }[];
}

/** One line for what was shared: 「テキスト」「写真.jpg（1.2 MB）」「ファイル 3 個（8.0 MB）」. */
export function sharedSummary(s: Shared): string {
  const parts: string[] = [];
  if (s.text) parts.push('テキスト');
  if (s.files.length === 1) parts.push(`${s.files[0].name}（${formatSize(s.files[0].size)}）`);
  else if (s.files.length > 1) parts.push(`ファイル ${s.files.length} 個（${formatSize(s.files.reduce((n, f) => n + f.size, 0))}）`);
  return parts.join('と');
}

/** Another user of the server (a clip can go to them). */
export interface ClipUser {
  login: string;
  name: string;
}

const KIND_LABEL: Record<Clip['kind'], string> = { text: 'テキスト', image: '画像', file: 'ファイル' };

/** `1.2 MB` */
export function formatSize(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes < 0) return '';
  if (bytes < 1024) return `${bytes} B`;
  const units = ['KB', 'MB', 'GB', 'TB'];
  let v = bytes / 1024;
  let i = 0;
  while (v >= 1024 && i < units.length - 1) {
    v /= 1024;
    i++;
  }
  return `${v < 10 ? v.toFixed(1) : Math.round(v)} ${units[i]}`;
}

/** Who sent it, or who it went to: 「alice から」「bob・carol へ」「自分のデバイスへ」. */
export function direction(clip: Clip, me: string, users: ClipUser[]): string {
  const nameOf = (login: string) => users.find((u) => u.login === login)?.name || login;
  if (clip.from !== me) return `${clip.fromName || clip.from} から`;
  const others = clip.to.filter((l) => l !== me);
  if (others.length === 0) return '自分のデバイスへ';
  return `${others.map(nameOf).join('・')} へ`;
}

/** The line under the title: direction, kind and size, time. */
export function describe(clip: Clip, me: string, users: ClipUser[], now = Date.now()): string {
  const size = clip.kind === 'text' ? '' : formatSize(clip.size);
  return [direction(clip, me, users), size ? `${KIND_LABEL[clip.kind]} ${size}` : KIND_LABEL[clip.kind], when(clip.at, now)]
    .filter(Boolean)
    .join('・');
}

/** The title: the start of a text, or the file's name. */
export function title(clip: Clip): string {
  if (clip.kind === 'text') {
    const t = (clip.text ?? '').replace(/\s+/g, ' ').trim();
    if (!t) return clip.size > 0 ? `テキスト（${formatSize(clip.size)}）` : 'テキスト';
    return t.length > 80 ? `${t.slice(0, 80)}…` : t;
  }
  return clip.name || KIND_LABEL[clip.kind];
}

/** 「今」「5 分前」「3 時間前」, then the date. */
export function when(at: number, now = Date.now()): string {
  const s = Math.max(0, Math.round((now - at) / 1000));
  if (s < 60) return '今';
  if (s < 3600) return `${Math.floor(s / 60)} 分前`;
  if (s < 86400) return `${Math.floor(s / 3600)} 時間前`;
  const d = new Date(at);
  return `${d.getMonth() + 1}/${d.getDate()}`;
}

/** Adds older clips (a "more" page) or a refreshed first page, without duplicates, newest first. */
export function merge(current: Clip[], incoming: Clip[]): Clip[] {
  const byId = new Map(current.map((c) => [c.id, c]));
  for (const c of incoming) byId.set(c.id, c);
  // IDs are ULIDs: their order is the order they were made in
  return [...byId.values()].sort((a, b) => (a.id < b.id ? 1 : a.id > b.id ? -1 : 0));
}

/** Only the sender may delete a clip (from everyone's history). */
export const canDelete = (clip: Clip, me: string) => clip.from === me;

/** Turns one recipient on or off. */
export function toggle(selected: string[], login: string): string[] {
  return selected.includes(login) ? selected.filter((l) => l !== login) : [...selected, login];
}
