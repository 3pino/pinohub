<script lang="ts">
  import Package from '@lucide/svelte/icons/package';

  // An app's launcher icon (PNG, base64), or a package glyph when it is not installed.
  let { icon }: { icon: string | null | undefined } = $props();
</script>

<span class="app-icon" aria-hidden="true">
  {#if icon}
    <img src={`data:image/png;base64,${icon}`} alt="" width="36" height="36" />
  {:else}
    <Package size={22} />
  {/if}
</span>

<style>
  .app-icon {
    flex: none;
    width: 36px;
    height: 36px;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    border-radius: 22%;
    overflow: hidden;
    color: var(--text-muted);
    background: var(--surface-2, var(--bg));
  }
  .app-icon img {
    width: 100%;
    height: 100%;
    display: block;
  }
</style>
