// The devices of the tailnet as the home screen lists them: this one first, then the others.
import type { Peer } from './native';

export interface Device {
  name: string;
  ip: string;
  /** The full name (`host.tail1234.ts.net`); empty if unknown. */
  dns: string;
  online: boolean;
  /** `direct`, `derp`, ...; empty for this device. */
  path: string;
  self: boolean;
  /** What the device runs, as Tailscale says it (`android`, `windows`, ...); empty if unknown. */
  os: string;
}

export function devices(selfName: string, selfIp: string, selfDns: string, peers: Peer[]): Device[] {
  const self: Device[] = selfName || selfIp ? [{ name: selfName, ip: selfIp, dns: selfDns, online: true, path: '', self: true, os: '' }] : [];
  return [...self, ...peers.map((p) => ({ name: p.name, ip: p.ip, dns: p.dns ?? '', online: p.online, path: p.path, self: false, os: p.os ?? '' }))];
}

/** What can be the other end of an extra screen: a PC has Android devices, an Android device has PCs. */
const PARTNER_OF_PC = ['android'];
const PARTNER_OF_ANDROID = ['windows'];

/** Whether the device is one this one makes an extra screen with (it gets the button for it). */
export function screenPartner(d: Device, onAndroid: boolean): boolean {
  return !d.self && (onAndroid ? PARTNER_OF_ANDROID : PARTNER_OF_PC).includes(d.os);
}

/** What the copy menu offers for a device: the texts themselves (the name, the address, the full name when it is known). */
export function copyChoices(d: Device): string[] {
  return [...new Set([d.name, d.ip, d.dns].filter(Boolean))];
}

export const CONSOLE_URL = 'https://login.tailscale.com/admin/machines';
