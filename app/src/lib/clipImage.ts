// Putting an image on a PC's clipboard as an image. The webview decodes it (any format it shows),
// and the clipboard plugin takes the pixels.

/** Decodes a `data:` address into RGBA pixels. */
export async function decodeImage(url: string): Promise<{ rgba: Uint8Array; width: number; height: number }> {
  const blob = await (await fetch(url)).blob();
  const bitmap = await createImageBitmap(blob);
  try {
    const canvas = document.createElement('canvas');
    canvas.width = bitmap.width;
    canvas.height = bitmap.height;
    const ctx = canvas.getContext('2d');
    if (!ctx) throw new Error('画像を取得できません');
    ctx.drawImage(bitmap, 0, 0);
    const data = ctx.getImageData(0, 0, bitmap.width, bitmap.height);
    return { rgba: new Uint8Array(data.data.buffer), width: data.width, height: data.height };
  } finally {
    bitmap.close();
  }
}

/** Copies the image at `url` (a `data:` address) to the clipboard as an image. */
export async function copyImage(url: string): Promise<void> {
  const [{ writeImage }, { Image }, pixels] = await Promise.all([
    import('@tauri-apps/plugin-clipboard-manager'),
    import('@tauri-apps/api/image'),
    decodeImage(url),
  ]);
  await writeImage(await Image.new(pixels.rgba, pixels.width, pixels.height));
}
