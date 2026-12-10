// Opens a link in the default app (the browser). A refusal shows as a toast instead of vanishing.
import { errorText } from './errors';
import { ui } from './ui.svelte';

export async function openExternal(url: string): Promise<void> {
  try {
    const { openUrl } = await import('@tauri-apps/plugin-opener');
    await openUrl(url);
  } catch (e) {
    ui.toast(`開けませんでした（${errorText(e)}）`, 'error');
  }
}
