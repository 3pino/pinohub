// What comes back after an update restarts Pinohub (tauri-plugin-update-restart): the screen that was shown. A PC's
// window place and size are the plugin's. The screen changes only with the app in front, so what it shows as it goes to
// the background is also what is saved if it cannot answer there.
import { updateRestart } from '@3pino/app-kit-web/core/updateRestart';
import { ui } from './ui.svelte';

export function restoreScreenAfterUpdate(): void {
  updateRestart.tabs(ui);
  const settingsSub = () => ui.settingsSub;
  updateRestart.screen('settingsSub', settingsSub, (sub) => (ui.settingsSub = sub), settingsSub);
  // Plain copies: the state's proxies cannot be cloned. A folder half way through being added is started again, and
  // a file's comparison is opened again from its entry
  const syncPages = () =>
    ui.syncPages
      .filter((page) => !['add', 'share', 'download', 'diff', 'exclude'].includes(page.name))
      .map((page) => ({ ...page }));
  updateRestart.screen('syncPages', syncPages, (pages) => (ui.syncPages = pages), syncPages);
}
