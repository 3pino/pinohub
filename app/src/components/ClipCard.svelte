<script lang="ts">
  import Copy from '@lucide/svelte/icons/copy';
  import Download from '@lucide/svelte/icons/download';
  import Eye from '@lucide/svelte/icons/eye';
  import FileIcon from '@lucide/svelte/icons/file';
  import Film from '@lucide/svelte/icons/film';
  import TextIcon from '@lucide/svelte/icons/text';
  import Button from '@3pino/ui-kit-web/Button.svelte';
  import Icon from '@3pino/ui-kit-web/Icon.svelte';
  import IconButton from '@3pino/ui-kit-web/IconButton.svelte';
  import Loader from '@3pino/ui-kit-web/Loader.svelte';
  import PdfThumb from '@3pino/viewer-kit-web/viewers/PdfThumb.svelte';
  import VideoThumb from '@3pino/viewer-kit-web/viewers/VideoThumb.svelte';
  import { when, type Clip } from '../lib/clips';

  // One clip of the history: what is in it, and one line with when (and who, for another user's) and the buttons.
  // A text shows its first lines; an image, a video and a PDF are drawn small with their name on them, and open
  // large; anything else is its name.
  let {
    clip,
    who = '',
    preview,
    pending,
    media,
    busy = false,
    showing = false,
    canCopy,
    onopen,
    onshow,
    onbroken,
    oncopy,
    onsave,
  }: {
    clip: Clip;
    /** The other user this went to or came from; empty between my own devices. */
    who?: string;
    /** An image's picture (a `data:` address), once read. */
    preview?: string;
    /** An image without its picture: being read, or too large to read by itself (its 「表示」 button does). */
    pending?: 'loading' | 'large';
    /** A video or a PDF whose content can be read a part at a time. */
    media?: { kind: 'video' | 'pdf'; url: string };
    /** A button of this clip is working. */
    busy?: boolean;
    /** The picture is being read on 「表示」. */
    showing?: boolean;
    canCopy: boolean;
    /** The picture was pressed: show it large. */
    onopen: () => void;
    onshow: () => void;
    /** The picture cannot be drawn. */
    onbroken: () => void;
    oncopy: () => void;
    onsave: () => void;
  } = $props();

  /** A long text is opened here. */
  let open = $state(false);
  /** The closed text does not show all of it. */
  let more = $state(false);

  const text = $derived(clip.kind === 'text' ? (clip.text ?? '').replace(/^(\s*\n)+/, '').trimEnd() : '');

  /** Follows whether the closed text is cut off (it changes with the window's width). */
  function watchCut(node: HTMLElement) {
    const check = () => {
      if (!open) more = node.scrollHeight > node.clientHeight + 1;
    };
    check();
    if (typeof ResizeObserver === 'undefined') return;
    const observer = new ResizeObserver(check);
    observer.observe(node);
    return { destroy: () => observer.disconnect() };
  }
</script>

