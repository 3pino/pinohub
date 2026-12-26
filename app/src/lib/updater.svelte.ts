// App self-update state wired to @3pino/app-kit-web/updater.
import { isTauri } from '@3pino/app-kit-web/core/platform';
import { createGithubUpdateBackend, Updater } from '@3pino/app-kit-web/updater';
import { catalog } from './catalog.svelte';
import { isAndroid, native } from './native';
import { ui } from './ui.svelte';
import { holdWhileWaiting, withOthersWork } from './updateWork';

const backend = createGithubUpdateBackend({ repo: '3pino/pinohub' });
// A PC: with Pinohub's own work, the other apps' work over its tailnet and their installs
if (!isAndroid && backend.restartPlugin) {
  backend.restartPlugin = withOthersWork(backend.restartPlugin, {
    work: async () => (await native.updateWork(['pinohub'])).filter((a) => a.id !== 'pinohub'),
    installing: async () => Object.keys((await native.installStatus()).states).length > 0,
    restartWhenClear: async (confirmed) => {
      await native.restartWhenClear(confirmed);
      // The row of the apps screen waits too
      await catalog.loadApps(false, { quiet: true });
    },
  });
}

export const updater = new Updater(backend, isTauri(), { confirm: ui.confirm });
if (!isAndroid && isTauri()) {
  holdWhileWaiting(updater, async () => (await native.catalog(false)).apps.find((a) => a.id === 'pinohub')?.pending ?? null);
}
