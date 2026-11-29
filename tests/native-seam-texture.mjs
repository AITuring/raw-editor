import assert from 'node:assert/strict';
import { build } from 'esbuild';
globalThis.ImageData = class {
  constructor(data, width, height) {
    Object.assign(this, { data, width, height });
  }
};
const b = await build({ entryPoints: ['src/utils/nativeSeamTexture.ts'], bundle: true, format: 'esm', write: false });
const { examineNativeTexture, summarizeNativeTexture } = await import(
  'data:text/javascript;base64,' + Buffer.from(b.outputFiles[0].contents).toString('base64')
);
function make(pixel) {
  const data = new Uint8ClampedArray(320 * 320 * 4);
  for (let y = 0; y < 320; y++)
    for (let x = 0; x < 320; x++) {
      const v = pixel(x, y);
      data.set([v, v, v, 255], (y * 320 + x) * 4);
    }
  return new ImageData(data, 320, 320);
}
const noise = (x, y) => {
  let z = Math.imul(x + 1, 374761393) ^ Math.imul(y + 1, 668265263);
  z = Math.imul(z ^ (z >>> 13), 1274126177);
  return ((z ^ (z >>> 16)) >>> 0) / 4294967295 - 0.5;
};
const texture = (x, y) => 110 + 12 * noise(x, y) + 4 * Math.sin(y * 0.8);
const check = (fn) => examineNativeTexture(make(fn), 160, 160, [1, 0]);
const same = check(texture);
assert.equal(same.status, 'supported', 'random fibres need not have matching phase');
for (const gain of [0.8, 1, 1.2])
  assert.equal(
    check((x, y) => texture(x, y) * (x < 160 ? 1 : gain)).status,
    'supported',
    'stationary texture across exposure step',
  );
assert.equal(
  check((x, y) => 110 + (x < 160 ? 15 * Math.sin(y * 0.8) : 15 * Math.sin(x * 0.8))).status,
  'inconsistent',
  'changed texture orientation',
);
assert.equal(check(() => 110).status, 'insufficient', 'blank material is not evidence');
assert.equal(
  check((x, y) => (x < 160 ? texture(x, y) : 110)).status,
  'insufficient',
  'missing texture evidence is not confirmation',
);
const image = make(texture);
assert.equal(examineNativeTexture(image, 5, 5, [1, 0]).status, 'insufficient');
assert.equal(summarizeNativeTexture([same, same, same, same]).status, 'supported');
for (const offset of [-4, 4]) {
  const stepped = make((x, y) => texture(x, y) * (x < 160 + offset ? 1 : 1.2));
  assert.equal(
    examineNativeTexture(stepped, 160, 160, [1, 0]).status,
    'supported',
    'position uncertainty must not sample the exposure edge',
  );
  assert.equal(
    examineNativeTexture(stepped, 160, 160, [-2, 0]).status,
    'supported',
    'normal length and sign do not change the texture decision',
  );
}
assert.equal(
  check((x, y) => 100 * Math.exp(x * 0.003 + y * 0.002)).status,
  'insufficient',
  'a smooth local slope is not texture',
);
assert.notEqual(
  check((x, y) => 110 + (texture(x, y) - 110) * (x < 160 ? 1 : 0.2)).status,
  'supported',
  'grain contrast collapse must not pass',
);
assert.equal(examineNativeTexture(image, 160, 160, [NaN, 1]).status, 'insufficient');
const transparent = make(texture);
transparent.data.fill(0);
assert.equal(examineNativeTexture(transparent, 160, 160, [1, 0]).status, 'insufficient');

// BR.6 damage counterexamples: narrow crack (dark/bright), tangential misalignment,
// and seam-band ghosting/double-exposure blur must never pass as 'supported'.
const pureStepped = check((x, y) => texture(x, y) * (x < 160 ? 1 : 1.15));
assert.equal(pureStepped.status, 'supported');
assert.equal(pureStepped.damageFlags, undefined, 'pure exposure step must raise no damage flags');

