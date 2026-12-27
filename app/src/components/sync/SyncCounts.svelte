<!-- How many files an entry of the history added, changed, deleted and moved. -->
<script lang="ts">
  import type { ChangeCounts } from '../../lib/sync';

  let { counts }: { counts: ChangeCounts } = $props();
</script>

{#if counts.added > 0}<span class="added">追加 {counts.added}</span>{/if}
{#if counts.changed > 0}<span class="changed">変更 {counts.changed}</span>{/if}
{#if counts.deleted > 0}<span class="deleted">削除 {counts.deleted}</span>{/if}
{#if counts.moved > 0}<span>移動 {counts.moved}</span>{/if}

<style>
  .added {
    color: var(--success);
  }
  .changed {
    color: var(--accent);
  }
  .deleted {
    color: var(--danger);
  }
</style>