<article class="card clip">
  {#if text}
    <p class="text" class:closed={!open} use:watchCut>{text}</p>
    {#if open || more}
      <button type="button" class="more" aria-expanded={open} onclick={() => (open = !open)}>{open ? '閉じる' : '続きを読む'}</button>
    {/if}
  {:else if preview}
    <button type="button" class="picture" onclick={onopen}>
      <img src={preview} alt={clip.name || '画像'} onerror={onbroken} />
      {#if clip.name}<span class="name" title={clip.name} aria-hidden="true">{clip.name}</span>{/if}
    </button>
  {:else if pending}
    <div class="picture box">
      {#if pending === 'large'}
        <Button icon={Eye} busy={showing} onclick={onshow}>表示</Button>
      {:else}
        <Loader />
      {/if}
      {#if clip.name}<span class="name" title={clip.name}>{clip.name}</span>{/if}
    </div>
  {:else if media}
    <button type="button" class="picture box" aria-label={clip.name || (media.kind === 'pdf' ? 'PDF' : '動画')} onclick={onopen}>
      {#if media.kind === 'pdf'}
        <PdfThumb url={media.url} key={clip.id} />
      {:else}
        <!-- remote: only the start of the video is read -->
        <VideoThumb url={media.url} key={clip.id} size={clip.size} remote fallback={videoIcon} />
      {/if}
      {#if clip.name}<span class="name" title={clip.name}>{clip.name}</span>{/if}
    </button>
  {:else}
    <div class="file">
      <Icon icon={clip.kind === 'text' ? TextIcon : FileIcon} size={18} />
      <span>{clip.kind === 'text' ? 'テキスト' : clip.name || 'ファイル'}</span>
    </div>
  {/if}
  <div class="foot">
    <span class="line">{[who, when(clip.at)].filter(Boolean).join('・')}</span>
    <div class="actions">
      {#if busy}
        <Loader label="処理中" />
      {:else}
        {#if canCopy}<IconButton label="コピー" icon={Copy} onclick={oncopy} />{/if}
        <IconButton label="保存" icon={Download} onclick={onsave} />
      {/if}
    </div>
  </div>
</article>

{#snippet videoIcon()}<Film size={32} />{/snippet}

<style>
  .clip {
    gap: var(--space-2);
    padding-bottom: var(--space-2);
  }
  .text {
    margin: 0;
    font-size: var(--fs-base);
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }
  .closed {
    display: -webkit-box;
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 5;
    line-clamp: 5;
    overflow: hidden;
  }
  .more {
    align-self: flex-start;
    padding: var(--space-2) 0;
    border: none;
    background: none;
    color: var(--accent);
    font-size: var(--fs-sm);
    font-weight: var(--fw-semibold);
  }
  /* As large as the picture, up to 200 × 140; wide enough for its name */
  .picture {
    position: relative;
    display: flex;
    align-items: center;
    justify-content: center;
    width: fit-content;
    min-width: 120px;
    min-height: 64px;
    max-width: 100%;
    overflow: hidden;
    padding: 0;
    border: none;
    border-radius: var(--radius-sm);
    background: var(--surface-2);
    color: var(--text-muted);
  }
  button.picture {
    align-self: flex-start;
  }
  .picture.box {
    width: 200px;
    height: 140px;
  }
  img {
    display: block;
    max-width: 200px;
    max-height: 140px;
    /* A transparent image (an SVG) on a checkerboard, as in Fixplor's preview */
    background-color: #fff;
    background-image:
      linear-gradient(45deg, #ccc 25%, transparent 25%, transparent 75%, #ccc 75%),
      linear-gradient(45deg, #ccc 25%, transparent 25%, transparent 75%, #ccc 75%);
    background-size: 16px 16px;
    background-position:
      0 0,
      8px 8px;
  }
  /* Light letters on a dark ground: readable on a light and on a dark picture */
  .name {
    position: absolute;
    top: var(--space-2);
    left: var(--space-2);
    max-width: calc(100% - var(--space-2) * 2);
    padding: 0 var(--space-3);
    overflow: hidden;
    border-radius: var(--radius-xs);
    background: color-mix(in oklch, var(--scrim-strong) 75%, transparent);
    color: var(--on-scrim);
    font-size: var(--fs-sm);
    white-space: nowrap;
    text-overflow: ellipsis;
  }
  .file {
    display: flex;
    align-items: center;
    gap: var(--space-4);
    min-width: 0;
    font-size: var(--fs-base);
  }
  .file span {
    min-width: 0;
    overflow-wrap: anywhere;
  }
  .foot {
    display: flex;
    align-items: center;
    gap: var(--space-4);
    min-height: 34px;
    margin-right: calc(var(--space-4) * -1);
  }
  .line {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    color: var(--text-muted);
    font-size: var(--fs-sm);
    white-space: nowrap;
    text-overflow: ellipsis;
  }
  .actions {
    display: flex;
    align-items: center;
  }
  .actions > :global(.loader) {
    margin: 0 9px;
  }
</style>
