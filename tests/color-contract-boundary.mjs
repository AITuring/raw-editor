import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { readSourceModule } from './support/source-module.mjs';

const repoRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
// Split modules (Rust `name/`, TypeScript `Name/` parts, CSS @imports) are read as one source.
const read = (relativePath) => readSourceModule(repoRoot, relativePath);

const failures = [];
const expect = (condition, message) => {
  if (!condition) failures.push(message);
};
const expectIncludes = (source, value, message) => expect(source.includes(value), message);

function functionBody(source, name, label) {
  const match = new RegExp(`\\bfn\\s+${name}\\s*\\(`).exec(source);
  expect(match !== null, `${label}: missing ${name}`);
  if (!match) return '';

  const openingBrace = source.indexOf('{', match.index);
  expect(openingBrace >= 0, `${label}: ${name} has no body`);
  if (openingBrace < 0) return '';

  let depth = 0;
  for (let index = openingBrace; index < source.length; index += 1) {
    if (source[index] === '{') depth += 1;
    if (source[index] === '}') depth -= 1;
    if (depth === 0) return source.slice(openingBrace, index + 1);
  }

  failures.push(`${label}: ${name} has an unterminated body`);
  return '';
}

function collectRustFiles(directory) {
  return fs.readdirSync(directory, { withFileTypes: true }).flatMap((entry) => {
    const absolutePath = path.join(directory, entry.name);
    if (entry.isDirectory()) return collectRustFiles(absolutePath);
    return entry.name.endsWith('.rs') ? [absolutePath] : [];
  });
}

const colorManagement = read('src-tauri/src/color_management.rs');
const rawProcessing = read('src-tauri/src/raw_processing.rs');
const imageLoader = read('src-tauri/src/image_loader.rs');
const imageProcessing = read('src-tauri/src/image_processing.rs');
const rustLib = read('src-tauri/src/lib.rs');
const lutProcessing = read('src-tauri/src/lut_processing.rs');
const fileManagement = read('src-tauri/src/file_management.rs');
const gpuProcessing = read('src-tauri/src/gpu_processing.rs');
const exportProcessing = read('src-tauri/src/export_processing.rs');
const mergedOutputs = read('src-tauri/src/lib/merged_outputs.rs');
const panoramaStitching = read('src-tauri/src/panorama_stitching.rs');
const denoising = read('src-tauri/src/denoising.rs');
const negativeConversion = read('src-tauri/src/negative_conversion.rs');
const styleTransfer = read('src-tauri/src/style_transfer.rs');
const mainShader = read('src-tauri/src/shaders/shader.wgsl');
const flareShader = read('src-tauri/src/shaders/flare.wgsl');
const contractDocument = read('docs/color-pipeline.md');

const rustEotf = functionBody(colorManagement, 'srgb_to_linear_channel', 'canonical CPU transfer');
for (const token of ['max(0.0)', '0.04045', '/ 12.92', 'powf(2.4)']) {
  expectIncludes(rustEotf, token, `canonical CPU EOTF must contain ${token}`);
}

const rustOetf = functionBody(colorManagement, 'linear_to_srgb_channel', 'canonical CPU transfer');
for (const token of ['max(0.0)', '0.003_130_8', '* 12.92', 'powf(1.0 / 2.4)']) {
  expectIncludes(rustOetf, token, `canonical CPU OETF must contain ${token}`);
}

const inputProfileNormalization = functionBody(
  colorManagement,
  'normalize_encoded_rgb_profile_to_srgb',
  'embedded input profile conversion',
);
for (const token of [
  'MAX_EMBEDDED_ICC_BYTES',
  'validate_icc_profile(profile)',
  'ColorProfile::new_from_slice_with_options',
  'apply_rgb_profile_transform_to_srgb',
]) {
  expectIncludes(inputProfileNormalization, token, `embedded input profile conversion must contain ${token}`);
}

const wideTransform = functionBody(colorManagement, 'apply_rgb_profile_transform_to_srgb', 'wide input');
for (const token of [
  'create_in_place_transform_f32',
  'create_transform_f32',
  'CicpColorPrimaries::Bt2020',
  'TransferCharacteristics::Linear',
  'rec2020_linear_to_srgb',
  'encode_extended_channel',
]) {
  expectIncludes(wideTransform, token, 'keep extended channels through input conversion');
}
expect(!wideTransform.includes('channel.clamp(0.0, 1.0)'), 'do not clip wide colors to sRGB on input');

const grayProfileNormalization = functionBody(
  colorManagement,
  'normalize_encoded_gray_profile_to_srgb',
  'embedded gray profile conversion',
);
for (const token of ['inspect_icc_profile_header(profile)', 'IccColorSpace::Gray', 'Layout::Gray', 'Layout::Rgb']) {
  expectIncludes(grayProfileNormalization, token, `embedded gray profile conversion must contain ${token}`);
}

