import { describe, expect, it } from 'vitest';
import { errorText } from './errors';

describe('errorText', () => {
  it('reads the message of errors, strings and plugin rejections', () => {
    expect(errorText(new Error('a'))).toBe('a');
    expect(errorText('b')).toBe('b');
    expect(errorText({ message: 'c', code: 'x' })).toBe('c');
    expect(errorText({ code: 'x' })).toBe('{"code":"x"}');
  });
});