const darkCrack = check((x, y) => {
  const base = texture(x, y) * (x < 160 ? 1 : 1.15);
  return Math.abs(x - 160) <= 1 ? base * 0.72 : base;
});
assert.equal(darkCrack.status, 'inconsistent', 'narrow dark crack on seam must be inconsistent');
assert.ok(darkCrack.damageFlags?.includes('narrow_crack'), JSON.stringify(darkCrack));

const brightCrack = check((x, y) => {
  const base = texture(x, y) * (x < 160 ? 1 : 1.12);
  return Math.abs(x - 160) <= 1 ? Math.min(235, base * 1.35) : base;
});
assert.equal(brightCrack.status, 'inconsistent', 'narrow bright crack/gap on seam must be inconsistent');
assert.ok(brightCrack.damageFlags?.includes('narrow_crack'), JSON.stringify(brightCrack));

// Tangential misalignment: structured brush strokes crossing the seam shifted by 6px on the right,
// while the exact same strokes unshifted across an exposure step stay supported with zero flags.
const strokeField = (x, y) => {
  const strokes = 26 * Math.sin(y * 0.14) + 18 * Math.cos(y * 0.27 + 0.5) + 14 * Math.sin(y * 0.41 + 1.1);
  return 115 + 10 * noise(x, y) + strokes;
};
const alignedStrokes = check((x, y) => strokeField(x, y) * (x < 160 ? 1 : 1.12));
assert.equal(alignedStrokes.status, 'supported', 'aligned brush strokes across exposure step stay supported');
assert.equal(alignedStrokes.damageFlags, undefined, JSON.stringify(alignedStrokes));
const misaligned = check((x, y) => (x < 160 ? strokeField(x, y) : strokeField(x, y - 6) * 1.12));
assert.equal(misaligned.status, 'inconsistent', 'tangential stroke misalignment must be inconsistent');
assert.ok(misaligned.damageFlags?.includes('misalignment'), JSON.stringify(misaligned));

// Seam-zone ghosting (50/50 double-exposure blend) and localized 3x3 seam blur inside |n| <= 8..10.
const ghosted = check((x, y) => {
  const base = texture(x, y);
  if (Math.abs(x - 160) <= 10) {
    return 0.5 * base + 0.5 * texture(x + 5, y + 7);
  }
  return base * (x < 160 ? 1 : 1.12);
});
assert.equal(ghosted.status, 'inconsistent', 'seam-band 50/50 ghosting blend must be inconsistent');
assert.ok(ghosted.damageFlags?.includes('ghosting_or_blur'), JSON.stringify(ghosted));

const blurred = check((x, y) => {
  if (Math.abs(x - 160) <= 8) {
    let sum = 0;
    for (let dy = -1; dy <= 1; dy++) for (let dx = -1; dx <= 1; dx++) sum += texture(x + dx, y + dy);
    return sum / 9;
  }
  return texture(x, y) * (x < 160 ? 1 : 1.12);
});
assert.equal(blurred.status, 'inconsistent', 'seam-band local blur must be inconsistent');
assert.ok(blurred.damageFlags?.includes('ghosting_or_blur'), JSON.stringify(blurred));

// Summary propagation: damaged samples must not summarize as supported.
const damagedSummary = summarizeNativeTexture([darkCrack, misaligned, ghosted, pureStepped]);
assert.equal(damagedSummary.status, 'inconsistent');
assert.ok(damagedSummary.damageFlags?.includes('narrow_crack'));
assert.ok(damagedSummary.damageFlags?.includes('misalignment'));
assert.ok(damagedSummary.damageFlags?.includes('ghosting_or_blur'));

console.log(
  'native texture controls: stochastic fibres, gain invariance, orientation, missing support, and BR.6 damage counterexamples passed',
);