const cicpNormalization = functionBody(
  colorManagement,
  'normalize_encoded_rgb_cicp_to_srgb',
  'CICP-only input conversion',
);
for (const token of ['ColorProfile::new_from_cicp', 'MatrixCoefficients::Identity', 'TransferCharacteristics::Srgb']) {
  expectIncludes(cicpNormalization, token, `CICP-only input conversion must contain ${token}`);
}

const previewEncoder = functionBody(colorManagement, 'srgb_preview_encoder', 'WebView preview encoder');
expectIncludes(
  previewEncoder,
  '.icc_profile(srgb_v4_profile().to_vec())',
  'WebView JPEG previews must embed the bundled sRGB profile',
);
const pngPreviewEncoder = functionBody(colorManagement, 'encode_srgb_png_bytes', 'WebView PNG preview encoder');
expectIncludes(
  pngPreviewEncoder,
  '.set_icc_profile(srgb_v4_profile().to_vec())',
  'WebView PNG previews must embed the bundled sRGB profile',
);
const jpegPreviewEncoder = functionBody(colorManagement, 'encode_srgb_jpeg_bytes', 'WebView JPEG bytes encoder');
expectIncludes(
  jpegPreviewEncoder,
  '.set_icc_profile(srgb_v4_profile().to_vec())',
  'WebView JPEG bytes previews must embed the bundled sRGB profile',
);
const taggedImageSaver = functionBody(colorManagement, 'save_srgb_tagged_image', 'tagged sRGB image saver');
expectIncludes(
  taggedImageSaver,
  '.set_icc_profile(srgb_v4_profile().to_vec())',
  'tagged sRGB image saves must embed the bundled sRGB profile',
);

expectIncludes(gpuProcessing, 'wgpu::TextureFormat::Rgba32Float', 'retain full precision for float exports');
expectIncludes(mainShader, 'if (float_export)', 'keep float export separate from preview dithering');
expectIncludes(exportProcessing, 'transform_float_rows', 'stream float pixels through output processing');

