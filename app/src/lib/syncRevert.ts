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
  /** The title and the button already say that it deletes. */
  deletes?: boolean;
  /** Said when there is nothing to do. */
  nothing?: string;
}

/** What else it does: 「1 件を削除します。後の変更があります。」 */
function consequences(counted: RevertResult, asked: RevertQuestion): string | undefined {
  const said = [
    counted.removed > 0 && !asked.deletes ? `${counted.removed} 件を削除します。` : '',
    counted.later > 0 ? '後の変更があります。' : '',
    counted.skipped > 0 ? `後で変更された ${counted.skipped} 件は除きます。` : '',
  ].join('');
  return said || undefined;
}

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
    const asked = question(counted);
    if (counted.reverted === 0) {
      ui.toast(asked.nothing ?? '戻せるファイルがありません');
      return false;
    }
    const ok = await ui.confirm({ title: asked.title, body: consequences(counted, asked), okLabel: asked.okLabel });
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
