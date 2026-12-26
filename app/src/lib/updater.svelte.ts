// App self-update state wired to @3pino/app-kit-web/updater.
import { isTauri } from '@3pino/app-kit-web/core/platform';
import { createGithubUpdateBackend, Updater } from '@3pino/app-kit-web/updater';
import { isAndroid, native } from './native';
import { ui } from './ui.svelte';
import { confirmBody, withOthersWork } from './updateWork';

const backend = createGithubUpdateBackend({ repo: '3pino/pinohub' });
// A PC: with Pinohub's own work, the other apps' work over its tailnet
if (!isAndroid && backend.restartPlugin) {
  backend.restartPlugin = withOthersWork(backend.restartPlugin, async () =>
    (await native.updateWork(['pinohub'])).filter((a) => a.id !== 'pinohub'),
  );
}

export const updater = new Updater(backend, isTauri(), {
  confirm: (opts) => ui.confirm({ ...opts, body: confirmBody(opts.body) }),
});
