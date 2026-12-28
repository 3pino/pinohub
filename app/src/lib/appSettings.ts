// 「開始」 of 「アプリの設定」 (src-tauri/src/sync), from the list and from its page.
import { errorText } from './errors';
import { native } from './native';
import { sync } from './syncState.svelte';
import { ui } from './ui.svelte';

export async function startAppSettings(): Promise<void> {
  try {
    const tools = await native.syncAppSettingsTools();
    if (tools.length > 0) {
      const ask = { title: '開始しますか？', body: `${tools.join('、')} が同期しているフォルダです`, okLabel: '開始' };
      if (!(await ui.confirm(ask))) return;
    }
    await native.syncAppSettingsStart();
  } catch (e) {
    ui.toast(errorText(e), 'error');
  } finally {
    await sync.refresh();
    await sync.askServer().catch(() => {});
  }
}
