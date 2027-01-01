import { dirname } from 'node:path';
import { fileURLToPath } from 'node:url';
import { describe, expect, it } from 'vitest';
import { nativeTooltips } from '@3pino/ui-kit-web/testing/titleScan';

const SRC = dirname(fileURLToPath(import.meta.url));

// ツールチップは @3pino/ui-kit-web のもの（`{@attach tooltip(…)}`）を使い、OS のもの（title）は使わない
describe('title 属性を使わない', () => {
  it('src に無い', () => {
    expect(nativeTooltips(SRC)).toEqual([]);
  });
});
