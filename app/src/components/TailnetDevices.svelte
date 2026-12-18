<script lang="ts">
  import Copy from '@lucide/svelte/icons/copy';
  import Pencil from '@lucide/svelte/icons/pencil';
  import IconButton from '@3pino/ui-kit-web/IconButton.svelte';
  import Menu from '@3pino/ui-kit-web/Menu.svelte';
  import MenuItem from '@3pino/ui-kit-web/MenuItem.svelte';
  import SettingRow from '@3pino/ui-kit-web/SettingRow.svelte';
  import { copyChoices, CONSOLE_URL, type Device } from '../lib/devices';
  import { copyText } from '../lib/copyText';
  import { errorText } from '../lib/errors';
  import { openExternal } from '../lib/open';
  import { ui } from '../lib/ui.svelte';

  // The devices of the tailnet, this one first, all shown. Each has a copy menu. The pencil opens Tailscale's
  // admin console (asks first: it leaves the app); not offered with another control server.
  let { devices, console: consoleLink = true }: { devices: Device[]; console?: boolean } = $props();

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
  <table class="devices selectable">
    <tbody>
      {#each devices as d (key(d))}
        <tr class:muted={!d.online}>
          <td class="name" class:self={d.self}>{d.name || d.ip}</td>
          <td class="mono address">{d.ip}</td>
          <td class="path muted">{d.path}</td>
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
{/if}

<style>
  /* One table: name, address, path and the copy button line up from row to row */
  .devices {
    width: 100%;
    border-collapse: collapse;
    font-size: var(--fs-body);
  }
  .devices td {
    padding: var(--space-1) var(--space-5) var(--space-1) 0;
    vertical-align: middle;
  }
  .name {
    width: 100%;
    overflow-wrap: anywhere;
  }
  .name.self {
    font-weight: var(--fw-bold, 700);
  }
  .mono {
    font-family: var(--font-mono, monospace);
  }
  .address {
    min-width: 12ch;
    overflow-wrap: anywhere;
  }
  .path {
    font-size: var(--fs-base);
  }
  .copy-text {
    overflow-wrap: anywhere;
  }
  .devices td.copy {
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
    max-width: min(26rem, calc(100vw - 32px));
  }
</style>
