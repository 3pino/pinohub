<!-- What a change did to a file, as a short mark. -->
<script lang="ts">
  import type { FileAction } from '../../lib/sync';

  let { action }: { action: FileAction } = $props();

  const TEXT: Record<FileAction, string> = { added: '追加', changed: '変更', deleted: '削除', moved: '移動', unknown: '変更' };
</script>

<span class="tag {action}">{TEXT[action]}</span>

<style>
  .tag {
    flex: none;
    min-width: 40px;
    padding: 0 var(--space-3);
    border-radius: var(--radius-sm);
    background: var(--accent-soft);
    color: var(--accent);
    font-size: var(--fs-sm);
    font-weight: var(--fw-bold);
    text-align: center;
  }
  .added {
    background: color-mix(in oklch, var(--success) 14%, transparent);
    color: var(--success);
  }
  .deleted {
    background: color-mix(in oklch, var(--danger) 14%, transparent);
    color: var(--danger);
  }
  .moved {
    background: var(--surface-2);
    color: var(--text-muted);
  }
</style>
