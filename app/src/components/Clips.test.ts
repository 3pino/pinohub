// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from 'vitest';
import { mount, tick, unmount } from 'svelte';
import Clips from './Clips.svelte';
import { native } from '../lib/native';
import { ui } from '../lib/ui.svelte';
import type { Clip } from '../lib/clips';

vi.mock('../lib/native', () => ({
  isAndroid: true,
  native: { clipsList: vi.fn(), clipsUsers: vi.fn(), clipPreview: vi.fn(), clipImage: vi.fn(), clipMedia: vi.fn(), clipText: vi.fn(), clipCopy: vi.fn(), clipSave: vi.fn() },
}));
vi.mock('../lib/ui.svelte', () => ({ ui: { toast: vi.fn(), pushLayer: vi.fn(() => () => {}), shared: null } }));
vi.mock('../lib/hub.svelte', () => ({ hub: { server: { state: 'connected' } } }));

let screen: ReturnType<typeof mount> | undefined;
afterEach(async () => {
  if (screen) await unmount(screen);
  screen = undefined;
  document.body.innerHTML = '';
  ui.shared = null;
  vi.clearAllMocks();
});

const base = { fromDevice: null, mime: '', size: 5, name: '', at: Date.now(), from: 'me', fromName: 'Me', to: ['me'] };
const clips: Clip[] = [
  { ...base, id: '05', kind: 'text', text: '\n\nメモ\n' },
  { ...base, id: '04', kind: 'image', name: 'photo.jpg', size: 2 * 1024 * 1024 },
  { ...base, id: '03', kind: 'image', name: 'large.png', size: 6 * 1024 * 1024 },
  { ...base, id: '02', kind: 'file', name: 'report.pdf', size: 2048, from: 'bob', fromName: 'Bob', to: ['me', 'bob'] },
  { ...base, id: '01', kind: 'text', size: 100_000 },
];

async function show(list: Clip[], media: string | null = null) {
  vi.mocked(native.clipImage).mockImplementation(async (id) => `http://127.0.0.1:1234/${id}`);
  vi.mocked(native.clipMedia).mockResolvedValue(media);
  vi.mocked(native.clipText).mockResolvedValue('長いログ');
  vi.mocked(native.clipsList).mockResolvedValue({ clips: list, login: 'me' });
  vi.mocked(native.clipsUsers).mockResolvedValue([{ login: 'bob', name: 'Bob' }]);
  screen = mount(Clips, { target: document.body });
  await vi.waitFor(() => expect(document.querySelectorAll('article')).toHaveLength(list.length));
  await tick();
}

const cards = () => [...document.querySelectorAll('article')];
const labels = (card: Element) => [...card.querySelectorAll('button')].map((b) => b.getAttribute('aria-label') ?? b.textContent?.trim());

