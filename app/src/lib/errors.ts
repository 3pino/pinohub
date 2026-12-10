/** 例外 → 画面に出す文章。Tauri のプラグインの reject は `{ message }` の形で来る */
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

/** pinohub could not become the VPN (HubPlugin's messages start with 「VPN の」). */
export function isVpnProblem(text: string): boolean {
  return text.startsWith('VPN の');
}
