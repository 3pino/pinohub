import { describe, expect, it } from 'vitest';
import { isSvgUrl, SVG_MIN_EDGE, targetSize } from './clipImage';

describe('targetSize', () => {
  it('keeps a bitmap at its own size', () => {
    expect(targetSize(800, 600, false)).toEqual({ width: 800, height: 600 });
  });

  it('enlarges a small SVG to the minimum long edge, in proportion', () => {
    expect(targetSize(24, 12, true)).toEqual({ width: SVG_MIN_EDGE, height: SVG_MIN_EDGE / 2 });
  });

  it('does not shrink a large SVG', () => {
    expect(targetSize(2000, 1000, true)).toEqual({ width: 2000, height: 1000 });
  });

  it('draws an SVG with no size of its own as a square', () => {
    expect(targetSize(0, 0, true)).toEqual({ width: SVG_MIN_EDGE, height: SVG_MIN_EDGE });
  });

  it('keeps a huge image in proportion within the canvas limit', () => {
    expect(targetSize(32768, 16384, false)).toEqual({ width: 16384, height: 8192 });
  });
});

describe('isSvgUrl', () => {
  it('tells an SVG address from the others', () => {
    expect(isSvgUrl('data:image/svg+xml;base64,AAAA')).toBe(true);
    expect(isSvgUrl('data:image/png;base64,AAAA')).toBe(false);
  });
});
