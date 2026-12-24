import { describe, expect, it } from 'vitest';
import {
  ADGUARD_ARRIVES,
  adguardWorking,
  checkSummary,
  foundNote,
  parsePort,
  pcTunProblem,
  pcTunnelLabel,
  routeGroups,
  searchNothing,
  serverLabel,
  serviceLabel,
  serviceLevel,
  sortChecks,
  tailnetLabel,
} from './checks';
import type { CheckItem, TailscaleStatus, TunnelStatus } from './native';

const item = (level: CheckItem['level'], what: string = level): CheckItem => ({ level, what, fix: '', action: '', actionLabel: '' });

const ts = (over: Partial<TailscaleStatus>): TailscaleStatus => ({
  state: 'Running',
  stateText: '',
  network: '',
  selfName: '',
  selfIps: [],
  selfDns: '',
  authUrl: '',
  health: [],
  peers: [],
  error: '',
  ...over,
});

describe('checkSummary', () => {
  it('counts problems and warnings', () => {
    expect(checkSummary([item('bad'), item('warn'), item('ok'), item('bad')])).toEqual({ kind: 'error', text: '要対応 2 件・注意 1 件' });
    expect(checkSummary([item('warn'), item('ok')])).toEqual({ kind: 'warn', text: '注意 1 件' });
    expect(checkSummary([item('ok')]).kind).toBe('ok');
    expect(checkSummary([]).kind).toBe('ok');
  });
});

describe('serviceLevel', () => {
  it('is the worst level, and nothing while starting', () => {
    expect(serviceLevel({ state: 'running', settling: false, checks: [item('ok'), item('warn')] })).toBe('warn');
    expect(serviceLevel({ state: 'running', settling: false, checks: [item('ok')] })).toBe('ok');
    expect(serviceLevel({ state: 'running', settling: true, checks: [item('bad')] })).toBeNull();
    expect(serviceLevel({ state: 'stopped', settling: false, checks: [] })).toBeNull();
  });
});

describe('routeGroups', () => {
  const steps = (adguard: boolean, adguardVpn: boolean) => routeGroups({ adguard, adguardVpn }).map((g) => [g.name, g.steps]);
  it('lists the apps on the way, for all traffic and for the tailnet', () => {
    expect(steps(true, true)).toEqual([
      ['全体', ['AdGuard', 'Pinohub', 'AdGuard VPN']],
      ['tailnet', ['AdGuard', 'Pinohub']],
    ]);
    expect(steps(false, true)).toEqual([
      ['全体', ['Pinohub（VPN）', 'AdGuard VPN']],
      ['tailnet', ['Pinohub（VPN）']],
    ]);
    expect(steps(true, false)).toEqual([
      ['全体', ['AdGuard', 'Pinohub']],
      ['tailnet', ['AdGuard', 'Pinohub']],
    ]);
    expect(steps(false, false)).toEqual([
      ['全体', ['直接']],
      ['tailnet', ['Pinohub（VPN）']],
    ]);
  });
});

describe('sortChecks', () => {
  it('puts problems first and keeps the order within a level', () => {
    const sorted = sortChecks([item('ok', 'a'), item('bad', 'b'), item('warn', 'c'), item('bad', 'd')]);
    expect(sorted.map((i) => i.what)).toEqual(['b', 'd', 'c', 'a']);
  });
});

describe('adguardWorking', () => {
  const item = (level: CheckItem['level'], what: string): CheckItem => ({ level, what, fix: '', action: '', actionLabel: '' });
  const status = (checks: CheckItem[], adguard = true) => ({
    state: 'running' as const,
    routing: { adguard, adguardVpn: true },
    checks,
  });
  it('needs AdGuard traffic at pinohub', () => {
    expect(adguardWorking(status([item('ok', ADGUARD_ARRIVES)]))).toBe(true);
    expect(adguardWorking(status([]))).toBe(false);
    expect(adguardWorking(status([item('ok', ADGUARD_ARRIVES)], false))).toBe(false);
    expect(adguardWorking(null)).toBe(false);
  });
  it('ignores AdGuard VPN problems only', () => {
    const vpn = item('bad', 'AdGuard VPN の SOCKS5（127.0.0.1:1080）が開いていません');
    expect(adguardWorking(status([item('ok', ADGUARD_ARRIVES), vpn]))).toBe(true);
    const own = item('bad', 'Pinohub の通信が VPN を経由しています');
    expect(adguardWorking(status([item('ok', ADGUARD_ARRIVES), own]))).toBe(false);
  });
});