describe('the history cards', () => {
  it('show the content and the buttons beside it, without time, kind, size, direction or delete', async () => {
    await show(clips);
    await vi.waitFor(() => expect(cards()[1].querySelector('img')).not.toBeNull());
    const [text, photo, large, file, long] = cards();
    expect(text.querySelector('p')?.textContent).toBe('メモ');
    // The image's name is on the picture
    expect(photo.querySelector('.name')?.textContent).toBe('photo.jpg');
    expect(large.querySelector('img')?.getAttribute('src')).toBe('http://127.0.0.1:1234/03');
    expect(file.textContent).toContain('report.pdf');
    // Another user's name, and nothing for my own devices
    expect(file.querySelector('.who')?.textContent).toBe('Bob');
    expect(text.querySelector('.who')).toBeNull();
    // The buttons are a column of their own, not under the content
    for (const card of cards()) expect([...card.children].map((c) => c.className.split(' ')[0])).toEqual(['content', 'actions']);
    expect(labels(text.querySelector('.actions')!)).toEqual(['コピー', '保存']);
    // A text too long to come with the list is read
    await vi.waitFor(() => expect(long.querySelector('p')?.textContent).toBe('長いログ'));
    expect(native.clipText).toHaveBeenCalledExactlyOnceWith('01');
    const all = document.body.textContent ?? '';
    for (const word of ['自分のデバイス', ' MB', ' KB', '画像', 'テキスト', 'ファイル 2', '30 日', '履歴', '送る', '削除', '今', '分前', '表示']) expect(all).not.toContain(word);
    expect(cards().flatMap(labels)).not.toContain('削除');
  });

  it('show a loader while a text is read, and say when it cannot be, or is blank', async () => {
    vi.mocked(native.clipText).mockReturnValueOnce(new Promise(() => {}));
    vi.mocked(native.clipsList).mockResolvedValue({ clips: [clips[4]], login: 'me' });
    vi.mocked(native.clipsUsers).mockResolvedValue([]);
    screen = mount(Clips, { target: document.body });
    await vi.waitFor(() => expect(cards()).toHaveLength(1));
    expect(cards()[0].querySelector('.content .loader')).not.toBeNull();
    await unmount(screen);
    document.body.innerHTML = '';

    vi.mocked(native.clipText).mockRejectedValue('サーバーに接続できません');
    vi.mocked(native.clipsList).mockResolvedValue({ clips: [clips[4], { ...base, id: '00', kind: 'text', text: ' \n\n' }], login: 'me' });
    screen = mount(Clips, { target: document.body });
    await vi.waitFor(() => expect(cards()[0]?.querySelector('.missing')?.textContent).toBe('取得できません'));
    expect(cards()[1].querySelector('.missing')?.textContent).toBe('空白のみ');
  });

  it('show every image alike, whatever its size: read by its picture, with a loader until then', async () => {
    await show([clips[1], clips[2]]);
    await vi.waitFor(() => expect(document.querySelectorAll('img')).toHaveLength(2));
    for (const card of cards()) {
      const img = card.querySelector('img')!;
      expect(img.getAttribute('loading')).toBe('lazy');
      expect(card.querySelector('.picture.reading .loader')).not.toBeNull();
      img.dispatchEvent(new Event('load'));
      await tick();
      expect(card.querySelector('.reading')).toBeNull();
      expect(card.querySelector('.loader')).toBeNull();
    }
    // The screen itself reads nothing of them
    expect(native.clipPreview).not.toHaveBeenCalled();
    cards()[1].querySelector<HTMLButtonElement>('button.picture')!.click();
    await tick();
    expect(document.querySelector('.lightbox img')?.getAttribute('src')).toBe('http://127.0.0.1:1234/03');
  });

  it('show the name of an image which cannot be shown, and try it again on 更新', async () => {
    await show([clips[1]]);
    await vi.waitFor(() => expect(cards()[0].querySelector('img')).not.toBeNull());
    cards()[0].querySelector('img')!.dispatchEvent(new Event('error'));
    await tick();
    expect(cards()[0].querySelector('.picture')).toBeNull();
    expect(cards()[0].querySelector('.file')?.textContent).toContain('photo.jpg');
    document.querySelector<HTMLButtonElement>('button[aria-label="更新"]')!.click();
    await vi.waitFor(() => expect(cards()[0].querySelector('img')).not.toBeNull());
  });

  it('copy a clip', async () => {
    await show([clips[0]]);
    cards()[0].querySelector<HTMLButtonElement>('button[aria-label="コピー"]')!.click();
    await vi.waitFor(() => expect(ui.toast).toHaveBeenCalledWith('コピーしました'));
    expect(native.clipCopy).toHaveBeenCalledWith('05');
  });

  it('open a long text and close it again', async () => {
    // jsdom lays nothing out: say that the closed text is cut off
    const height = vi.spyOn(HTMLElement.prototype, 'scrollHeight', 'get').mockReturnValue(400);
    await show([clips[0]]);
    await tick();
    const button = () => cards()[0].querySelector<HTMLButtonElement>('button[aria-expanded]')!;
    expect(button().textContent).toBe('続きを読む');
    button().click();
    await tick();
    expect(button().textContent).toBe('閉じる');
    expect(cards()[0].querySelector('p')?.classList.contains('closed')).toBe(false);
    button().click();
    await tick();
    expect(button().textContent).toBe('続きを読む');
    height.mockRestore();
  });

  it('have no 「続きを読む」 for a text which fits', async () => {
    await show([clips[0]]);
    expect(cards()[0].querySelector('button[aria-expanded]')).toBeNull();
  });
});

