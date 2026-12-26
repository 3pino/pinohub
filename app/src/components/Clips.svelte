<script lang="ts">
  import { onMount, untrack } from 'svelte';
  import Copy from '@lucide/svelte/icons/copy';
  import Download from '@lucide/svelte/icons/download';
  import Eye from '@lucide/svelte/icons/eye';
  import FileIcon from '@lucide/svelte/icons/file';
  import ImageIcon from '@lucide/svelte/icons/image';
  import Paperclip from '@lucide/svelte/icons/paperclip';
  import RefreshCw from '@lucide/svelte/icons/refresh-cw';
  import Send from '@lucide/svelte/icons/send';
  import TextIcon from '@lucide/svelte/icons/text';
  import Trash2 from '@lucide/svelte/icons/trash-2';
  import Button from '@3pino/ui-kit-web/Button.svelte';
  import Icon from '@3pino/ui-kit-web/Icon.svelte';
  import IconButton from '@3pino/ui-kit-web/IconButton.svelte';
  import Loader from '@3pino/ui-kit-web/Loader.svelte';
  import Page from '@3pino/ui-kit-web/Page.svelte';
  import Section from '@3pino/ui-kit-web/Section.svelte';
  import SettingRow from '@3pino/ui-kit-web/SettingRow.svelte';
  import Toggle from '@3pino/ui-kit-web/Toggle.svelte';
  import { canDelete, describe, merge, sharedSummary, title, toggle, type Clip, type ClipUser } from '../lib/clips';
  import { copyImage } from '../lib/clipImage';
  import { errorText } from '../lib/errors';
  import { hub } from '../lib/hub.svelte';
  import { isAndroid, native } from '../lib/native';
  import { ui } from '../lib/ui.svelte';

  const PAGE = 50;
  const KIND_ICON = { text: TextIcon, image: ImageIcon, file: FileIcon } as const;

  let clips = $state<Clip[]>([]);
  let users = $state<ClipUser[]>([]);
  let me = $state('');
  /** What is being read: the list again (更新), or the older clips (もっと見る). Its button has the loader. */
  let loading = $state<'list' | 'older' | null>(null);
  /** More older clips may be on the server. */
  let more = $state(false);
  /** Friends the next clip goes to (my own devices always get it). None by default, and none again after each send. */
  let to = $state<string[]>([]);
  /** What is being sent: what another app shared (送る), or files (ファイル, or dropped on the window). */
  let sending = $state<'shared' | 'files' | null>(null);
  /** The clip a button is working on. */
  let busy = $state<string | null>(null);

  /** Image clips' previews (`data:` addresses), by clip ID. A clip with none is too big or not an ordinary image. */
  let previews = $state<Record<string, string>>({});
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
        } catch {
          // No preview for this one; its buttons still work
        }
      }
    } finally {
      previewing = false;
    }
  }

  $effect(() => {
    if (clips.some((c) => c.kind === 'image' && c.size <= AUTO_PREVIEW_MAX)) untrack(() => void loadPreviews());
  });

  const connected = $derived(hub.server?.state === 'connected');
  /** A PC: files are being dragged over the window. */
  let dragging = $state(false);

  async function load() {
    if (loading) return;
    loading = 'list';
    try {
      const [list, others] = await Promise.all([native.clipsList(), native.clipsUsers()]);
      me = list.login;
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

  /** Reads one image for the list (a large one, on the user's word). */
  const show = (clip: Clip) =>
    run(clip, async () => {
      const url = await native.clipPreview(clip.id);
      if (url) previews[clip.id] = url;
      else throw new Error('画像として表示できません');
    });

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

  async function remove(clip: Clip) {
    const ok = await ui.confirm({
      title: 'このクリップを削除しますか？',
      body: '送った相手の履歴からも消えます。',
      okLabel: '削除',
      danger: true,
    });
    if (!ok) return;
    await run(clip, async () => {
      await native.clipDelete(clip.id);
      clips = clips.filter((c) => c.id !== clip.id);
    });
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
    <Section title="送る" class={dragging ? 'drop-target' : ''}>
      {#each users as u (u.login)}
        <SettingRow name="{u.name || u.login} にも送信">
          {#snippet control()}
            <Toggle label="{u.name || u.login} にも送信" checked={to.includes(u.login)} onchange={() => (to = toggle(to, u.login))} />
          {/snippet}
        </SettingRow>
      {/each}
      {#if ui.shared}
        <div class="shared">
          <div class="setting-row-name">共有されたもの</div>
          <div class="setting-row-description">{sharedSummary(ui.shared)}</div>
          {#if ui.shared.text}<p class="shared-text">{ui.shared.text}</p>{/if}
          <div class="row">
            <Button disabled={sending !== null} onclick={discardShared}>やめる</Button>
            <span class="grow"></span>
            <Button variant="primary" icon={Send} busy={sending === 'shared'} disabled={sending !== null} onclick={sendShared}>送る</Button>
          </div>
        </div>
      {/if}
      <div class="row">
        <Button icon={Paperclip} busy={sending === 'files'} disabled={sending !== null} onclick={sendFile}>ファイル</Button>
      </div>
    </Section>

    <Section title="履歴">
      <div class="row">
        <span class="note">30 日で消えます</span>
        <span class="grow"></span>
        <Button icon={RefreshCw} busy={loading === 'list'} disabled={loading !== null} onclick={load}>更新</Button>
      </div>
      {#if clips.length === 0 && !loading}
        <p class="note">まだありません。</p>
      {/if}
      {#each clips as clip (clip.id)}
        <div class="setting-row">
          <Icon icon={KIND_ICON[clip.kind]} />
          <div class="setting-row-info">
            <div class="setting-row-name clip-title">{title(clip)}</div>
            <div class="setting-row-description">{describe(clip, me, users)}</div>
            {#if previews[clip.id]}<img class="preview" src={previews[clip.id]} alt={title(clip)} />{/if}
          </div>
          <div class="setting-row-control row">
            {#if busy === clip.id}
              <Loader label="処理中" />
            {:else}
              {#if clip.kind === 'image' && !previews[clip.id] && clip.size > AUTO_PREVIEW_MAX}
                <IconButton label="表示" icon={Eye} onclick={() => show(clip)} />
              {/if}
              {#if canCopy(clip)}
                <IconButton label="コピー" icon={Copy} onclick={() => copy(clip)} />
              {/if}
              <IconButton label="保存" icon={Download} onclick={() => save(clip)} />
              {#if canDelete(clip, me)}
                <IconButton label="削除" icon={Trash2} onclick={() => remove(clip)} />
              {/if}
            {/if}
          </div>
        </div>
      {/each}
      {#if more}
        <div class="row">
          <span class="grow"></span>
          <Button busy={loading === 'older'} disabled={loading !== null} onclick={loadMore}>もっと見る</Button>
        </div>
      {/if}
    </Section>
  {/if}
</Page>

<style>
  .note {
    color: var(--text-muted);
    font-size: var(--fs-sm);
  }
  .shared {
    margin-bottom: var(--space-4);
    padding: var(--space-3);
    border: 1px solid var(--border);
    border-radius: var(--radius-sm);
  }
  .shared-text {
    margin: var(--space-2) 0;
    overflow-wrap: anywhere;
    white-space: pre-wrap;
    max-height: 8lh;
    overflow: hidden;
  }
  :global(.drop-target) {
    outline: 2px dashed var(--accent);
    outline-offset: var(--space-1);
    border-radius: var(--radius-sm);
  }
  .clip-title {
    overflow-wrap: anywhere;
  }
  .preview {
    display: block;
    max-width: 100%;
    max-height: 12rem;
    margin-top: var(--space-2);
    border-radius: var(--radius-sm);
    object-fit: contain;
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
</style>
