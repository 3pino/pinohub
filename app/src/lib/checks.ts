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

export function checkSummary(items: CheckItem[]): { kind: 'ok' | 'warn' | 'error'; text: string } {
  const bad = items.filter((i) => i.level === 'bad').length;
  const warn = items.filter((i) => i.level === 'warn').length;
  if (bad > 0) return { kind: 'error', text: `要対応 ${bad} 件` + (warn > 0 ? `・注意 ${warn} 件` : '') };
  if (warn > 0) return { kind: 'warn', text: `注意 ${warn} 件` };
  return { kind: 'ok', text: 'すべて問題ありません' };
}

/**
 * Never 成功 alone: the test does not cover every way an app can lose the connection (the core stopped, the tailnet).
 */
export function connectionSummary(result: ConnectionResult): string {
  if (result.ok) return `${result.checked.join('・')}: 成功`;
  return result.failed.length ? `失敗: ${result.failed.join('、')}` : '失敗';
}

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

/** Still "starting" while the setup settles after a start. */
export function serviceLabel(s: Pick<HubStatus, 'state' | 'settling'>): string {
  return s.state === 'running' && s.settling ? SERVICE_LABEL.starting : SERVICE_LABEL[s.state];
}

export function serviceLevel(s: Pick<HubStatus, 'state' | 'settling' | 'checks'>): CheckLevel | null {
  if (s.state !== 'running' || s.settling) return null;
  if (s.checks.some((c) => c.level === 'bad')) return 'bad';
  if (s.checks.some((c) => c.level === 'warn')) return 'warn';
  return 'ok';
}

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

/** Must match the item's name in Checks.kt. */
export const ADGUARD_ARRIVES = 'AdGuard の通信が Pinohub を経由しています';

/** AdGuard VPN's own problems do not count. */
export function adguardWorking(s: Pick<HubStatus, 'state' | 'routing' | 'checks'> | null): boolean {
  if (!s || s.state !== 'running' || !s.routing.adguard) return false;
  const bad = s.checks.some((c) => c.level === 'bad' && !c.what.startsWith('AdGuard VPN'));
  return !bad && s.checks.some((c) => c.level === 'ok' && c.what === ADGUARD_ARRIVES);
}

export function serverLabel(s: Pick<ServerStatus, 'state' | 'error'>, serviceRunning: boolean): string {
  if (s.state === 'connected') return '接続済み';
  if (s.state === 'connecting') return s.error ? '再接続中' : '接続中';
  return serviceRunning ? '未接続' : 'Pinohub が停止中です';
}

/** Empty for a server which can be used. */
export function foundNote(kind: FoundServer['kind']): string {
  if (kind === 'old') return 'サーバーの更新が必要です';
  if (kind === 'down') return '動作に問題があります';
  return '';
}

export function searchNothing(result: FoundServers): string {
  if (result.checked === 0) return 'オンラインのデバイスがありません';
  if (result.found.length === 0) return `${result.checked} 台に問い合わせましたが、サーバーは見つかりませんでした`;
  return '使えるサーバーはありません';
}

export const tailnetStarting = (ts: TailscaleStatus | null) => !ts || (!ts.error && !ts.state);

export function tailnetLabel(ts: TailscaleStatus | null): string {
  if (!ts) return '';
  if (ts.error) return `状態を取得できません（${ts.error}）`;
  if (!ts.state) return '起動中';
  if (ts.state === 'Running') return '接続済み';
  if (ts.state === 'NeedsLogin') return 'ログインが必要です';
  if (ts.state === 'NeedsMachineAuth') return 'サーバーの管理者にお問い合わせください';
  return ts.stateText || ts.state;
}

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

export interface PcTunProblem {
  name: string;
  detail: string;
  /** Administrator rights would change it. */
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

export function parsePort(text: string, min = 1): number | null {
  if (!/^\d{1,5}$/.test(text.trim())) return null;
  const n = Number(text.trim());
  return n >= min && n <= 65535 ? n : null;
}