const canonicalPath = path.join(repoRoot, 'src-tauri', 'src', 'color_management.rs');
const transferDefinition = /\bfn\s+(?:srgb_to_linear(?:_channel)?|linear_to_srgb(?:_channel)?)\s*\(/g;
for (const file of collectRustFiles(path.join(repoRoot, 'src-tauri', 'src'))) {
  if (file === canonicalPath) continue;
  const source = fs.readFileSync(file, 'utf8');
  if (transferDefinition.test(source)) {
    failures.push(`${path.relative(repoRoot, file)}: duplicate CPU sRGB transfer definition`);
  }
  transferDefinition.lastIndex = 0;
}

expectIncludes(
  rawProcessing,
  'use crate::color_management::srgb_to_linear_channel;',
  'RAW normalization must use the canonical CPU EOTF',
);
expectIncludes(
  rawProcessing,
  'srgb_to_linear_channel(rescaled.clamp(0.0, 1.0))',
  'LinearRaw gamma mode must decode through the canonical EOTF',
);
expect(!rawProcessing.includes('powf(3.0)'), 'LinearRaw gamma mode must not restore the old exponent 3.0');
expectIncludes(
  rawProcessing,
  'step != ProcessingStep::SRgb',
  'RAW development must stay linear by omitting rawler sRGB encoding',
);

expectIncludes(imageLoader, 'srgb_to_linear_channel', 'image patch LUT must use the canonical CPU EOTF');
expectIncludes(
  imageLoader,
  '*v = srgb_to_linear_channel(i as f32 / 255.0);',
  'image patch LUT must be built from the canonical CPU EOTF',
);
expectIncludes(imageLoader, 'decoder.icc_profile()', 'generic image decoders must expose embedded ICC metadata');
expectIncludes(
  imageLoader,
  'TiffDecoder::new(Cursor::new(bytes))',
  'TIFF ICC metadata must bypass the ImageReader limit-reset regression',
);
expectIncludes(
  imageLoader,
  'normalize_encoded_rgb_profile_to_srgb(encoded_srgb.as_mut(), &profile)',
  'decoded non-RAW pixels must be normalized to encoded sRGB',
);
expectIncludes(
  imageLoader,
  'normalize_encoded_gray_profile_to_srgb(encoded_srgb.as_mut(), &profile)',
  'decoded grayscale images with Gray ICC profiles must be normalized to encoded sRGB',
);
expectIncludes(
  imageLoader,
  'normalize_encoded_rgb_cicp_to_srgb(encoded_srgb.as_mut(), cicp)',
  'CICP-only SDR PNG inputs must be normalized to encoded sRGB',
);
expectIncludes(imageProcessing, 'linear_to_srgb_channel(p[0])', 'RGBA CPU encoding must use the canonical OETF');
expectIncludes(imageProcessing, 'srgb_to_linear_channel(p[0])', 'RGBA CPU decoding must use the canonical EOTF');

const corePreviewEncoderCalls = rustLib.match(/srgb_preview_encoder\(Preset::BaselineFastest\)/g)?.length ?? 0;
expect(corePreviewEncoderCalls >= 6, 'all core JPEG preview paths must use the tagged sRGB encoder');
expect(
  !rustLib.includes('Encoder::new(Preset::BaselineFastest)'),
  'core preview paths must not bypass the tagged sRGB encoder',
);
expectIncludes(
  lutProcessing,
  'srgb_preview_encoder(Preset::BaselineFastest)',
  'LUT swatch previews must embed sRGB ICC',
);
expectIncludes(
  fileManagement,
  'encoder.set_icc_profile(srgb_v4_profile().to_vec())',
  'library thumbnails must embed sRGB ICC',
);
expectIncludes(mergedOutputs, 'encode_srgb_png_bytes(', 'HDR merge previews must embed sRGB ICC');
expectIncludes(mergedOutputs, 'save_srgb_tagged_image(', 'HDR saves must embed sRGB ICC');
expectIncludes(panoramaStitching, 'encode_srgb_png_bytes(', 'legacy panorama previews must embed sRGB ICC');
expectIncludes(panoramaStitching, 'save_srgb_tagged_image(', 'legacy panorama saves must embed sRGB ICC');
expectIncludes(denoising, 'encode_srgb_png_bytes(', 'denoising before/after previews must embed sRGB ICC');
expectIncludes(denoising, 'save_srgb_tagged_image(', 'non-RAW denoising saves must embed sRGB ICC');
expectIncludes(exportProcessing, 'encode_srgb_jpeg_bytes(', 'batch geometry previews must embed sRGB ICC');
expectIncludes(negativeConversion, 'encode_srgb_jpeg_bytes(', 'negative conversion previews must embed sRGB ICC');
expectIncludes(
  negativeConversion,
  'save_srgb_tagged_image(',
  'negative conversion positive exports must embed sRGB ICC',
);
expectIncludes(styleTransfer, 'save_srgb_tagged_image(', 'style transfer PNG/Android exports must embed sRGB ICC');

for (const [source, label] of [
  [mainShader, 'main shader'],
  [flareShader, 'flare shader'],
]) {
  const eotf = functionBody(source, 'srgb_to_linear', label);
  for (const token of ['0.04045', '0.055', '2.4', '12.92']) {
    expectIncludes(eotf, token, `${label} EOTF must contain ${token}`);
  }

  const oetf = functionBody(source, 'linear_to_srgb', label);
  for (const token of ['0.0031308', '0.055', '1.0 / 2.4', '12.92']) {
    expectIncludes(oetf, token, `${label} OETF must contain ${token}`);
  }
}

expect(
  /if \(is_raw == 0u\) \{\s*initial_linear_rgb = srgb_to_linear\(color_from_texture\);\s*\} else \{\s*initial_linear_rgb = color_from_texture;/m.test(
    mainShader,
  ),
  'main shader must decode non-RAW sRGB and keep RAW input linear',
);
expectIncludes(
  mainShader,
  'var output_texture: texture_storage_2d<rgba8unorm, write>;',
  'the default preview shader must output 8-bit unorm display data',
);
expectIncludes(
  mainShader,
  'clamp(final_rgb, vec3<f32>(0.0), vec3<f32>(1.0))',
  'main shader must clamp only at the display/output boundary',
);
expectIncludes(
  gpuProcessing,
  'format: wgpu::TextureFormat::Rgba16Float',
  'GPU upload/intermediate contract must retain float texture storage',
);
expectIncludes(
  gpuProcessing,
  'format: wgpu::TextureFormat::Rgba8Unorm',
  'GPU readback/display contract must retain encoded 8-bit output',
);
expectIncludes(
  gpuProcessing,
  'color_space: wgpu::SurfaceColorSpace::Srgb',
  'native display surface must explicitly request sRGB',
);
expectIncludes(
  exportProcessing,
  'set_icc_profile(srgb_v4_profile().to_vec())',
  'supported exports must embed the bundled sRGB profile',
);

for (const limitation of ['嵌入输入 ICC', '显示器 ICC', 'Sony α7R V']) {
  expectIncludes(contractDocument, limitation, `color pipeline document must retain limitation: ${limitation}`);
}

if (failures.length > 0) {
  console.error('Color pipeline contract violated:');
  for (const failure of [...new Set(failures)].sort()) console.error(`- ${failure}`);
  process.exitCode = 1;
} else {
  console.log(
    'Validated input ICC normalization, tagged previews, CPU/WGSL sRGB transfer, RAW routing, display, and export contracts.',
  );
}
