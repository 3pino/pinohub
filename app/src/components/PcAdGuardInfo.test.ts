// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from 'vitest';
import { flushSync, mount, unmount } from 'svelte';
import PcAdGuardInfo from './PcAdGuardInfo.svelte';

const os = vi.hoisted(() => ({ linux: false }));
vi.mock('@3pino/app-kit-web/core/platform', () => ({ isLinuxDesktop: () => os.linux }));
vi.mock('../lib/ui.svelte', () => ({ ui: { pushLayer: () => () => {} } }));

let dialog: ReturnType<typeof mount> | undefined;
afterEach(async () => {
  if (dialog) await unmount(dialog);
  dialog = undefined;
  document.body.innerHTML = '';
});

function show(linux: boolean): string {
  os.linux = linux;
  dialog = mount(PcAdGuardInfo, { target: document.body, props: { onclose: () => {} } });
  flushSync();
  return document.querySelector('[role="dialog"]')?.textContent ?? '';
}

// The settings that only one of the two OSes has
const WINDOWS = ['localhostをフィルタリングする', 'キルスイッチ', 'Wintunを使用する'];
const LINUX = ['proxy_mode: manual', '100.64.0.0/10'];

describe('PcAdGuardInfo', () => {
  it.each([
    ['Windows', false, WINDOWS, LINUX],
    ['Linux', true, LINUX, WINDOWS],
  ])('tells the settings of %s only', (_, linux, shown, hidden) => {
    const text = show(linux);
    for (const name of shown) expect(text).toContain(name);
    for (const name of hidden) expect(text).not.toContain(name);
  });
});
