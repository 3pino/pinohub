// The app's self-update (Tauri's updater, the APK download, GitHub releases), wired to the shared UpdateBackend.
// The mechanism lives in @3pino/app-kit-web/updater (createGithubUpdateBackend); only the repository is decided here.
import { createGithubUpdateBackend, releasesUrl, type UpdateBackend } from '@3pino/app-kit-web/updater';

export const REPO = '3pino/pinohub';
export const RELEASES_URL = releasesUrl(REPO);

export const tauriUpdateBackend = (): UpdateBackend => createGithubUpdateBackend({ repo: REPO });
