import assert from 'node:assert/strict';
import test from 'node:test';
import { build } from 'esbuild';

const { outputFiles } = await build({
  stdin: {
    contents: "export * from './src/utils/libraryLayout'; export * from './src/utils/themes';",
    resolveDir: process.cwd(),
  },
  bundle: true,
  format: 'esm',
  write: false,
});
const { getLibraryLayout, THEMES } = await import(
  `data:text/javascript;base64,${Buffer.from(outputFiles[0].contents).toString('base64')}`
);

test('library panels leave room for the grid, toolbar and status bar', () => {
  for (const viewport of [800, 900, 1024, 1280, 1440, 1920]) {
    for (const folders of [0, 48, 200, 320, 600]) {
      for (const context of [null, 48, 200, 368, 600]) {
        const { left, right } = getLibraryLayout(viewport, folders, context);
        const gaps = 16 + (folders ? 8 : 0) + (context ? 8 : 0);
        assert.ok(viewport - gaps - left - right >= 420);
        assert.ok(folders ? left === 48 || left >= 200 : left === 0);
        assert.ok(context ? right >= 280 : right === 0);
      }
    }
  }
});

test('a collapsed Develop rail cannot collapse the export form', () => {
  assert.equal(getLibraryLayout(1280, 320, 48).right, 368);
  assert.equal(getLibraryLayout(800, 320, 368).left, 48);
  assert.equal(getLibraryLayout(800, 320, null).left, 320);
  assert.equal(getLibraryLayout(1280, 320, 368).left, 320);
});

function luminance(color) {
  const [r, g, b] = color.match(/\d+/g).map((value) => {
    const c = Number(value) / 255;
    return c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

for (const { name, cssVariables: palette } of THEMES) {
  test(`${name} keeps small button and secondary text readable`, () => {
    function check(text, surface) {
      const a = luminance(palette[text]);
      const b = luminance(palette[surface]);
      const contrast = (Math.max(a, b) + 0.05) / (Math.min(a, b) + 0.05);
      assert.ok(contrast >= 4.5, `${text} on ${surface} has contrast ${contrast.toFixed(2)}`);
    }
    check('--app-button-text', '--app-accent');
    for (const surface of ['--app-bg-primary', '--app-bg-secondary', '--app-surface', '--app-card-active']) {
      check('--app-text-secondary', surface);
    }
  });
}
