import type { CopyButtonStatus } from './native';

/** An enabled preference needs Shizuku to watch the clipboard. */
export function copyButtonDescription(status: CopyButtonStatus): string | undefined {
  return status.on && !status.hasShizuku ? 'Shizuku が必要です' : undefined;
}
