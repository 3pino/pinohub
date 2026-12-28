// Putting an image on a PC's clipboard as an image. The webview draws it (any format it shows, an SVG
// too: an `<img>` runs no script and loads nothing from outside), and the app puts the pixels there
// (`clip_write_image`: what Pinohub writes is not sent again as a new copy).

/** The long edge an SVG is drawn at when it is smaller (a vector has no pixels of its own: 24 px would be useless). */
export const SVG_MIN_EDGE = 1024;

/** The largest image side the canvas is asked for (browsers fail above this; a drawing stays in proportion). */
const MAX_EDGE = 16384;

/** The size to draw at: the image's own, an SVG enlarged to at least {@link SVG_MIN_EDGE} on its long edge. */
export function targetSize(width: number, height: number, svg: boolean): { width: number; height: number } {
  // An SVG without a size of its own comes out as 0 (or a default box): take a square
  let w = width > 0 ? width : SVG_MIN_EDGE;
  let h = height > 0 ? height : SVG_MIN_EDGE;
  if (svg) {
    const scale = Math.max(1, SVG_MIN_EDGE / Math.max(w, h));
    w *= scale;
    h *= scale;
  }
  const over = Math.max(w, h) / MAX_EDGE;
  if (over > 1) {
    w /= over;
    h /= over;
  }
  return { width: Math.max(1, Math.round(w)), height: Math.max(1, Math.round(h)) };
}

/** Whether a `data:` address is an SVG. */
export const isSvgUrl = (url: string) => /^data:image\/svg\+xml[;,]/i.test(url);

/** Draws a `data:` address into RGBA pixels. */
export async function decodeImage(url: string): Promise<{ rgba: Uint8Array; width: number; height: number }> {
  const img = new Image();
  img.src = url;
  try {
    await img.decode();
  } catch {
    throw new Error('この形式は画像としてコピーできません。保存してください');
  }
  const { width, height } = targetSize(img.naturalWidth, img.naturalHeight, isSvgUrl(url));
  const canvas = document.createElement('canvas');
  canvas.width = width;
  canvas.height = height;
  const ctx = canvas.getContext('2d');
  if (!ctx) throw new Error('画像を取得できません');
  ctx.drawImage(img, 0, 0, width, height);
  const data = ctx.getImageData(0, 0, width, height);
  return { rgba: new Uint8Array(data.data.buffer), width: data.width, height: data.height };
}

/** Copies the image at `url` (a `data:` address) to the clipboard as an image. */
export async function copyImage(url: string): Promise<void> {
  const [{ invoke }, { Image: TauriImage, transformImage }, pixels] = await Promise.all([
    import('@tauri-apps/api/core'),
    import('@tauri-apps/api/image'),
    decodeImage(url),
  ]);
  const image = await TauriImage.new(pixels.rgba, pixels.width, pixels.height);
  try {
    await invoke('clip_write_image', { image: transformImage(image) });
  } finally {
    await image.close();
  }
}
