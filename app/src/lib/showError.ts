import { errorText, isVpnProblem } from './errors';
import { native } from './native';
import { ui } from './ui.svelte';

/** A VPN problem is no consent, or another app's always-on VPN. */
export function showError(e: unknown): void {
  const text = errorText(e);
  if (!isVpnProblem(text)) {
    ui.toast(text, 'error');
    return;
  }
  ui.toast(text, 'error', { label: 'VPN の設定', run: () => void native.runAction('vpn_settings').catch(() => {}) }, 10_000);
}
