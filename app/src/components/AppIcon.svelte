<script lang="ts">
  import Package from '@lucide/svelte/icons/package';
  import type { WorksLogo } from '../lib/apps';

  // A 3pino Works app which is not installed is drawn as works' make-app-icons draws its icon: line art on a rounded
  // square in the app's hue.
  let { icon, logo = null }: { icon: string | null | undefined; logo?: WorksLogo | null } = $props();
</script>

{#if icon}
  <img class="app-icon" src={`data:image/png;base64,${icon}`} alt="" width="36" height="36" aria-hidden="true" />
{:else if logo}
  <svg class="app-icon" viewBox="0 0 1024 1024" width="36" height="36" aria-hidden="true">
    <rect width="1024" height="1024" rx="224" fill={`oklch(0.21 0.015 ${logo.hue})`} />
    <g
      transform="translate(192 192) scale(26.6667)"
      fill="none"
      stroke={`oklch(0.74 0.13 ${logo.hue})`}
      stroke-width="2"
      stroke-linecap="round"
      stroke-linejoin="round"
    >
      {@html logo.art}
    </g>
  </svg>
{:else}
  <span class="app-icon app-icon-none" aria-hidden="true"><Package size={22} /></span>
{/if}

<style>
  .app-icon {
    flex: none;
    width: 36px;
    height: 36px;
    display: block;
  }
  .app-icon-none {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    border-radius: 22%;
    color: var(--text-muted);
    background: var(--surface-2, var(--bg));
  }
</style>
