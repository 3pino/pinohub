import { describe as group, expect, it } from 'vitest';
import { formatSize, merge, partner, sharedFiles, toggle, when, type Clip, type ClipUser } from './clips';

const NOW = Date.UTC(2026, 11, 14, 12, 0, 0);
const users: ClipUser[] = [
  { login: 'bob@github', name: 'Bob' },
  { login: 'carol@github', name: 'Carol' },
];

function clip(over: Partial<Clip>): Clip {
  return {
    id: '01J0000000000000000000000A',
    from: 'alice@github',
    fromName: 'Alice',
    fromDevice: null,
    kind: 'text',
    mime: 'text/plain',
    name: '',
    size: 5,
    text: 'hello',
    at: NOW - 30_000,
    to: ['alice@github'],
    ...over,
  };
}

group('formatSize', () => {
  it('reads as people do', () => {
    expect(formatSize(0)).toBe('0 B');
    expect(formatSize(1023)).toBe('1023 B');
    expect(formatSize(1536)).toBe('1.5 KB');
    expect(formatSize(20 * 1024 * 1024)).toBe('20 MB');
    expect(formatSize(-1)).toBe('');
  });
});

group('partner', () => {
  it('names the other user, and nothing between my own devices', () => {
    expect(partner(clip({ from: 'bob@github', fromName: 'Bob' }), 'alice@github', users)).toBe('Bob');
    expect(partner(clip({ to: ['alice@github', 'bob@github', 'carol@github'] }), 'alice@github', users)).toBe('Bob・Carol');
    expect(partner(clip({}), 'alice@github', users)).toBe('');
    // A user the list does not know (left the server): the login name
    expect(partner(clip({ to: ['alice@github', 'dave@github'] }), 'alice@github', users)).toBe('dave@github');
  });
});

group('when', () => {
  it('minutes and hours, then the date', () => {
    expect(when(NOW - 5 * 60_000, NOW)).toBe('5 分前');
    expect(when(NOW - 3 * 3600_000, NOW)).toBe('3 時間前');
    expect(when(NOW - 3 * 86400_000, NOW)).toMatch(/^12\/1[01]$/);
  });
});

group('merge', () => {
  it('no duplicates, newest first', () => {
    const a = clip({ id: '01A' });
    const b = clip({ id: '01B' });
    const c = clip({ id: '01C' });
    expect(merge([c, b], [b, a]).map((x) => x.id)).toEqual(['01C', '01B', '01A']);
    // A refreshed copy replaces the old one
    expect(merge([b], [{ ...b, text: 'new' }])[0].text).toBe('new');
  });
});

group('the rest', () => {
  it('recipients toggle', () => {
    expect(toggle([], 'bob@github')).toEqual(['bob@github']);
    expect(toggle(['bob@github', 'carol@github'], 'bob@github')).toEqual(['carol@github']);
  });
});

group('sharedFiles', () => {
  it('one file by its name, several by their number', () => {
    expect(sharedFiles({ text: null, files: [{ name: '写真.jpg', mime: 'image/jpeg', size: 1536 }] })).toBe('写真.jpg');
    expect(
      sharedFiles({
        text: 'https://example.com',
        files: [
          { name: 'a', mime: '', size: 1024 },
          { name: 'b', mime: '', size: 1024 },
        ],
      }),
    ).toBe('ファイル 2 個');
  });
});
