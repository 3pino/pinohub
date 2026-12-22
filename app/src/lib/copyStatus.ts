// Text and action rules for Android clipboard auto-send status in Settings.
import type { CopyButtonStatus } from './native';

export function copyButtonDescription(status: CopyButtonStatus): string | undefined {
  switch (status.state) {
    case 'off':
    case 'running':
      return undefined;
    case 'starting':
      return '起動中';
    case 'no_permission':
      return '権限がありません';
    case 'needs_open':
    case 'stopped':
      return '停止中';
    case 'denied':
      return 'ログへのアクセスが許可されていません';
  }
}

export function canResumeCopyWatch(status: CopyButtonStatus): boolean {
  if (!status.on) return false;
  return status.state === 'needs_open' || status.state === 'stopped' || status.state === 'denied';
}

export function needsCopyGrantConfirm(status: CopyButtonStatus, nextOn: boolean): boolean {
  return nextOn && !status.hasReadLogs;
}

export function copyButtonNeedsPoll(status: CopyButtonStatus): boolean {
  return status.state === 'starting';
}
