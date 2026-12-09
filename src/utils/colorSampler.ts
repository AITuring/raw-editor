export interface ColorSample {
  r: number;
  g: number;
  b: number;
  l: number;
  a: number;
  bLab: number;
}

export interface PinnedColorSampler extends ColorSample {
  id: number;
  normX: number;
  normY: number;
}

export function rgbToLab(r8: number, g8: number, b8: number): { l: number; a: number; bLab: number } {
  const srgbToLin = (v: number) => {
    const c = v / 255;
    return c <= 0.04045 ? c / 12.92 : Math.pow((c + 0.055) / 1.055, 2.4);
  };
  const r = srgbToLin(r8);
  const g = srgbToLin(g8);
  const b = srgbToLin(b8);

  const x = (r * 0.4124564 + g * 0.3575761 + b * 0.1804375) / 0.95047;
  const y = r * 0.2126729 + g * 0.7151522 + b * 0.072175;
  const z = (r * 0.0193339 + g * 0.119192 + b * 0.9503041) / 1.08883;

  const f = (t: number) => (t > 0.008856 ? Math.cbrt(t) : 7.787 * t + 16 / 116);
  const fx = f(x);
  const fy = f(y);
  const fz = f(z);

  return {
    l: Math.round(116 * fy - 16),
    a: Math.round(500 * (fx - fy)),
    bLab: Math.round(200 * (fy - fz)),
  };
}

let cachedUrl: string | null = null;
let cachedCanvas: HTMLCanvasElement | null = null;
let cachedCtx: CanvasRenderingContext2D | null = null;
let loadingUrl: string | null = null;

export function prepareSamplerCanvas(url: string | null | undefined): void {
  if (!url || url === cachedUrl || url === loadingUrl) return;
  loadingUrl = url;
  const img = new Image();
  img.crossOrigin = 'anonymous';
  img.onload = () => {
    if (loadingUrl !== url) return;
    const maxDim = 512;
    const scale = Math.min(1, maxDim / Math.max(img.naturalWidth || 1, img.naturalHeight || 1));
    const w = Math.max(1, Math.round((img.naturalWidth || 1) * scale));
    const h = Math.max(1, Math.round((img.naturalHeight || 1) * scale));
    const canvas = cachedCanvas ?? document.createElement('canvas');
    canvas.width = w;
    canvas.height = h;
    const ctx = canvas.getContext('2d', { willReadFrequently: true });
    if (ctx) {
      ctx.drawImage(img, 0, 0, w, h);
      cachedCanvas = canvas;
      cachedCtx = ctx;
      cachedUrl = url;
    }
    loadingUrl = null;
  };
  img.onerror = () => {
    if (loadingUrl === url) loadingUrl = null;
  };
  img.src = url;
}

export function sampleColorAtNormalized(normX: number, normY: number): ColorSample | null {
  if (!cachedCanvas || !cachedCtx) return null;
  const x = Math.min(cachedCanvas.width - 1, Math.max(0, Math.floor(normX * cachedCanvas.width)));
  const y = Math.min(cachedCanvas.height - 1, Math.max(0, Math.floor(normY * cachedCanvas.height)));
  try {
    const pixel = cachedCtx.getImageData(x, y, 1, 1).data;
    const [r, g, b] = [pixel[0], pixel[1], pixel[2]];
    const lab = rgbToLab(r, g, b);
    return { r, g, b, ...lab };
  } catch {
    return null;
  }
}
