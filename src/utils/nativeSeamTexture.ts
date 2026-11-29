import type { TextureStatus } from './seamTexture';

export type SeamDamageFlag = 'narrow_crack' | 'misalignment' | 'ghosting_or_blur';

export interface NativeTextureEvidence {
  status: TextureStatus;
  crossDifference: number;
  sameSideDifference: number;
  excessDifference: number;
  scales: number;
  /** Spatially separate tangent bands used for the decision. */
  bands?: number;
  supportedBands?: number;
  inconsistentBands?: number;
  /** Explicit physical/geometric seam artifacts detected on native pixels. */
  damageFlags?: SeamDamageFlag[];
  /** No resampling: all distances below are in original source pixels. */
  nativePixels: true;
}
const median = (a: number[]) => [...a].sort((x, y) => x - y)[Math.floor(a.length / 2)] ?? 0;
const mean = (a: number[]) => a.reduce((sum, v) => sum + v, 0) / a.length;
const correlation = (a: number[], b: number[]) => {
  const ma = mean(a),
    mb = mean(b);
  let aa = 0,
    bb = 0,
    ab = 0;
  for (let i = 0; i < a.length; i++) {
    const x = a[i] - ma,
      y = b[i] - mb;
    aa += x * x;
    bb += y * y;
    ab += x * y;
  }
  return aa * bb > 1e-12 ? ab / Math.sqrt(aa * bb) : 0;
};
interface Descriptor {
  energy: number;
  bins: number[];
}

interface BandDamageCheck {
  narrowCrack: boolean;
  misalignShift: number | null;
  ghostingOrBlur: boolean;
}

/** Exposure-invariant damage guards evaluated on the same native tangent band:
 * - narrow_crack: non-monotonic dip/peak inside |n| <= 4 outside both plateaus
 *   (zero response on any pure monotonic exposure step, even shifted ±4px).
 * - misalignment: strong tangential derivative correlation at a non-zero shift
 *   that exceeds both zero-shift alignment and same-side periodic autocorrelation
 *   (zero response on random silk, aligned strokes, and unshifted periodic weaves).
 * - ghosting_or_blur: collapse of exposure-invariant 1-pixel gradient energy
 *   inside the seam blend zone relative to stationary outer controls. */
