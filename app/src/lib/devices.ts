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
  const self: Device[] = selfName || selfIp ? [{ name: shortName(selfDns, selfName), ip: selfIp, dns: selfDns, online: true, path: '', self: true, os: '' }] : [];
  return [...self, ...peers.map((p) => ({ name: shortName(p.dns ?? '', p.name), ip: p.ip, dns: p.dns ?? '', online: p.online, path: p.path, self: false, os: p.os ?? '' }))];
}

/** The names of the tailnet's devices, this one's among them, as the conditions of an exclude list write them. */
export function tailnetNames(selfDns: string, peers: Peer[]): string[] {
  return [selfDns, ...peers.map((p) => p.dns ?? '')].map((dns) => plainName(dns.split('.')[0])).filter(Boolean);
}

/**
 * Without the `pinohub-` which Pinohub joins the tailnet under: the same name as while the OS's Tailscale carries
 * the device.
 */
export const plainName = (name: string): string => name.replace(/^pinohub-(?=.)/i, '');

/** The name a device is shown by: its name on the tailnet (the MagicDNS short name); the host's while it has none. */
export function shortName(dns: string, host: string): string {
  return plainName(dns.split('.')[0] || host);
}

/** What can be the other end of an extra screen: a PC has Android devices, an Android device has PCs. */
const PARTNER_OF_PC = ['android'];
// A Linux PC that cannot (not KDE) offers no line to the device, so it is never among the devices on the cable
const PARTNER_OF_ANDROID = ['windows', 'linux'];

/**
 * Whether the device is one this one makes an extra screen with (it gets the button for it): another device, of the
 * kind that can be the other end, that is on the cable now. [joined] is the addresses of the devices on the cable.
 */
export function screenPartner(d: Device, onAndroid: boolean, joined: string[]): boolean {
  return !d.self && (onAndroid ? PARTNER_OF_ANDROID : PARTNER_OF_PC).includes(d.os) && joined.includes(d.ip);
}

/** What the copy menu offers for a device: the texts themselves (the name, the address, the full name when it is known). */
export function copyChoices(d: Device): string[] {
  return [...new Set([d.name, d.ip, d.dns].filter(Boolean))];
}

export const CONSOLE_URL = 'https://login.tailscale.com/admin/machines';
