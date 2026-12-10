import { describe, expect, it } from 'vitest';
import { appAction, cleanPassword, compareVersions, installErrorText, isPrerelease, keepLatest } from './apps';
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
  it('orders pre-releases like semver', () => {
    expect(compareVersions('0.2.0-beta.10', '0.2.0-beta.9')).toBe(1);
    expect(compareVersions('0.2.0-beta.1', '0.2.0-beta')).toBe(1);
    expect(compareVersions('0.2.0-alpha.1', '0.2.0-beta.1')).toBe(-1);
    expect(compareVersions('0.2.0-1', '0.2.0-beta')).toBe(-1);
    expect(compareVersions('0.2.0-beta.1', '0.1.9')).toBe(1);
  });
  it('tells a pre-release', () => {
    expect(isPrerelease('0.2.0-beta.1')).toBe(true);
    expect(isPrerelease('v0.2.0')).toBe(false);
    expect(isPrerelease(null)).toBe(false);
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

describe('keepLatest', () => {
  it('keeps the latest versions read before', () => {
    const [kept] = keepLatest([app('1.0.0', null)], [app('1.0.0', '1.0.1')]);
    expect(kept.latest).toBe('1.0.1');
    const [fresh] = keepLatest([app('1.0.1', '1.0.2')], [app('1.0.0', '1.0.1')]);
    expect(fresh.latest).toBe('1.0.2');
  });
});

describe('cleanPassword', () => {
  it('drops the prefix of the copy button', () => {
    expect(cleanPassword('password: jXsD6c8')).toBe('jXsD6c8');
    expect(cleanPassword(' Password:jXsD6c8\n')).toBe('jXsD6c8');
  });
  it('keeps a plain password', () => {
    expect(cleanPassword('jXsD6c8')).toBe('jXsD6c8');
    expect(cleanPassword('mypassword: x')).toBe('mypassword: x');
  });
});

describe('installErrorText', () => {
  it('words the codes', () => {
    expect(installErrorText('shizuku_not_running', '')).toContain('停止しています');
    expect(installErrorText('bad_signature', '')).toContain('署名');
    expect(installErrorText('mystery', 'raw')).toBe('raw');
  });
});