function examineBandDamage(
  light: (x: number, y: number) => number | null,
  cx: number,
  cy: number,
  nx: number,
  ny: number,
  tx: number,
  ty: number,
): BandDamageCheck {
  const result: BandDamageCheck = { narrowCrack: false, misalignShift: null, ghostingOrBlur: false };

  // 1. Narrow crack / ridge guard via tangent-averaged normal profile.
  const profileMean = (n: number): number | null => {
    const vals: number[] = [];
    for (let t = -20; t <= 20; t += 2) {
      const v = light(cx + n * nx + t * tx, cy + n * ny + t * ty);
      if (v !== null) vals.push(v);
    }
    if (vals.length < 16) return null;
    vals.sort((a, b) => a - b);
    const trim = Math.floor(vals.length * 0.15);
    return mean(vals.slice(trim, vals.length - trim));
  };
  const ridgeExcursionAt = (centerN: number): number | null => {
    const leftPlateau: number[] = [],
      rightPlateau: number[] = [],
      core: number[] = [];
    for (let k = -14; k <= -7; k++) {
      const v = profileMean(centerN + k);
      if (v === null) return null;
      leftPlateau.push(v);
    }
    for (let k = 7; k <= 14; k++) {
      const v = profileMean(centerN + k);
      if (v === null) return null;
      rightPlateau.push(v);
    }
    for (let k = -4; k <= 4; k++) {
      const v = profileMean(centerN + k);
      if (v === null) return null;
      core.push(v);
    }
    const leftMean = mean(leftPlateau),
      rightMean = mean(rightPlateau);
    const lo = Math.min(leftMean, rightMean),
      hi = Math.max(leftMean, rightMean);
    let maxExcursion = 0;
    for (const v of core) {
      const exc = Math.max(0, lo - v, v - hi);
      if (exc > maxExcursion) maxExcursion = exc;
    }
    return maxExcursion;
  };
  const seamExc = ridgeExcursionAt(0);
  const leftCtrlExc = ridgeExcursionAt(-48);
  const rightCtrlExc = ridgeExcursionAt(48);
  if (seamExc !== null && leftCtrlExc !== null && rightCtrlExc !== null) {
    const ctrlExc = Math.max(leftCtrlExc, rightCtrlExc);
    if (seamExc > Math.max(0.06, ctrlExc * 2.5 + 0.03)) {
      result.narrowCrack = true;
    }
  }

  // 2. Tangential misalignment guard across left [-12..-6] vs right [+6..+12].
  // Comparing against both zero-shift correlation and same-side autocorrelation
  // prevents periodic silk warp/weft weaves from triggering false misalignments.
  const halfT = 36;
  const leftStrip: number[] = [],
    rightStrip: number[] = [];
  let stripValid = true;
  for (let t = -halfT; t <= halfT; t++) {
    let ls = 0,
      lc = 0,
      rs = 0,
      rc = 0;
    for (let n = 6; n <= 12; n++) {
      const lv = light(cx - n * nx + t * tx, cy - n * ny + t * ty);
      const rv = light(cx + n * nx + t * tx, cy + n * ny + t * ty);
      if (lv !== null) {
        ls += lv;
        lc++;
      }
      if (rv !== null) {
        rs += rv;
        rc++;
      }
    }
    if (lc < 5 || rc < 5) {
      stripValid = false;
      break;
    }
    leftStrip.push(ls / lc);
    rightStrip.push(rs / rc);
  }
  if (stripValid) {
    const dl = leftStrip.slice(1).map((v, i) => v - leftStrip[i]);
    const dr = rightStrip.slice(1).map((v, i) => v - rightStrip[i]);
    const windowRadius = 18;
    const mid = Math.floor(dl.length / 2);
    const leftWin = dl.slice(mid - windowRadius, mid + windowRadius);
    const rightWin0 = dr.slice(mid - windowRadius, mid + windowRadius);
    const energyL = leftWin.reduce((s, v) => s + v * v, 0) / leftWin.length;
    const energyR = rightWin0.reduce((s, v) => s + v * v, 0) / rightWin0.length;
    if (Math.min(energyL, energyR) >= 0.00015) {
      const corr0 = correlation(leftWin, rightWin0);
      let bestShiftCorr = -1;
      let bestShift = 0;
      let bestMargin = -2;
      for (let shift = -14; shift <= 14; shift++) {
        if (Math.abs(shift) < 3) continue;
        const rightShifted = dr.slice(mid - windowRadius + shift, mid + windowRadius + shift);
        const leftShifted = dl.slice(mid - windowRadius + shift, mid + windowRadius + shift);
        if (rightShifted.length !== leftWin.length || leftShifted.length !== leftWin.length) continue;
        const c = correlation(leftWin, rightShifted);
        const selfPeriodic = Math.max(correlation(leftWin, leftShifted), correlation(rightWin0, rightShifted));
        const margin = c - Math.max(corr0, selfPeriodic);
        if (c > bestShiftCorr) {
          bestShiftCorr = c;
          bestShift = shift;
          bestMargin = margin;
        }
      }
      if (bestShiftCorr > 0.72 && bestMargin > 0.28) {
        result.misalignShift = bestShift;
      }
    }
  }

  // 3. Seam-band ghosting / double-exposure blur guard via exposure-invariant
  // 1-pixel tangential (|n| in [2..8]) and step-safe outer normal (|n| in [6..10])
  // gradient energy compared against stationary outer controls around ±48.
  const directionalEnergy = (offsets: number[], axis: 't' | 'n'): number | null => {
    const vals: number[] = [];
    for (let t = -24; t <= 23; t++) {
      for (const n of offsets) {
        const a = light(cx + n * nx + t * tx, cy + n * ny + t * ty);
        const b =
          axis === 't'
            ? light(cx + n * nx + (t + 1) * tx, cy + n * ny + (t + 1) * ty)
            : light(cx + (n + 1) * nx + t * tx, cy + (n + 1) * ny + t * ty);
        if (a === null || b === null) continue;
        const d = b - a;
        vals.push(d * d);
      }
    }
    if (vals.length < 200) return null;
    vals.sort((a, b) => a - b);
    const cap = vals[Math.floor(vals.length * 0.75)];
    return vals.reduce((s, v) => s + Math.min(v, cap), 0) / vals.length;
  };
  const ratioIfStationary = (seamE: number | null, leftE: number | null, rightE: number | null): number | null => {
    if (seamE === null || leftE === null || rightE === null) return null;
    const minCtrl = Math.min(leftE, rightE);
    const maxCtrl = Math.max(leftE, rightE);
    if (minCtrl < 0.00008 || minCtrl / maxCtrl < 0.65) return null;
    return seamE / ((leftE + rightE) * 0.5);
  };
  const rGt = ratioIfStationary(
    directionalEnergy([-8, -7, -6, -5, -4, -3, -2, 2, 3, 4, 5, 6, 7, 8], 't'),
    directionalEnergy([-55, -54, -53, -52, -51, -50, -49, -48, -47, -46, -45, -44, -43, -42], 't'),
    directionalEnergy([42, 43, 44, 45, 46, 47, 48, 49, 50, 51, 52, 53, 54, 55], 't'),
  );
  const rGn = ratioIfStationary(
    directionalEnergy([-10, -9, -8, -7, 6, 7, 8, 9], 'n'),
    directionalEnergy([-53, -52, -51, -50, -49, -48, -47, -46], 'n'),
    directionalEnergy([45, 46, 47, 48, 49, 50, 51, 52], 'n'),
  );
  if ((rGt !== null && rGt < 0.6) || (rGn !== null && rGn < 0.6)) {
    result.ghostingOrBlur = true;
  }

  return result;
}

