// Taking back what an entry of the history changed: counted first, then asked, then done.
import { errorText } from './errors';
import { native } from './native';
import type { RevertMode, RevertResult } from './sync';
import { sync } from './syncState.svelte';
import { ui } from './ui.svelte';

export interface RevertQuestion {
  title: string;
  okLabel: string;
  /** Said when it is done. */
  done: string;
}

/** 「後で変更された 1 件は除きます。」 */
const skippedText = (counted: RevertResult) =>
  counted.skipped > 0 ? `後で変更された ${counted.skipped} 件は除きます。` : undefined;

/** True: it was done. `path`: for one file. */
export async function revertChange(
  folder: string,
  change: string,
  mode: RevertMode,
  path: string | null,
  question: (counted: RevertResult) => RevertQuestion,
): Promise<boolean> {
  try {
    const counted = await native.syncRevertChange(folder, change, mode, path, true);
    if (counted.reverted === 0) {
      ui.toast('戻せるファイルがありません');
      return false;
    }
    const asked = question(counted);
    const ok = await ui.confirm({ title: asked.title, body: skippedText(counted), okLabel: asked.okLabel });
    if (!ok) return false;
    const result = await native.syncRevertChange(folder, change, mode, path, false);
    if (result.failed > 0) ui.toast(`${result.failed} 件を戻せませんでした`, 'error');
    else ui.toast(asked.done);
    return true;
  } catch (e) {
    ui.toast(errorText(e), 'error');
    return false;
  } finally {
    await sync.refresh();
  }
}
