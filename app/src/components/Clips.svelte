<script lang="ts">
  import { onMount, untrack } from 'svelte';
  import FileIcon from '@lucide/svelte/icons/file';
  import Paperclip from '@lucide/svelte/icons/paperclip';
  import RefreshCw from '@lucide/svelte/icons/refresh-cw';
  import Send from '@lucide/svelte/icons/send';
  import Button from '@3pino/ui-kit-web/Button.svelte';
  import Icon from '@3pino/ui-kit-web/Icon.svelte';
  import IconButton from '@3pino/ui-kit-web/IconButton.svelte';
  import Loader from '@3pino/ui-kit-web/Loader.svelte';
  import Page from '@3pino/ui-kit-web/Page.svelte';
  import Section from '@3pino/ui-kit-web/Section.svelte';
  import SettingRow from '@3pino/ui-kit-web/SettingRow.svelte';
  import Toggle from '@3pino/ui-kit-web/Toggle.svelte';
  import ImageViewer from '@3pino/viewer-kit-web/viewers/ImageViewer.svelte';
  import LightboxView from '@3pino/viewer-kit-web/viewers/LightboxView.svelte';
  import PdfViewer from '@3pino/viewer-kit-web/viewers/PdfViewer.svelte';
  import VideoViewer from '@3pino/viewer-kit-web/viewers/VideoViewer.svelte';
  import type { LightboxItem } from '@3pino/viewer-kit-web/viewers/types';
  import ClipCard from './ClipCard.svelte';
  import { merge, partner, previewKind, sharedFiles, toggle, type Clip, type ClipUser } from '../lib/clips';
  import { copyImage } from '../lib/clipImage';
  import { errorText } from '../lib/errors';
  import { hub } from '../lib/hub.svelte';
  import { isAndroid, native } from '../lib/native';
  import { ui } from '../lib/ui.svelte';

  const PAGE = 50;

  let clips = $state<Clip[]>([]);
  let users = $state<ClipUser[]>([]);
  let me = $state('');
  /** What is being read: the list again (更新), or the older clips (もっと見る). Its button has the loader (the
      middle of an empty history, for the list). */
  let loading = $state<'list' | 'older' | null>(null);
  /** More older clips may be on the server. */
  let more = $state(false);
  /** Friends the next clip goes to (my own devices always get it). None by default, and none again after each send. */
  let to = $state<string[]>([]);
  /** What is being sent: what another app shared (送る), or files (ファイル, or dropped on the window). */
  let sending = $state<'shared' | 'files' | null>(null);
  /** The clip a button is working on. */
  let busy = $state<string | null>(null);

  /** Image clips' previews (`data:` addresses), by clip ID. A clip with none is being read, is too big, or cannot
      be drawn (`noPreview`). */
  let previews = $state<Record<string, string>>({});
  let noPreview = $state<Record<string, boolean>>({});
  /** The large image being read on its 「表示」 button. */
  let showing = $state<string | null>(null);
  const previewTried = new Set<string>();
  /** Larger images are not read by themselves (each is a download): their 「表示」 button reads one. */
  const AUTO_PREVIEW_MAX = 4 * 1024 * 1024;
  let previewing = false;

  /** Reads the previews of the image clips in the list, one at a time (they come over the server's link). */
  async function loadPreviews() {
    if (previewing) return;
    previewing = true;
    try {
      for (;;) {
        const next = clips.find((c) => c.kind === 'image' && c.size <= AUTO_PREVIEW_MAX && !previewTried.has(c.id));
        if (!next) break;
        previewTried.add(next.id);
        try {
          const url = await native.clipPreview(next.id);
          if (url) previews[next.id] = url;
          else noPreview[next.id] = true;
        } catch {
          // No preview for this one (its name is shown); its buttons still work
          noPreview[next.id] = true;
        }
      }
    } finally {
      previewing = false;
    }
  }

  $effect(() => {
    if (clips.some((c) => c.kind === 'image' && c.size <= AUTO_PREVIEW_MAX)) untrack(() => void loadPreviews());
  });

  /** The texts the history came without (large ones), by clip ID; null: it cannot be read. Read apart from the
      images, so that a text does not wait for them. */
  let texts = $state<Record<string, string | null>>({});
  const textTried = new Set<string>();
  let readingTexts = false;
  const textless = (c: Clip) => c.kind === 'text' && c.text == null;

  async function loadTexts() {
    if (readingTexts) return;
    readingTexts = true;
    try {
      for (;;) {
        const next = clips.find((c) => textless(c) && !textTried.has(c.id));
        if (!next) break;
        textTried.add(next.id);
        try {
          texts[next.id] = await native.clipText(next.id);
        } catch {
          texts[next.id] = null;
        }
      }
    } finally {
      readingTexts = false;
    }
  }

  $effect(() => {
    if (clips.some(textless)) untrack(() => void loadTexts());
  });

  /** Videos and PDFs are read a part at a time: the address of each, by clip ID. A clip with none shows its name. */
  let media = $state<Record<string, string>>({});
  const mediaTried = new Set<string>();
  let openingMedia = false;

  async function loadMedia() {
    if (openingMedia) return;
    openingMedia = true;
    try {
      for (;;) {
        const next = clips.find((c) => previewKind(c) && !mediaTried.has(c.id));
        if (!next) break;
        mediaTried.add(next.id);
        try {
          const url = await native.clipMedia(next.id);
          // The server gives no parts: none of the others would get one now
          if (url === null) break;
          media[next.id] = url;
        } catch {
          // No preview for this one (its name is shown); it is asked for again with the next 更新
        }
      }
    } finally {
      openingMedia = false;
    }
  }

  $effect(() => {
    if (clips.some((c) => previewKind(c))) untrack(() => void loadMedia());
  });

  /** The clip shown large. */
  let viewing = $state<{ clip: Clip; item: LightboxItem } | null>(null);
  const viewers = { image: ImageViewer, pdf: PdfViewer, video: VideoViewer };

  function view(clip: Clip) {
    const kind = previewKind(clip);
    const src = kind ? media[clip.id] : previews[clip.id];
    if (src) viewing = { clip, item: { src, alt: clip.name || '画像', downloadUrl: src, kind: kind ?? 'image' } };
  }

  // Back (Android's, and Alt+Left) closes it
  $effect(() => (viewing ? ui.pushLayer(() => (viewing = null)) : undefined));

  const connected = $derived(hub.server?.state === 'connected');
  /** A PC: files are being dragged over the window. */
  let dragging = $state(false);

  async function load() {
    if (loading) return;
    loading = 'list';
    try {
      const [list, others] = await Promise.all([native.clipsList(), native.clipsUsers()]);
      me = list.login;
      // What could not be read is asked for again
      for (const c of clips) {
        if (!media[c.id]) mediaTried.delete(c.id);
        if (texts[c.id] === null) {
          delete texts[c.id];
          textTried.delete(c.id);
        }
      }
      // A refresh keeps the older pages already read
      clips = merge(clips, list.clips);
      more = clips.length >= PAGE && (more || list.clips.length >= PAGE);
      users = others;
      to = to.filter((l) => others.some((u) => u.login === l));
    } catch (e) {
      ui.toast(errorText(e), 'error');
    } finally {
      loading = null;
    }
  }

  async function loadMore() {
    const last = clips.at(-1);
    if (!last || loading) return;
    loading = 'older';
    try {
      const list = await native.clipsList(last.id);
      clips = merge(clips, list.clips);
      more = list.clips.length >= PAGE;
    } catch (e) {
      ui.toast(errorText(e), 'error');
    } finally {
      loading = null;
    }
  }

  // Read when the server comes up, and again when pinohub comes to the front (a clip may have arrived).
  $effect(() => {
    // Only `connected` is followed: load() reads and writes its own state
    if (connected) untrack(() => void load());
  });

  onMount(() => {
    const onVisible = () => {
      if (document.visibilityState === 'visible' && connected) void load();
    };
    document.addEventListener('visibilitychange', onVisible);
    return () => document.removeEventListener('visibilitychange', onVisible);
  });

  // A PC: pinohub says when a clip came or went (src-tauri/src/server), and files dropped on the window are sent.
  onMount(() => {
    if (isAndroid) return;
    let stopped = false;
    const stops: (() => void)[] = [];
    void (async () => {
      const [{ listen }, { getCurrentWebview }] = await Promise.all([import('@tauri-apps/api/event'), import('@tauri-apps/api/webview')]);
      const unlisteners = await Promise.all([
        listen('pinohub://clips', () => {
          if (connected) void load();
        }),
        getCurrentWebview().onDragDropEvent((e) => {
          const p = e.payload;
          dragging = p.type === 'enter' || p.type === 'over';
          if (p.type === 'drop' && p.paths.length > 0) void sendPaths(p.paths);
        }),
      ]);
      if (stopped) unlisteners.forEach((u) => u());
      else stops.push(...unlisteners);
    })().catch(() => {});
    return () => {
      stopped = true;
      stops.forEach((u) => u());
    };
  });

  const toWhom = () => (to.length === 0 ? '自分のデバイス' : to.map((l) => users.find((u) => u.login === l)?.name || l).join('・'));

  async function sendFile() {
    if (sending) return;
    sending = 'files';
    try {
      const r = await native.clipSendFile(to);
      if (!r.cancelled) {
        clips = merge(clips, [r.clip]);
        ui.toast(`${toWhom()}に送りました`);
      to = [];
      }
    } catch (e) {
      ui.toast(errorText(e), 'error');
    } finally {
      sending = null;
    }
  }

  async function sendPaths(paths: string[]) {
    if (sending || !connected) return;
    sending = 'files';
    try {
      const made = await native.clipSendPaths(paths, to);
      clips = merge(clips, made);
      ui.toast(`${toWhom()}に送りました`);
      to = [];
    } catch (e) {
      ui.toast(errorText(e), 'error');
    } finally {
      sending = null;
    }
  }

  async function sendShared() {
    if (sending) return;
    sending = 'shared';
    try {
      const made = await native.sendShared(to);
      clips = merge(clips, made);
      ui.shared = null;
      ui.toast(`${toWhom()}に送りました`);
      to = [];
    } catch (e) {
      ui.toast(errorText(e), 'error');
    } finally {
      sending = null;
    }
  }

  async function discardShared() {
    try {
      await native.discardShared();
      ui.shared = null;
    } catch (e) {
      ui.toast(errorText(e), 'error');
    }
  }

  async function run(clip: Clip, work: () => Promise<string | void>) {
    busy = clip.id;
    try {
      const done = await work();
      if (done) ui.toast(done);
    } catch (e) {
      ui.toast(errorText(e), 'error');
    } finally {
      busy = null;
    }
  }

  /** A PC copies a text and an image (as an image); Android copies any clip (an image and a file as a file). */
  const canCopy = (clip: Clip) => clip.kind === 'text' || clip.kind === 'image' || isAndroid;

  /** How an image without its preview stands: being read, or waiting for 「表示」. */
  function pending(clip: Clip): 'loading' | 'large' | undefined {
    if (clip.kind !== 'image' || previews[clip.id] || noPreview[clip.id]) return undefined;
    return clip.size > AUTO_PREVIEW_MAX ? 'large' : 'loading';
  }

  /** A picture the webview cannot draw: the name instead. */
  function broken(clip: Clip) {
    delete previews[clip.id];
    noPreview[clip.id] = true;
  }

  /** Reads one image for the list (a large one, on the user's word). */
  async function show(clip: Clip) {
    showing = clip.id;
    try {
      const url = await native.clipPreview(clip.id);
      if (url) previews[clip.id] = url;
      else {
        noPreview[clip.id] = true;
        throw new Error('画像として表示できません');
      }
    } catch (e) {
      ui.toast(errorText(e), 'error');
    } finally {
      showing = null;
    }
  }

  const copy = (clip: Clip) =>
    run(clip, async () => {
      if (clip.kind === 'image' && !isAndroid) {
        const url = previews[clip.id] ?? (await native.clipPreview(clip.id));
        if (!url) throw new Error('画像としてコピーできません。保存してください');
        await copyImage(url);
      } else {
        await native.clipCopy(clip.id);
      }
      return 'コピーしました';
    });

  const save = (clip: Clip) =>
    run(clip, async () => {
      const path = await native.clipSave(clip.id);
      // A PC: the saved file, shown in the file manager
      if (!isAndroid) ui.toast(`保存しました: ${path}`, 'info', { label: '開く', run: () => void reveal(path) });
      else return `保存しました: ${path}`;
    });

  async function reveal(path: string) {
    try {
      const { revealItemInDir } = await import('@tauri-apps/plugin-opener');
      await revealItemInDir(path);
    } catch (e) {
      ui.toast(`開けませんでした（${errorText(e)}）`, 'error');
    }
  }
