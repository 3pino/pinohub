import { describe, expect, it } from 'vitest';
import { errorText, isVpnProblem } from './errors';

describe('errorText', () => {
  it('reads the message of errors, strings and plugin rejections', () => {
    expect(errorText(new Error('a'))).toBe('a');
    expect(errorText('b')).toBe('b');
    expect(errorText({ message: 'c', code: 'x' })).toBe('c');
    expect(errorText({ code: 'x' })).toBe('{"code":"x"}');
  });
});

describe('isVpnProblem', () => {
  it('knows the VPN consent messages', () => {
    expect(isVpnProblem('VPN の許可が必要です')).toBe(true);
    expect(isVpnProblem('VPN の常時接続が AdGuard になっているため、起動できません')).toBe(true);
    expect(isVpnProblem('ポートは 1024〜65535')).toBe(false);
  });
});
