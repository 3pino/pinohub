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

/** As the conditions of an exclude list write them; this device's is among them. */
export function tailnetNames(selfDns: string, peers: Peer[]): string[] {
  return [selfDns, ...peers.map((p) => p.dns ?? '')].map((dns) => plainName(dns.split('.')[0])).filter(Boolean);
}

/**
 * Without the `pinohub-` which Pinohub joins the tailnet under: the same name as while the OS's Tailscale carries
 * the device.
 */
export const plainName = (name: string): string => name.replace(/^pinohub-(?=.)/i, '');

export function shortName(dns: string, host: string): string {
  return plainName(dns.split('.')[0] || host);
}

const PARTNER_OF_PC = ['android'];
// A Linux PC that cannot (not KDE) offers no line to the device, so it is never among the devices on the cable
const PARTNER_OF_ANDROID = ['windows', 'linux'];

/** [joined]: the addresses of the devices on the cable. */
export function screenPartner(d: Device, onAndroid: boolean, joined: string[]): boolean {
  return !d.self && (onAndroid ? PARTNER_OF_ANDROID : PARTNER_OF_PC).includes(d.os) && joined.includes(d.ip);
}

export function copyChoices(d: Device): string[] {
  return [...new Set([d.name, d.ip, d.dns].filter(Boolean))];
}

export const CONSOLE_URL = 'https://login.tailscale.com/admin/machines';
