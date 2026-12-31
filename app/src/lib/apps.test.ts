import { describe, expect, it } from 'vitest';
import { WORKS_LOGOS, appAction, cleanPassword, installErrorText, isPrerelease, keepLatest } from './apps';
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

describe('isPrerelease', () => {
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
  it('compares versions numerically, pre-releases before their release (app-kit-web core/semver)', () => {
    expect(appAction(app('0.2.9', 'v0.2.10'))).toBe('update');
    expect(appAction(app('0.10.0', '0.3.0'))).toBe('none');
    expect(appAction(app('0.2.0-beta.9', '0.2.0-beta.10'))).toBe('update');
    expect(appAction(app('0.2.0-beta.1', '0.2.0'))).toBe('update');
    expect(appAction(app('0.2.0', '0.2.0-beta.1'))).toBe('none');
  });
  it('updates a companion app by its numbers, however many, and never installs it from here', () => {
    const companion = (installed: string | null, latest: string | null) => ({ ...app(installed, latest), companion: true });
    // AdGuard's `4.16` and Shizuku's `13.6.0`
    expect(appAction(companion('4.15.2', '4.16'))).toBe('update');
    expect(appAction(companion('4.16', '4.16.4'))).toBe('update');
    expect(appAction(companion('13.5.4', '13.6.0'))).toBe('update');
    // What the install just put there, or a newer one the app fetched itself
    expect(appAction(companion('4.16.4', '4.16.4'))).toBe('none');
    expect(appAction(companion('4.17', '4.16.4'))).toBe('none');
    expect(appAction(companion('4.16.4', null))).toBe('none');
    expect(appAction(companion(null, '4.16.4'))).toBe('none');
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

describe('WORKS_LOGOS', () => {
  it('has the hue and line art of every app of 3pino/works apps.json', () => {
    expect(Object.keys(WORKS_LOGOS)).toEqual(['pinohub', 'disnans', 'fixplor', 'hastrok', 'kakiume', 'offsave', 'widfull']);
    expect(WORKS_LOGOS.pinohub.hue).toBe(170);
    expect(WORKS_LOGOS.disnans.art).toMatch(/^<path d="/);
  });
});
