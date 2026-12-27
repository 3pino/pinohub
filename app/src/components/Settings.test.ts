// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from 'vitest';
import { flushSync, mount, unmount } from 'svelte';
import Settings from './Settings.svelte';
import { hub } from '../lib/hub.svelte';
import type { TunnelStatus } from '../lib/native';
import type { Updater } from '@3pino/app-kit-web/updater';

// The settings screen of a PC
vi.mock('../lib/native', () => ({
  isAndroid: false,
  native: { autostartEnabled: vi.fn(async () => false), serverStatus: vi.fn(), tunnelStatus: vi.fn() },
  ANDROID_SETTINGS: [],
  SETTINGS_FILE_ACCESS: { id: 'all_files', name: '' },
  hubSettings: {},
}));
vi.mock('../lib/ui.svelte', () => ({ ui: { settingsSub: null, toast: vi.fn(), pushLayer: vi.fn() } }));

const updater = {
  supported: false,
  version: null,
  state: { kind: 'idle' },
  loadVersion: vi.fn(async () => {}),
} as unknown as Updater;

let page: ReturnType<typeof mount> | undefined;
afterEach(async () => {
  if (page) await unmount(page);
  page = undefined;
  hub.pcTunnel = null;
  document.body.innerHTML = '';
  vi.clearAllMocks();
});

const tunnel = (tun: TunnelStatus['tun']): TunnelStatus => ({
  enabled: true,
  state: 'running',
  hostname: 'pinohub-pc',
  network: '',
  authUrl: '',
  error: '',
  tun,
  tunNote: '',
  selfIp: '',
  selfDns: '',
  peers: [],
});

function read(tun: TunnelStatus['tun']): void {
  hub.pcTunnel = tunnel(tun);
  page ??= mount(Settings, { target: document.body, props: { updater } });
  flushSync();
}

const tailnet = (): HTMLElement => {
  const found = [...document.querySelectorAll<HTMLElement>('.setting-row')].find(
    (r) => r.querySelector('.setting-row-name')?.textContent === 'tailnet',
  );
  if (!found) throw new Error('no tailnet row');
  return found;
};
const description = () => tailnet().querySelector('.setting-row-description')?.textContent ?? undefined;
// The rows whose icon takes a state's color (design-system: .check-bad is the error color)
const colored = () => [...document.querySelectorAll('.check-bad, .check-warn, .check-ok')];

describe('the tailnet row of a PC’s settings', () => {
  it.each(['setup', 'outdated'] as const)('has its icon in the error color while the rights are needed: %s', (tun) => {
    read(tun);
    expect(description()).toBe('管理者権限が必要');
    expect(tailnet().matches('.check-bad')).toBe(true);
    expect(tailnet().querySelector(':scope > svg.setting-row-icon')).not.toBeNull();
    expect(colored()).toEqual([tailnet()]);
  });

  it.each(['on', 'off', '', 'unavailable'] as const)('keeps the icon’s own color otherwise: %s', (tun) => {
    read(tun);
    expect(description()).toBeUndefined();
    expect(tailnet().querySelector(':scope > svg.setting-row-icon')).not.toBeNull();
    expect(colored()).toEqual([]);
  });

  it('gets its color back once the rights are given', () => {
    read('setup');
    read('on');
    expect(colored()).toEqual([]);
  });
});
