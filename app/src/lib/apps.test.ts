import { describe, expect, it } from 'vitest';
import { appAction, compareVersions, installErrorText, shizukuLabel } from './apps';
import type { CatalogApp } from './native';

const app = (installed: string | null, latest: string | null): CatalogApp => ({
  id: 'x',
  name: 'x',
  pkg: 'dev.x.app',
  description: '',
  releasesUrl: '',
  installed,
  latest,
  latestError: null,
  icon: null,
});

describe('compareVersions', () => {
  it('compares numerically, like Catalog.kt', () => {
    expect(compareVersions('0.2.10', '0.2.9')).toBe(1);
    expect(compareVersions('v1.0.0', '1.0.0')).toBe(0);
    expect(compareVersions('1.0', '1.0.0')).toBe(0);
    expect(compareVersions('1.0.0-beta', '1.0.0')).toBe(-1);
    expect(compareVersions('0.3.0', '0.10.0')).toBe(-1);
  });
});

describe('appAction', () => {
  it('installs, updates or does nothing', () => {
    expect(appAction(app(null, '1.0.0'))).toBe('install');
    expect(appAction(app(null, null))).toBe('none');
    expect(appAction(app('1.0.0', '1.0.1'))).toBe('update');
    expect(appAction(app('1.0.1', '1.0.1'))).toBe('none');
    expect(appAction(app('1.0.2', '1.0.1'))).toBe('none');
    expect(appAction(app('1.0.0', null))).toBe('none');
  });
});

describe('shizukuLabel', () => {
  it('tells what the server runs as when connected', () => {
    expect(shizukuLabel({ state: 'ready', manager: null, runsAs: 'adb' })).toBe('接続済み（adb 権限）');
    expect(shizukuLabel({ state: 'ready', manager: null, runsAs: null })).toBe('接続済み');
    expect(shizukuLabel({ state: 'not_running', manager: null, runsAs: null })).toBe('Shizuku が停止しています');
  });
});

describe('installErrorText', () => {
  it('words the codes', () => {
    expect(installErrorText('shizuku_not_running', '')).toContain('停止しています');
    expect(installErrorText('bad_signature', '')).toContain('署名');
    expect(installErrorText('mystery', 'raw')).toBe('raw');
  });
});
