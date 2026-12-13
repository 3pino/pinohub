// App self-update state wired to @3pino/app-kit-web/updater.
import { createGithubUpdater } from '@3pino/app-kit-web/updater';

export const updater = createGithubUpdater({ repo: '3pino/pinohub' });
