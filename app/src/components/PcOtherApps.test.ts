// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from 'vitest';
import { flushSync, mount, unmount } from 'svelte';
import PcOtherApps from './PcOtherApps.svelte';
import { hub } from '../lib/hub.svelte';
import { native, type TunnelStatus } from '../lib/native';

vi.mock('../lib/native', () => ({
  isAndroid: false,
  native: { serverStatus: vi.fn(), tunnelStatus: vi.fn(), tunnelSetup: vi.fn() },
}));
vi.mock('../lib/ui.svelte', () => ({ ui: { toast: vi.fn() } }));

let row: ReturnType<typeof mount> | undefined;
afterEach(async () => {
  if (row) await unmount(row);
  row = undefined;
  hub.pcTunnel = null;
  document.body.innerHTML = '';
  vi.clearAllMocks();
});

const tunnel = (tun: TunnelStatus['tun'], state: TunnelStatus['state'], more: Partial<TunnelStatus> = {}): TunnelStatus => ({
  enabled: true,
  state,
  hostname: 'pinohub-pc',
  network: '',
  authUrl: '',
  error: '',
  tun,
  tunNote: '',
  selfIp: '',
  selfDns: '',
  peers: [],
  ...more,
});

/** `always`: the first-run setup's step. Without it: the home screen and the settings. */
function show(status: TunnelStatus | null, always = false): void {
  hub.pcTunnel = status;
  row = mount(PcOtherApps, { target: document.body, props: { always } });
  flushSync();
}
function read(status: TunnelStatus): void {
  hub.pcTunnel = status;
  flushSync();
}

const rows = () => document.querySelectorAll('.setting-row').length;
const name = () => document.querySelector('.setting-row-name')?.textContent?.trim();
const description = () => document.querySelector('.setting-row-description')?.textContent?.trim();
const approveButton = () => [...document.querySelectorAll('button')].find((b) => b.textContent?.trim() === '許可');

// Working, being decided or connecting, or nothing for this row to say (the tailnet's own row says it)
const QUIET: [string, TunnelStatus, string][] = [
  ['working', tunnel('on', 'running'), '接続可能'],
  ['not decided yet', tunnel('', 'starting'), '接続中'],
  ['starting', tunnel('on', 'starting'), '接続中'],
  ['waiting for the login', tunnel('on', 'login'), 'ログインが必要です'],
  ['waiting for the tailnet’s administrator', tunnel('on', 'approval'), 'サーバーの管理者にお問い合わせください'],
  ['the core stopped and starts again', tunnel('on', 'error', { error: '終了コード 1' }), '停止中（終了コード 1）'],
  ['the Tailscale app runs', tunnel('off', 'conflict'), 'Tailscale アプリが動作中'],
  ['no core in this build', tunnel('off', 'missing'), '未対応'],
  ['switched off', tunnel('off', 'off'), '停止中'],
];

// Something is to be done, or the other applications cannot use the tailnet
const SHOWN: [string, TunnelStatus, string, string | undefined, boolean][] = [
  ['the approval is needed', tunnel('setup', 'running'), '管理者権限が必要', '他のアプリケーションは tailnet に接続できません', true],
  ['the approval is needed for an update', tunnel('outdated', 'running'), '管理者権限が必要', 'tailnet の接続の更新', true],
  ['it cannot be used', tunnel('unavailable', 'running', { tunNote: '使えない理由' }), '使えない理由', undefined, false],
  ['it cannot be used, with no reason', tunnel('unavailable', 'error'), '未対応', undefined, false],
];

describe('PcOtherApps on the home screen and in the settings', () => {
  it('shows nothing before the status is read', () => {
    show(null);
    expect(document.body.textContent?.trim()).toBe('');
  });

  it.each(QUIET)('shows nothing: %s', (_, status) => {
    show(status);
    expect(document.body.textContent?.trim()).toBe('');
    expect(rows()).toBe(0);
  });

  it.each(SHOWN)('shows the row: %s', (_, status, rowName, detail, button) => {
    show(status);
    expect(rows()).toBe(1);
    expect(name()).toBe(rowName);
    expect(description()).toBe(detail);
    expect(!!approveButton()).toBe(button);
  });

  it('does not appear while a working PC starts, signs in and reconnects', () => {
    show(null);
    for (const [, status] of QUIET.filter(([, s]) => s.tun !== 'off')) {
      read(status);
      expect(rows()).toBe(0);
    }
  });

  it('stays while the core starts, signs in and reconnects with something to do', () => {
    show(tunnel('setup', 'starting'));
    const first = document.querySelector('.setting-row');
    for (const state of ['login', 'running', 'error', 'starting', 'running'] as const) {
      read(tunnel('setup', state));
      expect(document.querySelector('.setting-row')).toBe(first);
    }
  });

  it('stays while the approval is made, and goes when it is done', async () => {
    let finish!: () => void;
    vi.mocked(native.tunnelSetup).mockImplementationOnce(() => new Promise((resolve) => (finish = resolve)));
    vi.mocked(native.tunnelStatus).mockResolvedValue(tunnel('on', 'starting'));
    show(tunnel('setup', 'running'));

    approveButton()!.click();
    flushSync();
    expect(approveButton()!.getAttribute('aria-busy')).toBe('true');
    expect(approveButton()!.disabled).toBe(true);
    expect(description()).toBe('他のアプリケーションは tailnet に接続できません');

    finish();
    await vi.waitFor(() => expect(rows()).toBe(0));
  });

  it('stays with the reason when the approval fails', async () => {
    vi.mocked(native.tunnelSetup).mockRejectedValueOnce('取り消されました');
    vi.mocked(native.tunnelStatus).mockResolvedValue(tunnel('setup', 'running'));
    show(tunnel('setup', 'running'));

    approveButton()!.click();
    await vi.waitFor(() => expect(document.querySelector('[role="alert"]')?.textContent).toContain('取り消されました'));
    await vi.waitFor(() => expect(approveButton()!.disabled).toBe(false));
    expect(name()).toBe('管理者権限が必要');
  });
});

// The design system colors the row's icon by these classes: .check-bad is the error color, .check-warn the warning one
const colored = () =>
  ['check-bad', 'check-warn', 'check-ok'].filter((c) => document.querySelector(`.setting-row.${c} > svg.setting-row-icon`));

describe('PcOtherApps icon color', () => {
  // The home screen and the settings, then the first-run setup
  describe.each([false, true])('always: %s', (always) => {
    it.each(SHOWN)('is the error color only while the rights can be given here: %s', (_, status, _name, _detail, button) => {
      show(status, always);
      expect(colored()).toEqual([button ? 'check-bad' : 'check-warn']);
    });
  });

  it('stays the success color for a working PC', () => {
    show(tunnel('on', 'running'), true);
    expect(colored()).toEqual(['check-ok']);
  });
});

describe('PcOtherApps in the first-run setup', () => {
  it('shows nothing before the status is read', () => {
    show(null, true);
    expect(document.body.textContent?.trim()).toBe('');
  });

  it.each(QUIET)('shows the state: %s', (_, status, label) => {
    show(status, true);
    expect(rows()).toBe(1);
    expect(name()).toBe('他のアプリケーション');
    expect(description()).toBe(label);
  });

  it.each(SHOWN)('shows the row: %s', (_, status, rowName, detail, button) => {
    show(status, true);
    expect(rows()).toBe(1);
    expect(name()).toBe(rowName);
    expect(description()).toBe(detail);
    expect(!!approveButton()).toBe(button);
  });
});
