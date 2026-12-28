import { describe, expect, it } from 'vitest';
import { copyChoices, devices, screenPartner } from './devices';

describe('devices', () => {
  const peers = [{ name: 'pixei9', online: true, path: 'derp', ip: '100.90.0.173', dns: 'pixei9.t.ts.net' }];
  it('lists this device first, then the others', () => {
    const list = devices('main', '100.1.1.1', 'main.t.ts.net', peers);
    expect(list.map((d) => d.name)).toEqual(['main', 'pixei9']);
    expect(list[0]).toMatchObject({ self: true, online: true, dns: 'main.t.ts.net' });
    expect(list[1]).toMatchObject({ self: false, path: 'derp' });
  });
  it('shows each device by its name on the tailnet, not by what it calls itself', () => {
    const list = devices('main-host', '100.1.1.1', 'main.t.ts.net', [{ ...peers[0], name: 'LegTaby700-5', dns: 'legtaby700-5.t.ts.net' }]);
    expect(list.map((d) => d.name)).toEqual(['main', 'legtaby700-5']);
  });
  it('shows a device which Pinohub joined by the name it has without that', () => {
    const list = devices('main', '100.1.1.1', 'pinohub-main.t.ts.net', [{ ...peers[0], name: 'pinohub-pc', dns: '' }]);
    expect(list.map((d) => d.name)).toEqual(['main', 'pc']);
  });
  it('has no row for this device while it is unknown', () => {
    expect(devices('', '', '', peers).map((d) => d.name)).toEqual(['pixei9']);
    // An older answer has no full name
    expect(devices('', '', '', [{ name: 'a', online: true, path: '', ip: '1' } as never])[0].dns).toBe('');
  });
  it('knows what each device runs', () => {
    const list = devices('main', '100.1.1.1', 'main.t.ts.net', [
      { ...peers[0], os: 'android' },
      { name: 'old', online: false, path: '', ip: '100.1.1.2', dns: '' },
    ]);
    expect(list.map((d) => d.os)).toEqual(['', 'android', '']);
  });
  it('pairs a PC with an Android device on the cable and an Android device with the PC on it, never with itself', () => {
    const list = devices('main', '100.1.1.1', 'main.t.ts.net', [
      { ...peers[0], os: 'android' },
      { ...peers[0], name: 'tab', dns: '', ip: '100.90.0.5', os: 'android' },
      { ...peers[0], name: 'desk', dns: '', ip: '100.90.0.6', os: 'windows' },
      { ...peers[0], name: 'mac', dns: '', ip: '100.90.0.7', os: 'macos' },
      { ...peers[0], name: 'new', dns: '', ip: '100.90.0.8' },
      { ...peers[0], name: 'kde', dns: '', ip: '100.90.0.9', os: 'linux' },
    ]);
    const all = ['100.90.0.173', '100.90.0.5', '100.90.0.6', '100.90.0.7', '100.90.0.8', '100.90.0.9', '100.1.1.1'];
    // Only the devices of the kind that can be the other end, and that are on the cable
    expect(list.filter((d) => screenPartner(d, false, all)).map((d) => d.name)).toEqual(['pixei9', 'tab']);
    expect(list.filter((d) => screenPartner(d, true, all)).map((d) => d.name)).toEqual(['desk', 'kde']);
    expect(list.filter((d) => screenPartner(d, false, ['100.90.0.5'])).map((d) => d.name)).toEqual(['tab']);
    expect(list.filter((d) => screenPartner(d, true, ['100.90.0.6'])).map((d) => d.name)).toEqual(['desk']);
    // Nothing is on the cable (or nobody said who is): no device has the button
    expect(list.filter((d) => screenPartner(d, false, [])).length).toBe(0);
    expect(list.filter((d) => screenPartner(d, true, [])).length).toBe(0);
    // This device's own row has no OS, and would not be paired even with one
    expect(screenPartner({ ...list[0], os: 'android' }, false, all)).toBe(false);
  });
  it('offers what is known', () => {
    const [self] = devices('main', '100.1.1.1', 'main.t.ts.net', []);
    expect(copyChoices(self)).toEqual(['main', '100.1.1.1', 'main.t.ts.net']);
    expect(copyChoices({ ...self, dns: '' })).toEqual(['main', '100.1.1.1']);
    expect(copyChoices({ ...self, dns: 'main' })).toEqual(['main', '100.1.1.1']);
  });
});
