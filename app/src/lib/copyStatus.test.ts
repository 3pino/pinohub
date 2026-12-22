import { describe, expect, it } from 'vitest';
import {
  canResumeCopyWatch,
  copyButtonDescription,
  copyButtonNeedsPoll,
  needsCopyGrantConfirm,
} from './copyStatus';
import type { CopyButtonStatus } from './native';

const status = (overrides: Partial<CopyButtonStatus>): CopyButtonStatus => ({
  on: true,
  state: 'running',
  hasReadLogs: true,
  hasOverlay: true,
  cooldownMs: 0,
  ...overrides,
});

describe('copyStatus', () => {
  it('describes each watch state without forbidden wording', () => {
    const states: CopyButtonStatus[] = [
      status({ on: false, state: 'off', hasReadLogs: false, hasOverlay: false }),
      status({ on: false, state: 'no_permission', hasReadLogs: false }),
      status({ state: 'needs_open' }),
      status({ state: 'starting' }),
      status({ state: 'running' }),
      status({ state: 'denied', cooldownMs: 12_300 }),
      status({ state: 'denied', cooldownMs: 0 }),
      status({ state: 'stopped' }),
    ];
    for (const s of states) {
      const text = copyButtonDescription(s);
      expect(text.length).toBeGreaterThan(0);
      expect(text).not.toContain('だけ');
    }
    expect(copyButtonDescription(status({ state: 'denied', cooldownMs: 12_300 }))).toContain('13 秒');
  });

  it('allows resuming only when enabled and not in cooldown', () => {
    expect(canResumeCopyWatch(status({ on: false, state: 'needs_open' }))).toBe(false);
    expect(canResumeCopyWatch(status({ state: 'running' }))).toBe(false);
    expect(canResumeCopyWatch(status({ state: 'starting' }))).toBe(false);
    expect(canResumeCopyWatch(status({ state: 'needs_open' }))).toBe(true);
    expect(canResumeCopyWatch(status({ state: 'stopped' }))).toBe(true);
    expect(canResumeCopyWatch(status({ state: 'denied', cooldownMs: 5_000 }))).toBe(false);
    expect(canResumeCopyWatch(status({ state: 'denied', cooldownMs: 0 }))).toBe(true);
  });

  it('asks for confirmation only when turning on without READ_LOGS', () => {
    expect(needsCopyGrantConfirm(status({ on: false, state: 'off', hasReadLogs: false }), true)).toBe(true);
    expect(needsCopyGrantConfirm(status({ on: false, state: 'off', hasReadLogs: true }), true)).toBe(false);
    expect(needsCopyGrantConfirm(status({ on: false, state: 'off', hasReadLogs: false }), false)).toBe(false);
  });

  it('polls only while starting or waiting out the denial cooldown', () => {
    expect(copyButtonNeedsPoll(status({ state: 'starting' }))).toBe(true);
    expect(copyButtonNeedsPoll(status({ state: 'denied', cooldownMs: 1_000 }))).toBe(true);
    expect(copyButtonNeedsPoll(status({ state: 'denied', cooldownMs: 0 }))).toBe(false);
    expect(copyButtonNeedsPoll(status({ state: 'running' }))).toBe(false);
    expect(copyButtonNeedsPoll(status({ state: 'needs_open' }))).toBe(false);
    expect(copyButtonNeedsPoll(status({ state: 'stopped' }))).toBe(false);
  });
});
