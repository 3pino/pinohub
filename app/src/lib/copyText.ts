// Puts a text on the clipboard (from a tap: the webview allows it then). Falls back to a hidden field when the
// clipboard API is missing or refused (a webview without a secure context).
export async function copyText(text: string): Promise<void> {
  try {
    await navigator.clipboard.writeText(text);
    return;
  } catch {
    // Try the old way
  }
  const field = document.createElement('textarea');
  field.value = text;
  field.setAttribute('readonly', '');
  field.style.position = 'fixed';
  field.style.opacity = '0';
  document.body.appendChild(field);
  field.select();
  try {
    if (!document.execCommand('copy')) throw new Error('コピーできませんでした');
  } finally {
    field.remove();
  }
}
