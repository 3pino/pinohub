// What comes back after an update restarts Pinohub on a PC (tauri-plugin-update-restart): the screen that was shown.
// The window's place and size are the plugin's.
import { updateRestart } from '@3pino/app-kit-web/core/updateRestart';
import { ui } from './ui.svelte';

export function restoreScreenAfterUpdate(): void {
  updateRestart.tabs(ui);
  updateRestart.screen('settingsSub', () => ui.settingsSub, (sub) => (ui.settingsSub = sub));
}
