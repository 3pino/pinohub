// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from 'vitest';
import { mount, tick, unmount } from 'svelte';
import TailnetDevices from './TailnetDevices.svelte';
import { native, type DisplayStatus } from '../lib/native';
import type { Device } from '../lib/devices';

vi.mock('../lib/native', () => ({ isAndroid: false, native: { displayStatus: vi.fn() } }));
vi.mock('../lib/ui.svelte', () => ({ ui: { toast: vi.fn(), confirm: vi.fn() } }));
vi.mock('../lib/open', () => ({ openExternal: vi.fn() }));

let list: ReturnType<typeof mount> | undefined;
afterEach(async () => {
  if (list) await unmount(list);
  list = undefined;
  document.body.innerHTML = '';
  vi.clearAllMocks();
});

const tablet: Device = { self: false, name: 'tablet', os: 'android', ip: '100.64.0.2', dns: '', path: '', online: true };

async function show(status: Partial<DisplayStatus>): Promise<string> {
  vi.mocked(native.displayStatus).mockResolvedValue({ supported: false, joined: [], ...status } as DisplayStatus);
  list = mount(TailnetDevices, { target: document.body, props: { devices: [tablet] } });
  await vi.waitFor(() => expect(native.displayStatus).toHaveBeenCalled());
  await tick();
  await tick();
  return document.body.textContent ?? '';
}

describe('extended screen on a PC that cannot have one', () => {
  it('says it is not supported while an Android device is on the cable', async () => {
    expect(await show({ cabled: true })).toContain('未対応');
  });

  it('says nothing without a device on the cable', async () => {
    const text = await show({ cabled: false });
    expect(text).not.toContain('拡張画面');
    expect(text).not.toContain('未対応');
  });
});
