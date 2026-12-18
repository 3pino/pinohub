import { describe, expect, it } from 'vitest';
import { copyChoices, devices } from './devices';

describe('devices', () => {
  const peers = [{ name: 'pixei9', online: true, path: 'derp', ip: '100.90.0.173', dns: 'pixei9.t.ts.net' }];
  it('lists this device first, then the others', () => {
    const list = devices('main', '100.1.1.1', 'main.t.ts.net', peers);
    expect(list.map((d) => d.name)).toEqual(['main', 'pixei9']);
    expect(list[0]).toMatchObject({ self: true, online: true, dns: 'main.t.ts.net' });
    expect(list[1]).toMatchObject({ self: false, path: 'derp' });
  });
  it('has no row for this device while it is unknown', () => {
    expect(devices('', '', '', peers).map((d) => d.name)).toEqual(['pixei9']);
    // An older answer has no full name
    expect(devices('', '', '', [{ name: 'a', online: true, path: '', ip: '1' } as never])[0].dns).toBe('');
  });
  it('offers what is known', () => {
    const [self] = devices('main', '100.1.1.1', 'main.t.ts.net', []);
    expect(copyChoices(self)).toEqual(['main', '100.1.1.1', 'main.t.ts.net']);
    expect(copyChoices({ ...self, dns: '' })).toEqual(['main', '100.1.1.1']);
    expect(copyChoices({ ...self, dns: 'main' })).toEqual(['main', '100.1.1.1']);
  });
});
