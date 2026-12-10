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
  not_installed: 'Shizuku がインストールされていません',
  not_running: 'Shizuku が停止しています',
  too_old: 'Shizuku のバージョンが古すぎます',
  no_permission: '権限が許可されていません',
  denied: 'Shizuku で拒否されています',
  ready: '接続済み',
};

/**
 * A catalog read without the network has no latest versions: keep the ones read before, so the
 * buttons do not flicker while the screen comes back.
 */
export function keepLatest(next: CatalogApp[], prev: CatalogApp[]): CatalogApp[] {
  return next.map((a) => {
    const old = prev.find((p) => p.id === a.id);
    return a.latest || a.latestError || !old ? a : { ...a, latest: old.latest, latestError: old.latestError };
  });
}

/** The screen's words for Installer.Failure's codes (Installer.kt). */
export function installErrorText(code: string, message: string): string {
  if (code.startsWith('shizuku_')) return SHIZUKU_TEXT[code.slice('shizuku_'.length) as ShizukuState] ?? 'Shizuku を利用できません';
  switch (code) {
    case 'no_release':
      return 'まだリリースがありません';
    case 'download_failed':
      return `ダウンロードできませんでした（${message}）`;
    case 'bad_package':
      return `パッケージの内容が不正です（${message}）`;
    case 'bad_signature':
      return '署名が異なるためインストールできませんでした';
    case 'installed_other_signer':
      return 'インストール済みアプリの署名が異なります（先にアンインストールしてください）';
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
  { name: 'Porter', url: 'https://github.com/d4rken-org/porter/releases', note: 'Compatibility もインストール' },
];
