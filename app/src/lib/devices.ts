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
}

export function devices(selfName: string, selfIp: string, selfDns: string, peers: Peer[]): Device[] {
  const self: Device[] = selfName || selfIp ? [{ name: selfName, ip: selfIp, dns: selfDns, online: true, path: '', self: true }] : [];
  return [...self, ...peers.map((p) => ({ name: p.name, ip: p.ip, dns: p.dns ?? '', online: p.online, path: p.path, self: false }))];
}

/** What the copy menu offers for a device: the name, the address and the full name (when it is known). */
export function copyChoices(d: Device): { label: string; text: string }[] {
  return [
    { label: '名前', text: d.name },
    { label: 'IP アドレス', text: d.ip },
    { label: '完全な名前', text: d.dns },
  ].filter((c) => c.text);
}

export const CONSOLE_URL = 'https://login.tailscale.com/admin/machines';