interface BandEvidence extends NativeTextureEvidence {
  damage: BandDamageCheck;
}

/** Distributional descriptors deliberately do not require adjacent random fibres
 * to have the same phase. Compare equally spaced within-side controls instead. */
function examineBand(image: ImageData, cx: number, cy: number, normal: [number, number]): BandEvidence {
  const length = Math.hypot(...normal),
    nx = normal[0] / length,
    ny = normal[1] / length,
    tx = -ny,
    ty = nx;
  const emptyDamage: BandDamageCheck = { narrowCrack: false, misalignShift: null, ghostingOrBlur: false };
  const empty: BandEvidence = {
    status: 'insufficient',
    crossDifference: 0,
    sameSideDifference: 0,
    excessDifference: 0,
    scales: 0,
    nativePixels: true,
    damage: emptyDamage,
  };
  if (!length) return empty;
  const light = (x: number, y: number) => {
    x = Math.round(x);
    y = Math.round(y);
    if (x < 0 || y < 0 || x >= image.width || y >= image.height) return null;
    const i = (y * image.width + x) * 4;
    const l = 0.2126 * image.data[i] + 0.7152 * image.data[i + 1] + 0.0722 * image.data[i + 2];
    return image.data[i + 3] >= 250 && l > 12 && l < 240 ? Math.log2(l) : null;
  };
  const descriptor = (offset: number, scale: number): Descriptor | null => {
    const bins = new Array<number>(8).fill(0);
    let energy = 0,
      count = 0;
    const derivatives: { gn: number; gt: number }[] = [];
    for (let t = -24; t <= 24; t += 2)
      for (let n = -6; n <= 6; n++) {
        const x = cx + (offset + n) * nx + t * tx,
          y = cy + (offset + n) * ny + t * ty;
        const a = light(x - scale * nx, y - scale * ny),
          b = light(x + scale * nx, y + scale * ny);
        const c = light(x - scale * tx, y - scale * ty),
          d = light(x + scale * tx, y + scale * ty);
        if (a === null || b === null || c === null || d === null) continue;
        const gn = (b - a) / (2 * scale),
          gt = (d - c) / (2 * scale);
        count++;
        derivatives.push({ gn, gt });
      }
    if (count < 260) return null;
    // A local ink/shading slope is not the material texture. Remove a robust
    // plane before comparing the residual grain on either side.
    const trendN = median(derivatives.map((g) => g.gn)),
      trendT = median(derivatives.map((g) => g.gt));
    const gradients = derivatives.map((g) => {
      const gn = g.gn - trendN,
        gt = g.gt - trendT;
      const angle = (Math.atan2(gt, gn) + Math.PI) % Math.PI;
      return { e: gn * gn + gt * gt, bin: Math.min(7, Math.floor((angle / Math.PI) * 8)) };
    });
    // Limit the influence of sparse ink contours while retaining the material's
    // gradient distribution. A blank block still has zero energy.
    const cap = gradients.map((g) => g.e).sort((a, b) => a - b)[Math.floor(gradients.length * 0.75)];
    for (const g of gradients) {
      const e = Math.min(g.e, cap);
      energy += e;
      bins[g.bin] += e;
    }
    return { energy: energy / count, bins: bins.map((v) => v / Math.max(1e-12, energy)) };
  };
  const distance = (a: Descriptor, b: Descriptor) =>
    Math.abs(Math.log2(Math.max(a.energy, 1e-8) / Math.max(b.energy, 1e-8))) +
    a.bins.reduce((s, v, i) => s + Math.abs(v - b.bins[i]), 0);
  const crosses: number[] = [],
    baselines: number[] = [],
    votes: TextureStatus[] = [];
  for (const scale of [1, 2, 4]) {
    // Cross seam pair and both control pairs have equal 32-pixel spacing.
    const blocks = [-80, -48, -16, 16, 48, 80].map((n) => descriptor(n, scale));
    if (blocks.some((v) => !v)) continue;
    const b = blocks as Descriptor[];
    // Derivatives were divided by the sampling distance above. Compare a
    // fixed contrast floor in intensity-difference units, not derivative units.
    if (b.some((v) => v.energy * scale * scale < 0.000015)) continue;
    const control = [distance(b[0], b[1]), distance(b[1], b[2]), distance(b[3], b[4]), distance(b[4], b[5])];
    const baseline = median(control),
      cross = distance(b[2], b[3]);
    crosses.push(cross);
    baselines.push(baseline);
    // Heterogeneous controls cannot establish a useful reference distribution.
    if (Math.max(...control) > 2.5 || baseline > 1.3) votes.push('insufficient');
    else if (cross > Math.max(...control) + 0.8) votes.push('inconsistent');
    else if (cross <= Math.max(...control) + 0.25) votes.push('supported');
    else votes.push('insufficient');
  }
  const damage = examineBandDamage(light, cx, cy, nx, ny, tx, ty);
  const status: TextureStatus =
    votes.filter((v) => v === 'inconsistent').length >= 2
      ? 'inconsistent'
      : votes.filter((v) => v === 'supported').length >= 2
        ? 'supported'
        : 'insufficient';
  return {
    ...empty,
    status,
    crossDifference: median(crosses),
    sameSideDifference: median(baselines),
    excessDifference: median(crosses.map((v, i) => v - baselines[i])),
    scales: votes.length,
    damage,
  };
}

