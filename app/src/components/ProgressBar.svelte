<script lang="ts">
  // A bar from 0 to 100 percent, with the text it stands for (read out by screen readers).
  let { percent, label }: { percent: number; label: string } = $props();

  const value = $derived(Math.max(0, Math.min(100, Math.round(percent))));
</script>

<div class="progress" role="progressbar" aria-label={label} aria-valuemin="0" aria-valuemax="100" aria-valuenow={value}>
  <div class="fill" style:width="{value}%"></div>
</div>

<style>
  .progress {
    height: 6px;
    border-radius: 3px;
    background: var(--border);
    overflow: hidden;
  }
  .fill {
    height: 100%;
    background: var(--accent);
    transition: width 0.2s ease-out;
  }
</style>
