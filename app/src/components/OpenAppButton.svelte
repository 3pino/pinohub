<script lang="ts">
  import ExternalLink from '@lucide/svelte/icons/external-link';
  import Button from '@3pino/ui-kit-web/Button.svelte';

  // 「開く」 with the app's own launcher icon, so the button says which app it opens.
  let {
    icon,
    name,
    onclick,
    disabled = false,
  }: { icon: string | null | undefined; name: string; onclick: () => void; disabled?: boolean } = $props();
</script>

<Button label={`${name} を開く`} {disabled} {onclick}>
  {#if icon}
    <img class="open-app-icon" src={`data:image/png;base64,${icon}`} alt="" width="18" height="18" />
  {:else}
    <ExternalLink size={15} />
  {/if}開く
</Button>

<style>
  .open-app-icon {
    width: 18px;
    height: 18px;
    border-radius: 22%;
    display: block;
  }
</style>