/** Replicate the cross/same-side comparison along the seam. Spatially separate
 * bands reduce dependence on a single brush stroke; none is chosen for having
 * the best cross-seam score. Shorter normal distances keep controls local. */
export function examineNativeTexture(
  image: ImageData,
  cx: number,
  cy: number,
  normal: [number, number],
): NativeTextureEvidence {
  const length = Math.hypot(...normal);
  const empty: NativeTextureEvidence = {
    status: 'insufficient',
    crossDifference: 0,
    sameSideDifference: 0,
    excessDifference: 0,
    scales: 0,
    nativePixels: true,
    bands: 0,
    supportedBands: 0,
    inconsistentBands: 0,
  };
  if (!Number.isFinite(length) || !length) return empty;
  const tx = -normal[1] / length,
    ty = normal[0] / length;
  const bands = [-168, -112, -56, 0, 56, 112, 168].map((t) => examineBand(image, cx + t * tx, cy + t * ty, normal));
  const supported = bands.filter((b) => b.status === 'supported').length;
  const inconsistent = bands.filter((b) => b.status === 'inconsistent').length;
  const informative = bands.filter((b) => b.scales >= 2);
  const crackBands = bands.filter((b) => b.damage.narrowCrack).length;
  const misalignShifts = bands.map((b) => b.damage.misalignShift).filter((s): s is number => s !== null);
  const hasConsistentMisalignment = misalignShifts.some(
    (shift) => misalignShifts.filter((other) => Math.abs(other - shift) <= 2).length >= 2,
  );
  const ghostBands = bands.filter((b) => b.damage.ghostingOrBlur).length;
  const damageFlags: SeamDamageFlag[] = [];
  if (crackBands >= 3) damageFlags.push('narrow_crack');
  if (hasConsistentMisalignment) damageFlags.push('misalignment');
  if (ghostBands >= 3) damageFlags.push('ghosting_or_blur');
  const status: TextureStatus =
    damageFlags.length > 0 || inconsistent >= 3
      ? 'inconsistent'
      : supported >= 5 && inconsistent === 0
        ? 'supported'
        : 'insufficient';
  return {
    ...empty,
    status,
    crossDifference: median(informative.map((b) => b.crossDifference)),
    sameSideDifference: median(informative.map((b) => b.sameSideDifference)),
    excessDifference: median(informative.map((b) => b.excessDifference)),
    scales: informative.length >= 5 ? Math.min(...informative.map((b) => b.scales)) : 0,
    bands: informative.length,
    supportedBands: supported,
    inconsistentBands: inconsistent,
    ...(damageFlags.length > 0 ? { damageFlags } : {}),
  };
}

export function summarizeNativeTexture(samples: NativeTextureEvidence[]): NativeTextureEvidence {
  const informative = samples.filter((s) => s.scales >= 2);
  const supported = samples.filter((s) => s.status === 'supported').length;
  const inconsistent = samples.filter((s) => s.status === 'inconsistent').length;
  const damageFlags = [...new Set(samples.flatMap((s) => s.damageFlags ?? []))] as SeamDamageFlag[];
  return {
    status:
      samples.length >= 4 && inconsistent / samples.length >= 0.45
        ? 'inconsistent'
        : samples.length >= 4 && supported / samples.length >= 0.65
          ? 'supported'
          : 'insufficient',
    crossDifference: median(informative.map((s) => s.crossDifference)),
    sameSideDifference: median(informative.map((s) => s.sameSideDifference)),
    excessDifference: median(informative.map((s) => s.excessDifference)),
    scales: informative.length,
    ...(damageFlags.length > 0 ? { damageFlags } : {}),
    nativePixels: true,
  };
}
