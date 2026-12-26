<!-- The files a change is about: asked for when opened, listed in steps. -->
<script lang="ts">
  import Button from '@3pino/ui-kit-web/Button.svelte';
  import Loader from '@3pino/ui-kit-web/Loader.svelte';
  import { errorText } from '../../lib/errors';
  import type { AffectedFile } from '../../lib/sync';

  let { load }: { load: () => Promise<AffectedFile[]> } = $props();

  // Few at first: the list is inside a card or a dialog, which grows with it
  const STEP = 50;
  let shown = $state(STEP);
  let files = $state<AffectedFile[] | null>(null);
  let error = $state<string | null>(null);
  let asked = false;

  async function toggled(event: Event) {
    if (!(event.currentTarget as HTMLDetailsElement).open || asked) return;
    asked = true;
    error = null;
    try {
      files = await load();
    } catch (e) {
      // Asked again when it is opened again
      asked = false;
      error = errorText(e);
    }
  }
</script>

<details ontoggle={toggled}>
  <summary>対象のファイル</summary>
  {#if error}
    <p class="error-text selectable">{error}</p>
  {:else if !files}
    <Loader />
  {:else}
    <ul>
      {#each files.slice(0, shown) as file (file.path)}
        <li>
          <span class="path selectable">{file.path}</span>
          {#if file.deleted}<span class="mark">削除</span>{/if}
        </li>
      {/each}
    </ul>
    {#if files.length > shown}
      <Button variant="ghost" onclick={() => (shown += STEP)}>続きを表示</Button>
    {/if}
  {/if}
</details>

<style>
  details {
    font-size: var(--fs-sm);
  }
  summary {
    color: var(--text-muted);
    cursor: pointer;
    padding: var(--space-2) 0;
  }
  ul {
    margin: 0;
    padding: 0;
    list-style: none;
  }
  li {
    display: flex;
    justify-content: space-between;
    gap: var(--space-4);
    padding: var(--space-1) 0;
  }
  .path {
    min-width: 0;
    overflow-wrap: anywhere;
  }
  .mark {
    flex: none;
    color: var(--danger);
  }
</style>
