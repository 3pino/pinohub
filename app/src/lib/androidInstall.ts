// Android: one install can be several calls of `install_app` (ScreenInstall.kt). It stops to ask about work that started
// since the screen's question, about updating an app that cannot save and, for Pinohub's own update, for the screen to
// save; the core holds what it downloaded until the next call or `discard_install`.
import type { AppWork, BatchInstallResult, InstallOptions, InstallResult } from './native';

/** What one call answers. */
export type InstallStep =
  | InstallResult
  | { ok: false; code: 'confirm'; message: string; apps: AppWork[] }
  | { ok: false; code: 'unsaved'; message: string; name: string };

export interface InstallCall {
  /** The work the user agreed to interrupt (app id -> mark). */
  confirmed: Record<string, string>;
  /** Pinohub's own: the screen has saved. */
  saved: boolean;
  /** The user agreed to update the app although it cannot save. */
  discard: boolean;
  /** A call that goes on with what the one before it downloaded. */
  resume: boolean;
  /** Pinohub's own: how the other installs ended, kept for after it. */
  results: BatchInstallResult[];
}

export interface InstallCalls {
  install: (call: InstallCall) => Promise<InstallStep>;
  discard: () => Promise<unknown>;
}

export async function installOnAndroid(calls: InstallCalls, options: InstallOptions): Promise<InstallResult> {
  let saved = false;
  let resume = false;
  let discard = false;
  for (;;) {
    const call = { confirmed: options.confirmed, saved, resume, discard, results: options.results ?? [] };
    const step = await calls.install(call);
    if (step.ok) return step;
    resume = true;
    if ('apps' in step) {
      if (!(await options.ask(step.apps))) {
        await calls.discard();
        return { ok: false, code: 'cancelled', message: '' };
      }
      for (const app of step.apps) options.confirmed[app.id] = app.mark;
    } else if ('name' in step && step.code === 'unsaved' && !discard) {
      if (!(await options.askUnsaved(step.name))) {
        await calls.discard();
        return { ok: false, code: 'cancelled', message: '' };
      }
      discard = true;
    } else if (step.code === 'save' && !saved) {
      try {
        await options.save?.();
      } catch (e) {
        console.warn('cannot save the screen:', e);
        await calls.discard();
        return { ok: false, code: 'save_failed', message: '保存できませんでした' };
      }
      saved = true;
    } else {
      return step;
    }
  }
}