</script>

<Page title="Pinohub Clip" header={false}>
  {#if !hub.server}
    <Loader center label="確認中" />
  {:else if !connected}
    <Section title="サーバー">
      <p class="note">サーバーに接続していません</p>
      <div class="row">
        <span class="grow"></span>
        <Button variant="primary" onclick={() => ui.openSettings('server')}>サーバーの設定</Button>
      </div>
    </Section>
  {:else}
    <div class="send" class:drop-target={dragging}>
      {#each users as u (u.login)}
        <SettingRow name="{u.name || u.login} にも送信">
          {#snippet control()}
            <Toggle label="{u.name || u.login} にも送信" checked={to.includes(u.login)} onchange={() => (to = toggle(to, u.login))} />
          {/snippet}
        </SettingRow>
      {/each}
      {#if ui.shared}
        <div class="card">
          {#if ui.shared.text}<p class="shared-text">{ui.shared.text}</p>{/if}
          {#if ui.shared.files.length > 0}
            <div class="shared-files"><Icon icon={FileIcon} size={18} /><span>{sharedFiles(ui.shared)}</span></div>
          {/if}
          <div class="row">
            <Button disabled={sending !== null} onclick={discardShared}>やめる</Button>
            <span class="grow"></span>
            <Button variant="primary" icon={Send} busy={sending === 'shared'} disabled={sending !== null} onclick={sendShared}>送る</Button>
          </div>
        </div>
      {/if}
      <div class="row">
        <Button icon={Paperclip} busy={sending === 'files'} disabled={sending !== null} onclick={sendFile}>ファイル</Button>
        <span class="grow"></span>
        <IconButton label="更新" icon={RefreshCw} busy={loading === 'list' && clips.length > 0} disabled={loading !== null} onclick={load} />
      </div>
    </div>

    <div class="history">
      {#if clips.length === 0}
        {#if loading === 'list'}
          <Loader center />
        {:else}
          <p class="note">まだありません。</p>
        {/if}
      {/if}
      {#each clips as clip (clip.id)}
        <ClipCard
          {clip}
          who={partner(clip, me, users)}
          text={clip.text ?? texts[clip.id]}
          preview={previews[clip.id]}
          pending={pending(clip)}
          media={media[clip.id] ? { kind: previewKind(clip)!, url: media[clip.id] } : undefined}
          busy={busy === clip.id}
          showing={showing === clip.id}
          canCopy={canCopy(clip)}
          onopen={() => view(clip)}
          onshow={() => show(clip)}
          onbroken={() => broken(clip)}
          oncopy={() => copy(clip)}
          onsave={() => save(clip)}
        />
      {/each}
      {#if more}
        <div class="row">
          <span class="grow"></span>
          <Button busy={loading === 'older'} disabled={loading !== null} onclick={loadMore}>もっと見る</Button>
        </div>
      {/if}
    </div>
  {/if}
</Page>

<LightboxView
  item={viewing?.item ?? null}
  {viewers}
  openLabel="保存"
  ondownload={(ev) => {
    ev.preventDefault();
    if (viewing) void save(viewing.clip);
    return true;
  }}
  onclose={() => (viewing = null)}
/>

<style>
  .note {
    color: var(--text-muted);
    font-size: var(--fs-sm);
  }
  .send,
  .history {
    display: flex;
    flex-direction: column;
    gap: var(--space-5);
  }
  .shared-text {
    margin: 0;
    font-size: var(--fs-base);
    overflow-wrap: anywhere;
    white-space: pre-wrap;
    max-height: 5lh;
    overflow: hidden;
  }
  .shared-files {
    display: flex;
    align-items: center;
    gap: var(--space-4);
    font-size: var(--fs-base);
    overflow-wrap: anywhere;
  }
  .shared-files span {
    min-width: 0;
  }
  .drop-target {
    outline: 2px dashed var(--accent);
    outline-offset: var(--space-1);
    border-radius: var(--radius-sm);
  }
</style>
