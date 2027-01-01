/** Tauri のプラグインの reject は `{ message }` の形で来る */
export function errorText(e: unknown): string {
  if (e instanceof Error) return e.message;
  if (typeof e === 'string') return e;
  if (e && typeof e === 'object' && 'message' in e && typeof e.message === 'string') return e.message;
  try {
    return JSON.stringify(e);
  } catch {
    return String(e);
  }
}

/** HubPlugin's messages for not becoming the VPN start with 「VPN の」. */
export function isVpnProblem(text: string): boolean {
  return text.startsWith('VPN の');
}
