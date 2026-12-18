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
  const key = (d: Device) => d.name + d.ip;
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
  <ul class="devices">
    {#each devices as d (key(d))}
      <li class="device" class:muted={!d.online}>
        <div class="device-info selectable">
          <div class="device-name">{d.name || d.ip}</div>
          <div class="device-sub">
            <span class="mono">{d.ip}</span>
            <span class="muted">{d.self ? 'このデバイス' : d.path}</span>
          </div>
        </div>
        <div class="device-copy">
          <IconButton label={`${d.name || d.ip} をコピー`} icon={Copy} active={menuFor === key(d)} onclick={() => (menuFor = menuFor === key(d) ? null : key(d))} />
          {#if menuFor === key(d)}
            <Menu label="コピー" class="device-menu" onclose={() => (menuFor = null)}>
              {#each copyChoices(d) as c (c.label)}
                <MenuItem onclick={() => copy(c.text)}>{c.label}</MenuItem>
              {/each}
            </Menu>
          {/if}
        </div>
      </li>
    {/each}
  </ul>
{/if}

<style>
  .devices {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: var(--space-4);
  }
  .device {
    display: flex;
    align-items: center;
    gap: var(--space-4);
  }
  .device-info {
    flex: 1;
    min-width: 0;
  }
  .device-name {
    font-size: var(--fs-lg);
    overflow-wrap: anywhere;
  }
  .device-sub {
    display: flex;
    flex-wrap: wrap;
    gap: var(--space-1) var(--space-4);
    font-size: var(--fs-base);
  }
  .mono {
    font-family: var(--font-mono, monospace);
  }
  .device-copy {
    position: relative;
    flex: none;
  }
  .device-copy :global(.device-menu) {
    position: absolute;
    top: calc(100% + 6px);
    right: 0;
  }
</style>