describe('serverLabel', () => {
  it('names the connection', () => {
    expect(serverLabel({ state: 'connected', error: '' }, true)).toBe('接続済み');
    expect(serverLabel({ state: 'connecting', error: '' }, true)).toBe('接続中');
    expect(serverLabel({ state: 'connecting', error: 'x' }, true)).toBe('再接続中');
    expect(serverLabel({ state: 'off', error: '' }, false)).toBe('Pinohub が停止中です');
  });
});

describe('server search', () => {
  it('notes the servers that cannot be used', () => {
    expect(foundNote('ready')).toBe('');
    expect(foundNote('old')).toBe('サーバーの更新が必要です');
    expect(foundNote('down')).toBe('動作に問題があります');
  });

  it('says why nothing was found', () => {
    expect(searchNothing({ checked: 0, found: [] })).toBe('オンラインのデバイスがありません');
    expect(searchNothing({ checked: 3, found: [] })).toContain('3 台');
    expect(searchNothing({ checked: 3, found: [{ name: 'a', url: 'http://a:8100', kind: 'old', version: '0.1.0' }] })).toBe('使えるサーバーはありません');
  });
});

describe('tailnetLabel', () => {
  it('describes the states', () => {
    expect(tailnetLabel(null)).toBe('');
    expect(tailnetLabel(ts({ network: 'example.ts.net' }))).toBe('接続済み');
    expect(tailnetLabel(ts({ state: 'NeedsLogin' }))).toBe('ログインが必要です');
    expect(tailnetLabel(ts({ state: '' }))).toBe('起動中');
    expect(tailnetLabel(ts({ error: 'boom' }))).toBe('状態を取得できません（boom）');
  });
});

describe('pcTunnelLabel', () => {
  const tunnel = (over: Partial<TunnelStatus>): TunnelStatus => ({
    enabled: true,
    state: 'running',
    hostname: 'pinohub-pc',
    network: '',
    authUrl: '',
    error: '',
    tun: 'off',
    tunNote: '',
    selfIp: '',
    selfDns: '',
    peers: [],
    ...over,
  });
  it('says why other applications cannot connect, with a button only when it helps', () => {
    expect(pcTunProblem(null)).toBeNull();
    // Nothing to say: working, the Tailscale app carries them, not decided yet
    for (const tun of ['on', 'off', ''] as const) expect(pcTunProblem(tunnel({ tun }))).toBeNull();
    expect(pcTunProblem(tunnel({ tun: 'setup' }))).toEqual({
      name: '管理者権限が必要',
      detail: '他のアプリケーションは tailnet に接続できません',
      approve: true,
    });
    expect(pcTunProblem(tunnel({ tun: 'outdated' }))).toMatchObject({ detail: 'tailnet の接続の更新', approve: true });
    expect(pcTunProblem(tunnel({ tun: 'unavailable', tunNote: '使えません' }))).toEqual({ name: '使えません', detail: '', approve: false });
    expect(pcTunnelLabel(tunnel({ state: 'conflict' }))).toBe('Tailscale アプリが動作中');
  });
  it('describes the states', () => {
    expect(pcTunnelLabel(null)).toBe('');
    expect(pcTunnelLabel(tunnel({}))).toBe('接続済み');
    expect(pcTunnelLabel(tunnel({ state: 'login' }))).toBe('ログインが必要です');
    expect(pcTunnelLabel(tunnel({ state: 'off', enabled: false }))).toBe('停止中');
    expect(pcTunnelLabel(tunnel({ state: 'error', error: '終了コード 1' }))).toBe('停止中（終了コード 1）');
  });
});

describe('serviceLabel', () => {
  it('says starting until the setup settles', () => {
    expect(serviceLabel({ state: 'running', settling: true })).toBe('起動中');
    expect(serviceLabel({ state: 'running', settling: false })).toBe('動作中');
    expect(serviceLabel({ state: 'stopped', settling: false })).toBe('停止中');
  });
});

describe('parsePort', () => {
  it('accepts whole numbers in range only', () => {
    expect(parsePort('1081')).toBe(1081);
    expect(parsePort(' 80 ')).toBe(80);
    expect(parsePort('80', 1024)).toBeNull();
    expect(parsePort('65536')).toBeNull();
    expect(parsePort('12a')).toBeNull();
    expect(parsePort('')).toBeNull();
  });
});
