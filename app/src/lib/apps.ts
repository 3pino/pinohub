// Pure helpers for the apps screen (tested in apps.test.ts).
import type { CatalogApp, ShizukuState } from './native';

export type AppAction = 'install' | 'update' | 'none';

/** Compares dotted versions (`0.2.10` > `0.2.9`); a pre-release sorts before its release. Same as Catalog.kt. */
export function compareVersions(a: string, b: string): number {
  const split = (v: string) => {
    const s = v.replace(/^v/, '');
    const core = s.split(/[-+]/, 1)[0];
    const dash = s.indexOf('-');
    return { nums: core.split('.').map((x) => Number.parseInt(x, 10) || 0), pre: dash >= 0 ? s.slice(dash + 1) : '' };
  };
  const x = split(a);
  const y = split(b);
  for (let i = 0; i < Math.max(x.nums.length, y.nums.length); i++) {
    const d = (x.nums[i] ?? 0) - (y.nums[i] ?? 0);
    if (d !== 0) return Math.sign(d);
  }
  if (!x.pre && y.pre) return 1;
  if (x.pre && !y.pre) return -1;
  return x.pre < y.pre ? -1 : x.pre > y.pre ? 1 : 0;
}

/** What the button of an app does: install it, update it, or nothing (up to date or unknown). */
export function appAction(app: CatalogApp): AppAction {
  if (!app.installed) return app.latest ? 'install' : 'none';
  if (!app.latest) return 'none';
  return compareVersions(app.latest, app.installed) > 0 ? 'update' : 'none';
}

export const SHIZUKU_TEXT: Record<ShizukuState, string> = {
  not_installed: 'Shizuku が入っていません',
  not_running: 'Shizuku が止まっています',
  too_old: 'Shizuku が古すぎます',
  no_permission: 'まだ許可がありません',
  denied: 'Shizuku で拒否されています',
  ready: '使えます',
};

/** The screen's words for Installer.Failure's codes (Installer.kt). */
export function installErrorText(code: string, message: string): string {
  if (code.startsWith('shizuku_')) return SHIZUKU_TEXT[code.slice('shizuku_'.length) as ShizukuState] ?? 'Shizuku が使えません';
  switch (code) {
    case 'no_release':
      return 'まだリリースがありません';
    case 'download_failed':
      return `ダウンロードできませんでした（${message}）`;
    case 'bad_package':
      return `中身が違います（${message}）`;
    case 'bad_signature':
      return '署名が違うので、入れませんでした';
    case 'installed_other_signer':
      return '入っているアプリの署名が違います（先にアンインストール）';
    case 'install_failed':
      return `インストールに失敗しました（${message}）`;
    default:
      return message || code;
  }
}

/** Shizuku-compatible apps (any one of them is enough). */
export const SHIZUKU_SOURCES: { name: string; url: string; note: string }[] = [
  { name: 'Shizuku', url: 'https://github.com/RikkaApps/Shizuku/releases', note: '本家' },
  { name: 'Shizuku-Next', url: 'https://github.com/rushiranpise/Shizuku-Next/releases', note: '' },
  { name: 'Shizuku+', url: 'https://github.com/thejaustin/ShizukuPlus/releases', note: 'Drop-In 版' },
  { name: 'Porter', url: 'https://github.com/d4rken-org/porter/releases', note: 'Compatibility も入れる' },
];