describe('a video and a PDF', () => {
  const media: Clip[] = [
    { ...base, id: '12', kind: 'file', name: 'movie.mp4', mime: 'video/mp4', size: 500 * 1024 * 1024 },
    { ...base, id: '11', kind: 'file', name: 'report.PDF', size: 2048 },
    { ...base, id: '10', kind: 'file', name: 'data.zip', mime: 'application/zip', size: 2048 },
  ];

  it('have a picture with their name on it, read a part at a time; other files have their name only', async () => {
    await show(media, 'http://127.0.0.1:1234/abc');
    await vi.waitFor(() => expect(document.querySelectorAll('button.picture')).toHaveLength(2));
    const [movie, report, zip] = cards();
    expect(movie.querySelector('.picture .video-thumb')).not.toBeNull();
    expect(movie.querySelector('.name')?.textContent).toBe('movie.mp4');
    expect(report.querySelector('.picture .pdf-thumb')).not.toBeNull();
    expect(zip.querySelector('.picture')).toBeNull();
    expect(native.clipMedia).toHaveBeenCalledTimes(2);
    // Neither is downloaded for the list
    expect(native.clipImage).not.toHaveBeenCalled();
  });

  it('have their name only while the server gives no parts, and are not asked for one by one', async () => {
    await show(media);
    await vi.waitFor(() => expect(native.clipMedia).toHaveBeenCalled());
    await tick();
    expect(document.querySelector('.picture')).toBeNull();
    expect(cards()[0].querySelector('.file')?.textContent).toContain('movie.mp4');
    expect(native.clipMedia).toHaveBeenCalledTimes(1);
  });

  it('open large when pressed; back closes it, and 保存 saves', async () => {
    vi.mocked(native.clipSave).mockResolvedValue('Download/pinohub-clip/movie.mp4');
    await show(media.slice(0, 1), 'http://127.0.0.1:1234/abc');
    await vi.waitFor(() => expect(document.querySelector('button.picture')).not.toBeNull());
    expect(document.querySelector('.lightbox')).toBeNull();
    document.querySelector<HTMLButtonElement>('button.picture')!.click();
    await tick();
    expect(document.querySelector('.lightbox video')?.getAttribute('src')).toBe('http://127.0.0.1:1234/abc');
    expect(ui.pushLayer).toHaveBeenCalledTimes(1);
    vi.mocked(ui.pushLayer).mock.calls[0][0]();
    await tick();
    expect(document.querySelector('.lightbox')).toBeNull();
    document.querySelector<HTMLButtonElement>('button.picture')!.click();
    await tick();
    document.querySelector<HTMLAnchorElement>('.lightbox-download')!.click();
    await vi.waitFor(() => expect(native.clipSave).toHaveBeenCalledWith('12'));
  });
});

describe('what another app shared', () => {
  it('is its text and files, without their sizes', async () => {
    ui.shared = { text: 'https://example.com', files: [{ name: 'a.jpg', mime: 'image/jpeg', size: 2048 }] };
    await show([]);
    // An empty history, once read
    await vi.waitFor(() => expect(document.body.textContent).toContain('まだありません。'));
    const text = document.body.textContent ?? '';
    expect(text).toContain('https://example.com');
    expect(text).toContain('a.jpg');
    expect(text).not.toContain('KB');
  });
});
