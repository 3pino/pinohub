// Small pure helpers for the status screen (tested in checks.test.ts).
import type {
  CheckItem,
  CheckLevel,
  ConnectionResult,
  FoundServer,
  FoundServers,
  HubStatus,
  Routing,
  ServerStatus,
  ServiceState,
  TailscaleStatus,
  TunnelStatus,
} from './native';

/** One line that sums up the setup check. */
export function checkSummary(items: CheckItem[]): { kind: 'ok' | 'warn' | 'error'; text: string } {
  const bad = items.filter((i) => i.level === 'bad').length;
  const warn = items.filter((i) => i.level === 'warn').length;
  if (bad > 0) return { kind: 'error', text: `要対応 ${bad} 件` + (warn > 0 ? `・注意 ${warn} 件` : '') };
  if (warn > 0) return { kind: 'warn', text: `注意 ${warn} 件` };
  return { kind: 'ok', text: 'すべて問題ありません' };
}

/**
 * The connection test's result as its row says it: what was checked and 成功, or what failed. Never 成功 alone: the
 * test does not cover every way an app can lose the connection (the core stopped, the tailnet).
 */
export function connectionSummary(result: ConnectionResult): string {
  if (result.ok) return `${result.checked.join('・')}: 成功`;
  return result.failed.length ? `失敗: ${result.failed.join('、')}` : '失敗';
}

/** Problems first, then warnings, then what is fine (stable within a level). */
export function sortChecks(items: CheckItem[]): CheckItem[] {
  const rank = { bad: 0, warn: 1, ok: 2 } as const;
  return items.map((item, i) => ({ item, i })).sort((a, b) => rank[a.item.level] - rank[b.item.level] || a.i - b.i).map((x) => x.item);
}

export const SERVICE_LABEL: Record<ServiceState, string> = {
  stopped: '停止中',
  starting: '起動中',
  running: '動作中',
  stopping: '停止処理中',
};

/** The service line: still "starting" while the setup settles after a start. */
export function serviceLabel(s: Pick<HubStatus, 'state' | 'settling'>): string {
  return s.state === 'running' && s.settling ? SERVICE_LABEL.starting : SERVICE_LABEL[s.state];
}

/** The worst level of the checks while the service runs (the icon left of its state); null while starting. */
export function serviceLevel(s: Pick<HubStatus, 'state' | 'settling' | 'checks'>): CheckLevel | null {
  if (s.state !== 'running' || s.settling) return null;
  if (s.checks.some((c) => c.level === 'bad')) return 'bad';
  if (s.checks.some((c) => c.level === 'warn')) return 'warn';
  return 'ok';
}

/** The way the traffic takes, under the service state. */
export interface RouteGroup {
  name: string;
  steps: string[];
}

export function routeGroups(r: Routing): RouteGroup[] {
  const head = r.adguard ? ['AdGuard', 'Pinohub'] : ['Pinohub（VPN）'];
  const all = r.adguardVpn ? [...head, 'AdGuard VPN'] : r.adguard ? head : ['直接'];
  return [
    { name: '全体', steps: all },
    { name: 'tailnet', steps: head },
  ];
}

/** Checks.kt's item when AdGuard's traffic arrives at pinohub. */
export const ADGUARD_ARRIVES = 'AdGuard の通信が Pinohub を経由しています';

/**
 * AdGuard is set up and working with pinohub: its traffic arrives and nothing about AdGuard
 * itself is wrong (AdGuard VPN's own problems do not count).
 */
export function adguardWorking(s: Pick<HubStatus, 'state' | 'routing' | 'checks'> | null): boolean {
  if (!s || s.state !== 'running' || !s.routing.adguard) return false;
  const bad = s.checks.some((c) => c.level === 'bad' && !c.what.startsWith('AdGuard VPN'));
  return !bad && s.checks.some((c) => c.level === 'ok' && c.what === ADGUARD_ARRIVES);
}

/** The state of the connection to 3pino Works Server. */
export function serverLabel(s: Pick<ServerStatus, 'state' | 'error'>, serviceRunning: boolean): string {
  if (s.state === 'connected') return '接続済み';
  if (s.state === 'connecting') return s.error ? '再接続中' : '接続中';
  return serviceRunning ? '未接続' : 'Pinohub が停止中です';
}

/** What to say about a server found on the tailnet; empty for one that can be used. */
export function foundNote(kind: FoundServer['kind']): string {
  if (kind === 'old') return 'サーバーの更新が必要です';
  if (kind === 'down') return '動作に問題があります';
  return '';
}

/** The line after a search that found nothing usable. */
export function searchNothing(result: FoundServers): string {
  if (result.checked === 0) return 'オンラインのデバイスがありません';
  if (result.found.length === 0) return `${result.checked} 台に問い合わせましたが、サーバーは見つかりませんでした`;
  return '使えるサーバーはありません';
}

/** The tailnet is still starting (its line says 起動中): the row then has the loader. */
export const tailnetStarting = (ts: TailscaleStatus | null) => !ts || (!ts.error && !ts.state);

/** The tailnet line under the service state. */
export function tailnetLabel(ts: TailscaleStatus | null): string {
  if (!ts) return '';
  if (ts.error) return `状態を取得できません（${ts.error}）`;
  if (!ts.state) return '起動中';
  if (ts.state === 'Running') return '接続済み';
  if (ts.state === 'NeedsLogin') return 'ログインが必要です';
  if (ts.state === 'NeedsMachineAuth') return 'サーバーの管理者にお問い合わせください';
  return ts.stateText || ts.state;
}

/** A PC: the tailnet core's line (what the user reads under "tailnet"). */
export function pcTunnelLabel(t: TunnelStatus | null): string {
  if (!t) return '';
  switch (t.state) {
    case 'off':
      return '停止中';
    case 'missing':
      return '未対応';
    case 'starting':
      return '接続中';
    case 'login':
      return 'ログインが必要です';
    case 'approval':
      return 'サーバーの管理者にお問い合わせください';
    case 'running':
      return '接続済み';
    case 'conflict':
      return 'Tailscale アプリが動作中';
    default:
      return t.error ? `停止中（${t.error}）` : '停止中';
  }
}

/** Why other applications cannot use the tailnet of a PC, and whether administrator rights would change it. */
export interface PcTunProblem {
  name: string;
  detail: string;
  approve: boolean;
}

export function pcTunProblem(t: TunnelStatus | null): PcTunProblem | null {
  switch (t?.tun) {
    case 'setup':
      return { name: '管理者権限が必要', detail: '他のアプリケーションは tailnet に接続できません', approve: true };
    case 'outdated':
      return { name: '管理者権限が必要', detail: 'tailnet の接続の更新', approve: true };
    case 'unavailable':
      return { name: t.tunNote || '未対応', detail: '', approve: false };
    default:
      return null;
  }
}

/** Parses a port typed by the user; null when it is not a whole number in range. */
export function parsePort(text: string, min = 1): number | null {
  if (!/^\d{1,5}$/.test(text.trim())) return null;
  const n = Number(text.trim());
  return n >= min && n <= 65535 ? n : null;
}
