// Pure helpers for the apps screen (tested in apps.test.ts).
import { isNewer } from '@3pino/app-kit-web/core/semver';
import type { CatalogApp, InstallNotice, InstallPhase, ShizukuState } from './native';
import { WORKS_APPS } from './worksApps';

export type AppAction = 'install' | 'update' | 'none';

/** A 3pino Works app's icon: the `--hue` of its make-app-icons and its line art (inside the 24-unit `<svg>`). */
export interface WorksLogo {
  hue: number;
  art: string;
}

/** The logos of the 3pino Works apps (3pino/works apps.json, the same line art as each app's icon.svg). */
export const WORKS_LOGOS: Record<string, WorksLogo> = Object.fromEntries(
  Object.entries(WORKS_APPS).map(([id, a]) => [id, { hue: a.hue, art: a.art }]),
);

/** A pre-release (`0.2.0-beta.1`): shown as a beta. */
export const isPrerelease = (v: string | null | undefined): boolean => !!v && v.replace(/^v/, '').split('+', 1)[0].includes('-');

/**
 * Number by number: the companion apps' versions have two to four numbers (`4.16`, `13.6.0`), which semver does not
 * read.
 */
function isHigher(latest: string, installed: string): boolean {
  const numbers = (v: string) => (/^v?(\d+(?:\.\d+)*)/.exec(v)?.[1] ?? '0').split('.').map(Number);
  const a = numbers(latest);
  const b = numbers(installed);
  for (let i = 0; i < Math.max(a.length, b.length); i++) {
    const d = (a[i] ?? 0) - (b[i] ?? 0);
    if (d !== 0) return d > 0;
  }
  return false;
}

/** What the button of an app does: install it, update it, or nothing (up to date or unknown). */
export function appAction(app: CatalogApp): AppAction {
  // A companion app is only updated here; its row installs it in the setup's way
  if (app.companion) return app.installed && app.latest && isHigher(app.latest, app.installed) ? 'update' : 'none';
  if (!app.installed) return app.latest ? 'install' : 'none';
  if (!app.latest) return 'none';
  // What is installed and not yet running is not downloaded and installed again
  return isNewer(app.latest, app.pending ?? app.installed) ? 'update' : 'none';
}

export interface AppUpdateResult {
  ok: boolean;
  text: string;
  /** Installed, but something is left to the user (shown as a warning). */
  warn?: boolean;
}

/** What is left to the user after an install. */
export const INSTALL_NOTICE_TEXT: Record<InstallNotice, string> = {
  restartFcitx5: 'fcitx5 の再起動が必要',
};

export const PHASE_TEXT: Record<InstallPhase, string> = {
  downloading: 'ダウンロード中',
  waiting: '待機中',
  installing: 'インストール中',
};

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

/** The list with one app's installed version replaced: what an install has just put on the device. */
export function withInstalled(apps: CatalogApp[], id: string, version: string): CatalogApp[] {
  return apps.map((a) => (a.id === id ? { ...a, installed: version } : a));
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

/**
 * The Shizuku apps the screens offer (any one of them is enough). Only these two are offered; any app that answers
 * Shizuku's API (Shizuku+, Porter's compatibility app) is still found and used (ShizukuShell.state).
 */
export const SHIZUKU_SOURCES: { name: string; url: string; note: string }[] = [
  { name: 'Shizuku', url: 'https://github.com/RikkaApps/Shizuku/releases', note: '本家' },
  { name: 'Shizuku-Next', url: 'https://github.com/rushiranpise/Shizuku-Next/releases', note: '' },
];
