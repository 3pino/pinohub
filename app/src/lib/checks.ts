// Small pure helpers for the status screen (tested in checks.test.ts).
import type { CheckItem, ServiceState, TailscaleStatus } from './native';

/** One line that sums up the setup check. */
export function checkSummary(items: CheckItem[]): { kind: 'ok' | 'warn' | 'error'; text: string } {
  const bad = items.filter((i) => i.level === 'bad').length;
  const warn = items.filter((i) => i.level === 'warn').length;
  if (bad > 0) return { kind: 'error', text: `要対応 ${bad} 件` + (warn > 0 ? `・注意 ${warn} 件` : '') };
  if (warn > 0) return { kind: 'warn', text: `注意 ${warn} 件` };
  return { kind: 'ok', text: 'すべて問題ありません' };
}

/** Problems first, then warnings, then what is fine (stable within a level). */
export function sortChecks(items: CheckItem[]): CheckItem[] {
  const rank = { bad: 0, warn: 1, ok: 2 } as const;
  return items.map((item, i) => ({ item, i })).sort((a, b) => rank[a.item.level] - rank[b.item.level] || a.i - b.i).map((x) => x.item);
}

export const SERVICE_LABEL: Record<ServiceState, string> = {
  stopped: '止まっています',
  starting: '起動しています',
  running: '動いています',
  stopping: '止めています',
};

/** The tailnet line under the service state. */
export function tailnetLabel(ts: TailscaleStatus | null): string {
  if (!ts) return '';
  if (ts.error) return `状態を読めません（${ts.error}）`;
  if (!ts.state) return '起動しています';
  if (ts.state === 'Running') return ts.network ? `つながっています（${ts.network}）` : 'つながっています';
  if (ts.state === 'NeedsLogin') return 'ログインが必要です';
  if (ts.state === 'NeedsMachineAuth') return '管理者の承認を待っています';
  return ts.stateText || ts.state;
}

/** Parses a port typed by the user; null when it is not a whole number in range. */
export function parsePort(text: string, min = 1): number | null {
  if (!/^\d{1,5}$/.test(text.trim())) return null;
  const n = Number(text.trim());
  return n >= min && n <= 65535 ? n : null;
}
