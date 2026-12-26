// What comes back after an update restarts Pinohub (tauri-plugin-update-restart): the screen that was shown. A PC's
// window place and size are the plugin's.
import { updateRestart } from '@3pino/app-kit-web/core/updateRestart';
import { ui } from './ui.svelte';

export function restoreScreenAfterUpdate(): void {
  updateRestart.tabs(ui);
  updateRestart.screen('settingsSub', () => ui.settingsSub, (sub) => (ui.settingsSub = sub));
}
