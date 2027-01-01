// A PC: settings.jsonc can be changed by hand while pinohub runs; the screens read their values again then.
import { isTauri } from '@3pino/app-kit-web/core/platform';
import { isAndroid } from './native';

/** Matches `SETTINGS_EVENT` (src-tauri/src/data/watch.rs). */
const SETTINGS_EVENT = 'pinohub://settings';

/** `problem`: what is wrong with the file (null: nothing). */
export function onPcSettingsChanged(handler: (problem: string | null) => void): () => void {
  if (isAndroid || !isTauri()) return () => {};
  let active = true;
  let unlisten: (() => void) | undefined;
  void import('@tauri-apps/api/event')
    .then(({ listen }) => listen<string | null>(SETTINGS_EVENT, (event) => handler(event.payload)))
    .then((stop) => {
      if (active) unlisten = stop;
      else stop();
    })
    .catch(() => {});
  return () => {
    active = false;
    unlisten?.();
  };
}
