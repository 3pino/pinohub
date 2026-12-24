// Compares cli-path-harness.exe output against expected results.
//   node scripts/nsis/check-cli-path-results.mjs <cli-path-results.txt>
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

export const EXPECTED = [
  'started|1',
  'find|A;B;C|B|1',
  'find|A;B;C|BC|0',
  'find|A;BC|B|0',
  'find|B|B|1',
  'find|A;B|A|1',
  'find|A;B|C|0',
  'find||X|0',
  'remove|A;B;C|B|[A;C]',
  'remove|B|B|[]',
  'remove|A;B|A|[B]',
  'remove|A;B|B|[A]',
  'remove|A;E;B;E|E|[A;B;E]',
  'remove|E;E|E|[E]',
  'remove|ABC|B|[ABC]',
  'remove|A;BC;D|B|[A;BC;D]',
  'remove|A;B|C|[A;B]',
  'remove|E;A;E|E|[A;E]',
];

const CONCAT_LENGTH = 10240;

function valueOf(lines, prefix) {
  const line = lines.find((l) => l.startsWith(`${prefix}|`));
  return line === undefined ? undefined : line.slice(prefix.length + 1);
}

export function check(text) {
  const lines = text.split(/\r?\n/).filter((l) => l.length > 0);
  const failures = [];
  for (const expected of EXPECTED) {
    if (!lines.includes(expected)) {
      failures.push(`missing expected line: ${expected}`);
    }
  }

  const limit = Number(valueOf(lines, 'limit'));
  if (!Number.isInteger(limit) || limit < 512) {
    failures.push(`invalid limit line: ${valueOf(lines, 'limit')}`);
    return failures;
  }
  const pathMax = limit - 200;
  if (valueOf(lines, 'pathmax') !== String(pathMax)) {
    failures.push(`pathmax is not ${pathMax}: ${valueOf(lines, 'pathmax')}`);
  }

  const concat = Number(valueOf(lines, 'concat'));
  const expectedConcat = Math.min(CONCAT_LENGTH, limit - 1);
  if (concat !== expectedConcat) {
    failures.push(`concat length is not ${expectedConcat}: ${valueOf(lines, 'concat')}`);
  }

  for (const n of [100, pathMax, pathMax + 1, limit - 1]) {
    const want = n <= pathMax ? 1 : 0;
    const line = `guard|${n}|${want}`;
    if (!lines.includes(line)) {
      failures.push(`unexpected guard result (length ${n}, expected ${want})`);
    }
  }
  return failures;
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const file = process.argv[2];
  if (!file) {
    console.error('usage: node check-cli-path-results.mjs <cli-path-results.txt>');
    process.exit(2);
  }
  const text = readFileSync(file, 'utf8');
  const failures = check(text);
  if (failures.length > 0) {
    for (const f of failures) console.error(f);
    process.exit(1);
  }
  const limit = valueOf(text.split(/\r?\n/), 'limit');
  console.log(`cli-path harness: NSIS_MAX_STRLEN=${limit}, all checks passed`);
}
