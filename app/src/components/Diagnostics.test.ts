// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from 'vitest';
import { flushSync, mount, unmount } from 'svelte';
import Diagnostics from './Diagnostics.svelte';
import { native } from '../lib/native';
import type { ConnectionResult } from '../lib/native';

vi.mock('../lib/native', () => ({
  isAndroid: true,
  native: { connectionTest: vi.fn(), testInternet: vi.fn() },
}));
vi.mock('../lib/hub.svelte', () => ({ hub: { status: { state: 'running' } } }));
vi.mock('../lib/ui.svelte', () => ({ ui: { toast: vi.fn() } }));
// The shared page's own calls (the report): there is no app behind it here
vi.mock('@tauri-apps/api/core', async (original) => ({
  ...(await original<typeof import('@tauri-apps/api/core')>()),
  invoke: vi.fn(async () => {
    throw new Error('no app');
  }),
}));

let page: ReturnType<typeof mount> | undefined;
afterEach(async () => {
  if (page) await unmount(page);
  page = undefined;
  document.body.innerHTML = '';
  vi.clearAllMocks();
});

const row = (name: string): HTMLElement => {
  const found = [...document.querySelectorAll<HTMLElement>('.setting-row')].find(
    (r) => r.querySelector('.setting-row-name')?.textContent === name,
  );
  if (!found) throw new Error(`no row: ${name}`);
  return found;
};
const button = (name: string): HTMLButtonElement => row(name).querySelector('button')!;
const result = (name: string): string | undefined => row(name).querySelector('.setting-row-description')?.textContent ?? undefined;

function open(): void {
  page = mount(Diagnostics, { target: document.body, props: { onback: () => {} } });
  flushSync();
}

describe('Diagnostics checks', () => {
  it('runs one check at a time, and says how the connection test ended in its row', async () => {
    let finish!: (r: ConnectionResult) => void;
    vi.mocked(native.connectionTest).mockImplementationOnce(() => new Promise((resolve) => (finish = resolve)));
    open();
    expect(result('通信テスト')).toBeUndefined();

    button('通信テスト').click();
    flushSync();
    expect(button('通信テスト').textContent).toContain('確認中');
    expect(button('通信テスト').disabled).toBe(true);
    expect(button('外部 IP アドレス').disabled).toBe(true);
    expect(button('外部 IP アドレス').textContent).not.toContain('確認中');

    finish({ ok: false, failed: ['DNS', 'HTTPS'] });
    await vi.waitFor(() => expect(button('通信テスト').disabled).toBe(false));
    expect(button('外部 IP アドレス').disabled).toBe(false);
    expect(result('通信テスト')).toBe('失敗: DNS・HTTPS');
    expect(row('通信テスト').classList).toContain('connection-failed');

    vi.mocked(native.connectionTest).mockResolvedValueOnce({ ok: true, failed: [] });
    button('通信テスト').click();
    await vi.waitFor(() => expect(result('通信テスト')).toBe('成功'));
    expect(row('通信テスト').classList).not.toContain('connection-failed');
  });

  it('keeps the connection test off while the external IP is checked', async () => {
    let finish!: (r: { viaProxy: string; direct: string }) => void;
    vi.mocked(native.testInternet).mockImplementationOnce(() => new Promise((resolve) => (finish = resolve)));
    open();

    button('外部 IP アドレス').click();
    flushSync();
    expect(button('通信テスト').disabled).toBe(true);
    expect(button('外部 IP アドレス').disabled).toBe(true);

    finish({ viaProxy: '192.0.2.1', direct: '192.0.2.2' });
    await vi.waitFor(() => expect(button('通信テスト').disabled).toBe(false));
    expect(document.querySelector('.internet')!.textContent).toContain('192.0.2.1');
  });
});
