// node --test scripts/works-apps.test.mjs
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { fetchText } from './works-apps.mjs';

/** Replaces fetch with answers in order (a number is a status, an Error is thrown) and counts the calls. */
function answers(t, list) {
  const calls = { n: 0 };
  t.mock.method(globalThis, 'fetch', async () => {
    const answer = list[Math.min(calls.n++, list.length - 1)];
    if (answer instanceof Error) throw answer;
    return { ok: answer === 200, status: answer, text: async () => 'body' };
  });
  t.mock.method(console, 'error', () => {});
  return calls;
}

test('a server error, 429 and a network error are tried again', async (t) => {
  const calls = answers(t, [503, 429, new TypeError('fetch failed'), 200]);
  assert.equal(await fetchText('u', [0, 0, 0]), 'body');
  assert.equal(calls.n, 4);
});

test('a wrong address fails at once', async (t) => {
  const calls = answers(t, [404]);
  await assert.rejects(fetchText('u', [0, 0, 0]), /u: 404/);
  assert.equal(calls.n, 1);
});

test('a lasting server error fails after the last wait', async (t) => {
  const calls = answers(t, [503]);
  await assert.rejects(fetchText('u', [0, 0]), /u: 503/);
  assert.equal(calls.n, 3);
});
