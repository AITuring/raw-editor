const spotCache = new Map<string, string>();
const MAX_SPOT_DIM = 1024;

function loadImage(url: string): Promise<HTMLImageElement | null> {
  return new Promise((resolve) => {
    const img = new Image();
    img.crossOrigin = 'anonymous';
    img.onload = () => resolve(img);
    img.onerror = () => resolve(null);
    img.src = url;
  });
}

/**
 * Generates a high-contrast black-and-white Sobel edge map (ACR "Visualize Spots")
 * so sensor dust, lint, and hot pixels pop out clearly while retouching.
 */
export async function generateVisualizeSpotsUrl(
  imageUrl: string,
  threshold: number,
): Promise<string | null> {
  if (!imageUrl) return null;
  const clamped = Math.max(0, Math.min(100, Math.round(threshold)));
  const cacheKey = `${imageUrl}::${clamped}`;
  const cached = spotCache.get(cacheKey);
  if (cached) return cached;

  const img = await loadImage(imageUrl);
  if (!img || img.naturalWidth < 4 || img.naturalHeight < 4) return null;

  const scale = Math.min(1, MAX_SPOT_DIM / Math.max(img.naturalWidth, img.naturalHeight));
  const w = Math.max(4, Math.round(img.naturalWidth * scale));
  const h = Math.max(4, Math.round(img.naturalHeight * scale));

  const canvas = document.createElement('canvas');
  canvas.width = w;
  canvas.height = h;
  const ctx = canvas.getContext('2d', { willReadFrequently: true });
  if (!ctx) return null;

  ctx.drawImage(img, 0, 0, w, h);
  const src = ctx.getImageData(0, 0, w, h);
  const data = src.data;
  const luma = new Float32Array(w * h);
  for (let i = 0, p = 0; i < luma.length; i++, p += 4) {
    luma[i] = 0.2126 * data[p] + 0.7152 * data[p + 1] + 0.0722 * data[p + 2];
  }

  const out = ctx.createImageData(w, h);
  const od = out.data;
  // Higher threshold = more sensitive (lower edge cutoff, matching ACR Visualize Spots slider)
  const cutoff = Math.max(2, (100 - clamped) * 0.72 + 2);
  const gain = 255 / Math.max(6, cutoff * 1.4);

  for (let y = 1; y < h - 1; y++) {
    const row = y * w;
    for (let x = 1; x < w - 1; x++) {
      const idx = row + x;
      const gx =
        -luma[idx - w - 1] +
        luma[idx - w + 1] -
        2 * luma[idx - 1] +
        2 * luma[idx + 1] -
        luma[idx + w - 1] +
        luma[idx + w + 1];
      const gy =
        -luma[idx - w - 1] -
        2 * luma[idx - w] -
        luma[idx - w + 1] +
        luma[idx + w - 1] +
        2 * luma[idx + w] +
        luma[idx + w + 1];
      const mag = Math.hypot(gx, gy) * 0.25;
      const v = mag > cutoff * 0.35 ? Math.min(255, Math.round((mag - cutoff * 0.35) * gain)) : 0;
      const p = idx * 4;
      od[p] = v;
      od[p + 1] = v;
      od[p + 2] = v;
      od[p + 3] = 255;
    }
  }

  ctx.putImageData(out, 0, 0);
  const url = canvas.toDataURL('image/png');
  if (spotCache.size > 16) {
    const firstKey = spotCache.keys().next().value;
    if (firstKey) spotCache.delete(firstKey);
  }
  spotCache.set(cacheKey, url);
  return url;
}

/**
 * Samples the grayscale depth value (0-100) from a base64 depth map at normalized (nx, ny).
 */
export async function sampleDepthAtNormalized(
  depthMapDataUrl: string,
  nx: number,
  ny: number,
): Promise<number | null> {
  if (!depthMapDataUrl) return null;
  const img = await loadImage(depthMapDataUrl);
  if (!img || img.naturalWidth < 2 || img.naturalHeight < 2) return null;

  const canvas = document.createElement('canvas');
  canvas.width = img.naturalWidth;
  canvas.height = img.naturalHeight;
  const ctx = canvas.getContext('2d', { willReadFrequently: true });
  if (!ctx) return null;

  ctx.drawImage(img, 0, 0);
  const x = Math.max(0, Math.min(img.naturalWidth - 1, Math.round(nx * (img.naturalWidth - 1))));
  const y = Math.max(0, Math.min(img.naturalHeight - 1, Math.round(ny * (img.naturalHeight - 1))));
  const px = ctx.getImageData(x, y, 1, 1).data;
  const gray = (px[0] + px[1] + px[2]) / 3;
  return Math.round((gray / 255) * 100);
}
