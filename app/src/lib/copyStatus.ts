// Text and action rules for the Android copy-button status in Settings.
import type { CopyButtonStatus } from './native';

export function copyButtonDescription(status: CopyButtonStatus): string {
  switch (status.state) {
    case 'off':
      return '初回のみ Shizuku で権限を付与します。付与後は Shizuku が停止していても動作します';
    case 'no_permission':
      return '必要な権限がありません。オンにすると Shizuku で付与します';
    case 'needs_open':
      return 'コピー検知は停止中です。アプリを開くか「再開」を押してください';
    case 'starting':
      return 'ログの読み取りを確認しています';
    case 'running':
      return '監視中（機密の内容は自動送信しません）';
    case 'denied':
      if (status.cooldownMs > 0) {
        return `ログの読み取りが拒否されました。あと ${Math.ceil(status.cooldownMs / 1000)} 秒ほど待ってから再開してください`;
      }
      return 'ログの読み取りが拒否されました。再開すると確認が出ます';
    case 'stopped':
      return 'コピー検知が停止しました。再開してください';
  }
}

export function canResumeCopyWatch(status: CopyButtonStatus): boolean {
  if (!status.on) return false;
  if (status.state === 'needs_open' || status.state === 'stopped') return true;
  return status.state === 'denied' && status.cooldownMs <= 0;
}

export function needsCopyGrantConfirm(status: CopyButtonStatus, nextOn: boolean): boolean {
  return nextOn && !status.hasReadLogs;
}

export function copyButtonNeedsPoll(status: CopyButtonStatus): boolean {
  return status.state === 'starting' || (status.state === 'denied' && status.cooldownMs > 0);
}
