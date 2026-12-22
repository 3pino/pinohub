import { describe, expect, it } from 'vitest';
import { copyButtonDescription } from './copyStatus';

describe('Pinohub Clip auto-send status', () => {
  it('only explains when the preference is enabled but Shizuku is unavailable', () => {
    expect(copyButtonDescription({ on: true, hasShizuku: false })).toBe('Shizuku が必要です');
    expect(copyButtonDescription({ on: true, hasShizuku: true })).toBeUndefined();
    expect(copyButtonDescription({ on: false, hasShizuku: false })).toBeUndefined();
    expect(copyButtonDescription({ on: false, hasShizuku: true })).toBeUndefined();
  });
});
