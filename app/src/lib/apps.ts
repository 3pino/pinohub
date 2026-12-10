// Pure helpers for the apps screen (tested in apps.test.ts).
import { BRAND_ICONS } from '@3pino/ui-kit-web/brandIcons';
import type { CatalogApp, ShizukuState } from './native';

export type AppAction = 'install' | 'update' | 'none';

/** A 3pino Works app's icon: the `--hue` of its make-app-icons and its line art (inside the 24-unit `<svg>`). */
export interface WorksLogo {
  hue: number;
  art: string;
}

/** The logos of the catalog apps (ui-kit-web's brand icons where it has them, else each app's icon.svg). */
export const WORKS_LOGOS: Record<string, WorksLogo> = {
  pinohub: {
    hue: 170,
    art: '<circle cx="8" cy="7" r="4"/><circle cx="4" cy="19" r="2"/><circle cx="12" cy="19" r="2"/><circle cx="20" cy="19" r="2"/><path d="M4 7v10"/><path d="M10.53 14.59 11.37 17.1"/><path d="M16 7a4 4 0 0 1 4 4v6"/>',
  },
  disnans: { hue: 248, art: BRAND_ICONS['disnans-logo'].body },
  fixplor: { hue: 104, art: BRAND_ICONS['fixplor-logo'].body },
  offsave: {
    hue: 144,
    art: '<path d="M12 18h.01"/><path d="M18 18v2a2 2 0 01-2 2H8a2 2 0 01-2-2V6"/><path d="m2 2 20 20"/><path d="M7.682 2.025A2 2 0 018 2h8a2 2 0 012 2v8.343"/>',
  },
};

/**
 * Compares dotted versions (`0.2.10` > `0.2.9`); a pre-release sorts before its release, and
 * pre-releases compare part by part as semver does (`beta.10` > `beta.9`). Same as Catalog.kt.
 */
export function compareVersions(a: string, b: string): number {
  const split = (v: string) => {
    const s = v.replace(/^v/, '').split('+', 1)[0];
    const dash = s.indexOf('-');
    const core = dash >= 0 ? s.slice(0, dash) : s;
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
  const px = x.pre.split('.');
  const py = y.pre.split('.');
  for (let i = 0; i < Math.max(px.length, py.length); i++) {
    if (px[i] === undefined) return -1;
    if (py[i] === undefined) return 1;
    const nx = /^\d+$/.test(px[i]);
    const ny = /^\d+$/.test(py[i]);
    const d = nx && ny ? Number(px[i]) - Number(py[i]) : nx ? -1 : ny ? 1 : px[i] < py[i] ? -1 : px[i] > py[i] ? 1 : 0;
    if (d !== 0) return Math.sign(d);
  }
  return 0;
}

/** A pre-release (`0.2.0-beta.1`): shown as a beta. */
export const isPrerelease = (v: string | null | undefined): boolean => !!v && v.replace(/^v/, '').split('+', 1)[0].includes('-');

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

/** AdGuard's copy button for the 自動化 password copies `password: <it>`: keep only the password. */
export function cleanPassword(s: string): string {
  return s.trim().replace(/^password\s*[:：]\s*/i, '');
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
