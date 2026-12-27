<script lang="ts">
  import { onMount } from 'svelte';
  import Copy from '@lucide/svelte/icons/copy';
  import MonitorSmartphone from '@lucide/svelte/icons/monitor-smartphone';
  import Pencil from '@lucide/svelte/icons/pencil';
  import IconButton from '@3pino/ui-kit-web/IconButton.svelte';
  import Menu from '@3pino/ui-kit-web/Menu.svelte';
  import MenuItem from '@3pino/ui-kit-web/MenuItem.svelte';
  import SettingRow from '@3pino/ui-kit-web/SettingRow.svelte';
  import { copyChoices, CONSOLE_URL, screenPartner, type Device } from '../lib/devices';
  import { copyText } from '../lib/copyText';
  import { errorText } from '../lib/errors';
  import { isAndroid, native } from '../lib/native';
  import { openExternal } from '../lib/open';
  import { ui } from '../lib/ui.svelte';

  // The devices of the tailnet, this one first, all shown. Each has a copy menu. The pencil opens Tailscale's
  // admin console (asks first: it leaves the app); not offered with another control server. The device that is on
  // the USB cable (a PC: an Android device; an Android device: a PC) has a button for an extra screen left of copy.
  // A PC that cannot have an extra screen says so under the list while an Android device is on its cable.
  let { devices, console: consoleLink = true }: { devices: Device[]; console?: boolean } = $props();

  // Whether this one can do it, and the addresses of the devices on the cable; looked at now and then
  let screenSupported = $state(false);
  let onCable = $state<string[]>([]);
  let cabled = $state(false);
  onMount(() => {
    const look = () =>
      native
        .displayStatus()
        .then((s) => {
          screenSupported = s.supported;
          onCable = s.joined ?? [];
          cabled = s.cabled ?? false;
        })
        .catch(() => {});
    void look();
    const timer = setInterval(() => void look(), 2000);
    return () => clearInterval(timer);
  });

  let menuFor = $state<string | null>(null);
  const key = (d: Device) => JSON.stringify([d.self, d.ip, d.dns, d.name]);
  const online = $derived(devices.filter((d) => d.online).length);

  async function copy(text: string) {
    menuFor = null;
    try {
      await copyText(text);
      ui.toast('コピーしました');
    } catch (e) {
      ui.toast(errorText(e), 'error');
    }
  }

  async function openConsole() {
    const ok = await ui.confirm({
      title: 'Tailscale を開きますか？',
      body: '外部サイトに移動します。',
      okLabel: 'OK',
    });
    if (ok) await openExternal(CONSOLE_URL);
  }
</script>

{#if devices.length > 0}
  <SettingRow name="デバイス" description={`オンライン ${online} / ${devices.length}`}>
    {#snippet control()}
      {#if consoleLink}
        <IconButton label="Tailscale を開く" icon={Pencil} onclick={openConsole} />
      {/if}
    {/snippet}
  </SettingRow>
  <div class="device-list">
    <table class="devices selectable">
      <tbody>
        {#each devices as d (key(d))}
          <tr class:muted={!d.online}>
            <td class="name" class:self={d.self}><span>{d.name || d.ip}</span></td>
            <td class="mono address"><span title={d.ip || undefined}>{d.ip}</span></td>
            <td class="path muted">{d.path}</td>
            <td class="screen">
              {#if screenSupported && screenPartner(d, isAndroid, onCable)}
                <IconButton label={`${d.name || d.ip} を拡張画面にする`} icon={MonitorSmartphone} onclick={() => (ui.displayDialog = true)} />
              {/if}
            </td>
            <td class="copy">
              <div class="device-copy">
                <IconButton label={`${d.name || d.ip} をコピー`} icon={Copy} aria-haspopup="menu" aria-expanded={menuFor === key(d)} active={menuFor === key(d)} onclick={() => (menuFor = menuFor === key(d) ? null : key(d))} />
                {#if menuFor === key(d)}
                  <Menu label="コピー" class="device-menu" onclose={() => (menuFor = null)}>
                    {#each copyChoices(d) as text (text)}
                      <MenuItem onclick={() => copy(text)}><span class="mono copy-text">{text}</span></MenuItem>
                    {/each}
                  </Menu>
                {/if}
              </div>
            </td>
          </tr>
        {/each}
      </tbody>
    </table>
  </div>
  {#if cabled}
    <SettingRow name="拡張画面" description="未対応" icon={MonitorSmartphone} />
  {/if}
{/if}

<style>
  .device-list {
    container-type: inline-size;
  }
  .devices {
    width: 100%;
    border-collapse: collapse;
    font-size: var(--fs-body);
  }
  .devices td {
    padding: var(--space-1) var(--space-3) var(--space-1) 0;
    vertical-align: middle;
  }
  .name span,
  .address span {
    display: block;
    width: max-content;
  }
  .name span {
    max-width: min(18ch, 28cqw);
    overflow-wrap: anywhere;
  }
  .name.self {
    font-weight: var(--fw-bold, 700);
  }
  .mono {
    font-family: var(--font-mono, monospace);
  }
  .address span {
    /* Leave room for the name and controls. The copy menu always shows the full address. */
    max-width: max(15ch, calc(72cqw - 64px));
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .path {
    width: 100%;
    overflow-wrap: anywhere;
    font-size: var(--fs-base);
  }
  .copy-text {
    overflow-wrap: anywhere;
  }
  .devices td.copy,
  .devices td.screen {
    padding-right: 0;
    width: 1%;
  }
  .device-copy {
    position: relative;
  }
  .device-copy :global(.device-menu) {
    position: absolute;
    top: calc(100% + 6px);
    right: 0;
    width: max-content;
    max-width: min(26rem, 100cqw);
  }
</style>
