<script lang="ts">
  import Copy from '@lucide/svelte/icons/copy';
  import Download from '@lucide/svelte/icons/download';
  import FileIcon from '@lucide/svelte/icons/file';
  import Film from '@lucide/svelte/icons/film';
  import Icon from '@3pino/ui-kit-web/Icon.svelte';
  import IconButton from '@3pino/ui-kit-web/IconButton.svelte';
  import Loader from '@3pino/ui-kit-web/Loader.svelte';
  import PdfThumb from '@3pino/viewer-kit-web/viewers/PdfThumb.svelte';
  import VideoThumb from '@3pino/viewer-kit-web/viewers/VideoThumb.svelte';
  import type { Clip } from '../lib/clips';

  // One clip of the history: what is in it, with the buttons beside it, and another user's name under it.
  // A text shows its first lines; an image, a video and a PDF are drawn small with their name on them, and open
  // large; anything else is its name.
  let {
    clip,
    who = '',
    text,
    picture,
    media,
    busy = false,
    canCopy,
    onopen,
    onbroken,
    oncopy,
    onsave,
  }: {
    clip: Clip;
    /** The other user this went to or came from; empty between my own devices. */
    who?: string;
    /** A text clip's text: undefined while it is read, null when it cannot be. */
    text?: string | null;
    /** An image's address: undefined while it is taken, null when the picture cannot be read or drawn. */
    picture?: string | null;
    /** A video or a PDF whose content can be read a part at a time. */
    media?: { kind: 'video' | 'pdf'; url: string };
    /** A button of this clip is working. */
    busy?: boolean;
    canCopy: boolean;
    /** The picture was pressed: show it large. */
    onopen: () => void;
    /** The picture cannot be read or drawn. */
    onbroken: () => void;
    oncopy: () => void;
    onsave: () => void;
  } = $props();

  /** A long text is opened here. */
  let open = $state(false);
  /** The closed text does not show all of it. */
  let more = $state(false);
  /** The picture has been read and drawn. */
  let drawn = $state(false);

  const shown = $derived((text ?? '').replace(/^(\s*\n)+/, '').trimEnd());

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
  <div class="content">
    {#if clip.kind === 'text'}
      {#if shown}
        <p class="text" class:closed={!open} use:watchCut>{shown}</p>
        {#if open || more}
          <button type="button" class="more" aria-expanded={open} onclick={() => (open = !open)}>{open ? '閉じる' : '続きを読む'}</button>
        {/if}
      {:else if text === undefined}
        <Loader />
      {:else}
        <span class="missing">{text === null ? '取得できません' : '空白のみ'}</span>
      {/if}
    {:else if clip.kind === 'image' && picture !== null}
      <!-- A box of one size until the picture is read; then as large as the picture -->
      <button type="button" class="picture" class:box={!drawn} class:reading={!drawn} onclick={onopen}>
        {#if picture}
          <img
            src={picture}
            alt={clip.name || '画像'}
            loading="lazy"
            onload={() => (drawn = true)}
            onerror={() => {
              drawn = false;
              onbroken();
            }}
          />
        {/if}
        {#if !drawn}<Loader />{/if}
        {#if clip.name}<span class="name" title={clip.name} aria-hidden="true">{clip.name}</span>{/if}
      </button>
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
        <Icon icon={FileIcon} size={18} />
        <span>{clip.name || 'ファイル'}</span>
      </div>
    {/if}
    {#if who}<span class="who">{who}</span>{/if}
  </div>
  <div class="actions">
    {#if busy}
      <Loader label="処理中" />
    {:else}
      {#if canCopy}<IconButton label="コピー" icon={Copy} onclick={oncopy} />{/if}
      <IconButton label="保存" icon={Download} onclick={onsave} />
    {/if}
  </div>
</article>

{#snippet videoIcon()}<Film size={32} />{/snippet}

<style>
  .clip {
    flex-direction: row;
    align-items: flex-start;
    gap: var(--space-4);
    padding: var(--space-4) var(--space-3) var(--space-4) var(--space-6);
  }
  .content {
    flex: 1;
    display: flex;
    flex-direction: column;
    justify-content: center;
    gap: var(--space-2);
    min-width: 0;
    /* One line stands in the middle of the buttons' height */
    min-height: 34px;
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
  .content > :global(.loader) {
    align-self: flex-start;
  }
  .missing,
  .who {
    color: var(--text-muted);
    font-size: var(--fs-sm);
  }
  .who {
    overflow-wrap: anywhere;
  }
  /* As large as the picture, up to 200 × 140; wide enough for its name */
  .picture {
    position: relative;
    display: flex;
    align-items: center;
    justify-content: center;
    align-self: flex-start;
    width: fit-content;
    min-width: 120px;
    min-height: 64px;
    max-width: min(200px, 100%);
    padding: 0;
    overflow: hidden;
    border: none;
    border-radius: var(--radius-sm);
    background: var(--surface-2);
    color: var(--text-muted);
  }
  .picture.box {
    width: 200px;
    height: 140px;
  }
  img {
    display: block;
    max-width: 100%;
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
  /* Fills the box unseen, so that the box coming near the screen starts the read */
  .reading img {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    opacity: 0;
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
  /* As wide as two buttons on every card, so the contents line up */
  .actions {
    display: flex;
    align-items: center;
    justify-content: flex-end;
    min-width: 68px;
    height: 34px;
  }
  .actions > :global(.loader) {
    margin: 0 9px;
  }
</style>
