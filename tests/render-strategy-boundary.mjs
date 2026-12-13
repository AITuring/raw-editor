import assert from 'node:assert/strict';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { readSourceModule } from './support/source-module.mjs';

const repoRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
// Split modules (Rust `name/`, TypeScript `Name/` parts, CSS @imports) are read as one source.
const read = (relativePath) => readSourceModule(repoRoot, relativePath);

const previewResolution = read('src/utils/previewResolution.ts');
const imageProcessingHook = read('src/hooks/useImageProcessing.ts');
const slider = read('src/components/ui/Slider.tsx');
const appState = read('src-tauri/src/app_state.rs');
const cacheUtils = read('src-tauri/src/cache_utils.rs');
const imageLoader = read('src-tauri/src/image_loader.rs');
const renderStrategy = read('src-tauri/src/render_strategy.rs');
const lib = read('src-tauri/src/lib.rs');
const gpuProcessing = read('src-tauri/src/gpu_processing.rs');
const exportProcessing = read('src-tauri/src/export_processing.rs');
const exifProcessing = read('src-tauri/src/exif_processing.rs');
const imageProcessing = read('src-tauri/src/image_processing.rs');
const rawProcessing = read('src-tauri/src/raw_processing.rs');
const mainShader = read('src-tauri/src/shaders/shader.wgsl');
const maskGeneration = read('src-tauri/src/mask_generation.rs');
const aiProcessing = read('src-tauri/src/ai_processing.rs');
const aiCommands = read('src-tauri/src/ai_commands.rs');
const adjustmentUtils = read('src-tauri/src/adjustment_utils.rs');
const culling = read('src-tauri/src/culling.rs');
const lensBlur = read('src-tauri/src/lens_blur.rs');
const androidIntegration = read('src-tauri/src/android_integration.rs');
const packageJson = JSON.parse(read('package.json'));

for (const tier of ['rapidPreview', 'halfResolutionEdit', 'fullResolutionRoi', 'fullResolutionExport']) {
  assert.ok(previewResolution.includes(`'${tier}'`), `frontend render contract is missing ${tier}`);
  assert.ok(renderStrategy.includes(`"${tier}"`), `Rust render contract is missing ${tier}`);
}

assert.match(imageProcessingHook, /renderTier: renderPlan\.tier/);
assert.match(imageProcessingHook, /targetResolution: renderPlan\.targetResolution/);
assert.match(
  imageProcessingHook,
  /MAX_PREVIEW_REQUESTS_IN_FLIGHT = 1/,
  'interactive preview IPC must keep only one request in flight',
);
assert.match(
  imageProcessingHook,
  /pendingApplyRef\.current = \{ adjustments: currentAdjustments, dragging, targetRes \}/,
  'interactive and settled previews must share the latest-only request lane',
);
assert.match(slider, /onDragStateChangeRef\.current\(nextIsInteractive\)/);
const sliderDragStart = slider.indexOf('updateDragging(true);');
const sliderDragValueChange = slider.indexOf('onChange({ target: { value: snappedValue } });', sliderDragStart);
assert.ok(
  sliderDragStart >= 0 && sliderDragValueChange > sliderDragStart,
  'slider must notify the preview scheduler before its first drag value change',
);
assert.match(appState, /render_tier: Option<RenderTier>/);
assert.doesNotMatch(
  appState,
  /RangeMaskSourceCache|range_mask_source_cache/,
  'range mask source cache must stay retired; RAW default display is fused on the fly',
);
assert.doesNotMatch(cacheUtils, /range_mask_source_cache/);
assert.doesNotMatch(imageLoader, /range_mask_source_cache/);
assert.doesNotMatch(lib, /range_mask_source_cache/);
assert.match(lib, /resolve_preview_render_tier\(/);
const processPreviewStart = lib.indexOf('fn process_preview_job(');
const processPreviewEnd = lib.indexOf('fn start_analytics_worker(', processPreviewStart);
assert.ok(processPreviewStart >= 0 && processPreviewEnd > processPreviewStart);
const processPreview = lib.slice(processPreviewStart, processPreviewEnd);
assert.match(
  processPreview,
  /let analytics_config = if wants_analytics && !is_interactive/,
  'interactive previews must not compete with full-frame analytics readback',
);
assert.match(processPreview, /device\.poll\(wgpu::PollType::Poll\)/, 'native preview notification must not block');
assert.doesNotMatch(
  processPreview,
  /device\.poll\(wgpu::PollType::Wait/,
  'native preview completion must not wait before presenting the frame',
);
assert.match(renderStrategy, /fullResolutionExport cannot be submitted to the preview worker/);
assert.match(exportProcessing, /RenderTier::FullResolutionExport\.as_str\(\)/);

assert.doesNotMatch(appState, /small_image|interactive_divisor/);
assert.doesNotMatch(lib, /small_preview_base/);
assert.match(lib, /transformed_image_into_arc/);
assert.match(lib, /Arc::ptr_eq/);

assert.match(gpuProcessing, /dummy_mask_view/);
assert.match(gpuProcessing, /MaskTexturePlan::new/);
assert.match(gpuProcessing, /MaskTileUploadPlan::new/);
assert.match(gpuProcessing, /Active Mask Tile Texture Array/);
assert.match(gpuProcessing, /width: mask_plan\.texture_width/);
assert.match(gpuProcessing, /height: mask_plan\.texture_height/);
assert.match(gpuProcessing, /offset: upload\.source_offset_bytes/);
assert.match(gpuProcessing, /queue\.write_texture\(/);
assert.doesNotMatch(gpuProcessing, /mask_texture_data/);
assert.match(maskGeneration, /Option<SharedMaskBitmap>/);
assert.match(maskGeneration, /return Some\(Arc::clone\(img\)\)/);
assert.match(maskGeneration, /cache\.insert\(key, Arc::clone\(img\)/);
assert.match(maskGeneration, /\*final_mask = Some\(sub_bitmap\)/);
assert.match(maskGeneration, /enum TiledSubMaskRasterizer/);
assert.match(maskGeneration, /let Some\(rasterizer\) = TiledSubMaskRasterizer::new\(sub_mask\)/);
assert.match(maskGeneration, /rasterizer\s*\.rasterize\(/);
assert.match(maskGeneration, /"brush"\s*\|\s*"clone"\s*\|\s*"heal"\s*\|\s*"remove-line"\s*\|\s*"reduce-reflection"\s*\|\s*"red-eye"\s*\|\s*"pet-eye"\s*=>/);
assert.match(maskGeneration, /"radial" \| "linear" \| "all" => has_composition/);
assert.match(maskGeneration, /struct GrowFeatherPlan/);
assert.match(maskGeneration, /feather_radius: \(2\.0 \* feather_sigma\)\.ceil\(\) as u32/);
assert.match(maskGeneration, /Self::Color\(parameters\) \| Self::Luminance\(parameters\)/);
assert.match(maskGeneration, /"color" \| "luminance" =>/);
assert.match(maskGeneration, /fn decode_ai_bitmap_from_base64\(/);
assert.match(maskGeneration, /struct TiledAiMaskRasterizer/);
assert.match(maskGeneration, /Ai\(TiledAiMaskRasterizer\)/);
assert.match(maskGeneration, /"ai-subject" \| "ai-foreground" \| "ai-sky" \| "ai-depth" \| "quick-eraser"/);
assert.match(maskGeneration, /fn image_gaussian_blur_radius\(/);
assert.match(maskGeneration, /selection\.apply_blur\(mask\)/);
assert.match(maskGeneration, /let halo = grow_feather\.halo\(\)/);
assert.match(maskGeneration, /tile_x\.saturating_sub\(halo\)/);
assert.match(maskGeneration, /grow_feather\.apply\(&mut tile\)/);
assert.match(maskGeneration, /composite_sub_mask_tile_region\(/);
assert.match(maskGeneration, /step_by\(tile_edge as usize\)/);
assert.match(maskGeneration, /\(expanded_x, expanded_y\)/);
assert.match(maskGeneration, /GPU_TILE_SIZE/);
assert.doesNotMatch(maskGeneration, /return Some\(img\.clone\(\)\)/);
assert.doesNotMatch(mainShader, /get_mask_influence\(i, absolute_coord\)/);
assert.equal(
  [...mainShader.matchAll(/get_mask_influence\(i, id\.xy\)/g)].length,
  4,
  'every mask adjustment pass must sample the uploaded tile with tile-local coordinates',
);
assert.doesNotMatch(gpuProcessing, /processed_pixels\.clone\(\)/);
assert.match(gpuProcessing, /Result<Arc<DynamicImage>, String>/);
assert.match(
  gpuProcessing,
  /if let Some\(pixels\) = clean_pixels \{[\s\S]*?\} else \{\s*Arc::clone\(&shared_image\)/,
  'readback without preview overlays must share the rendered buffer with analytics',
);
assert.match(gpuProcessing, /process_and_stream_rgba_rows/);
assert.match(gpuProcessing, /StreamingExportBufferPlan::new/);
assert.match(gpuProcessing, /reclaim_gpu_resources_after_export/);
assert.match(gpuProcessing, /GpuProcessorTexturePlan::new/);
assert.match(gpuProcessing, /GpuInputUploadPlan::new/);
assert.match(gpuProcessing, /trait GpuInputSource: Sync/);
assert.match(gpuProcessing, /fn write_rgba_f16_band\(/);
assert.match(gpuProcessing, /impl GpuInputSource for GeometryWarpRows/);
assert.doesNotMatch(gpuProcessing, /materialize_cpu_fallback/);
assert.match(gpuProcessing, /context\.limits\.max_texture_dimension_2d/);
assert.match(gpuProcessing, /upload_source_to_texture_bounded/);
assert.match(gpuProcessing, /GPU_INPUT_UPLOAD_BAND_ROWS/);
assert.doesNotMatch(gpuProcessing, /let img_rgba_f16 = to_rgba_f16\(base_image\)/);
// Function slices end at the function's own closing brace: in a split module
// the next item may live in another child file or carry a visibility prefix.
const rgbaF16Start = gpuProcessing.indexOf('fn to_rgba_f16(');
const rgbaF16End = gpuProcessing.indexOf('\n}\n', rgbaF16Start);
assert.ok(rgbaF16Start >= 0 && rgbaF16End > rgbaF16Start);
const rgbaF16Conversion = gpuProcessing.slice(rgbaF16Start, rgbaF16End);
assert.match(rgbaF16Conversion, /DynamicImage::ImageRgb32F\(rgb\)/);
assert.match(rgbaF16Conversion, /DynamicImage::ImageRgba32F\(rgba\)/);
assert.doesNotMatch(rgbaF16Conversion, /let rgba_f32 = img\.to_rgba32f\(\)/);
const rawHandoffStart = rawProcessing.indexOf('fn developed_intermediate_into_dynamic_image(');
const rawHandoffEnd = rawProcessing.indexOf('\n}\n', rawHandoffStart);
assert.ok(rawHandoffStart >= 0 && rawHandoffEnd > rawHandoffStart);
const rawHandoff = rawProcessing.slice(rawHandoffStart, rawHandoffEnd);
assert.match(rawHandoff, /pixels\.into_inner\(\)\.into_flattened\(\)/);
assert.match(rawHandoff, /DynamicImage::ImageRgb32F\(buffer\)/);
assert.doesNotMatch(rawHandoff, /ImageRgba32F/);
const rawEnhancementStart = imageProcessing.indexOf('pub fn remove_raw_artifacts_and_enhance(');
const rawEnhancementEnd = imageProcessing.indexOf('\n}\n', rawEnhancementStart);
assert.ok(rawEnhancementStart >= 0 && rawEnhancementEnd > rawEnhancementStart);
assert.match(imageProcessing.slice(rawEnhancementStart, rawEnhancementEnd), /image\.as_mut_rgb32f\(\)/);
const rawDisplayStart = imageProcessing.indexOf('pub fn apply_cpu_default_raw_processing(');
const rawDisplayEnd = imageProcessing.indexOf('\n}\n', rawDisplayStart);
assert.ok(rawDisplayStart >= 0 && rawDisplayEnd > rawDisplayStart);
assert.match(imageProcessing.slice(rawDisplayStart, rawDisplayEnd), /image\.as_mut_rgb32f\(\)/);
assert.match(imageProcessing, /enum GeometryPixelSource/);
assert.match(imageProcessing, /DynamicImage::ImageRgb32F\(source\) => Self::Rgb32F/);
assert.match(imageProcessing, /DynamicImage::ImageRgba32F\(source\) => Self::Rgba32F/);
assert.match(imageProcessing, /GeometryWarpBufferPlan::new/);
assert.match(imageProcessing, /struct GeometryWarpContext/);
assert.match(imageProcessing, /struct GeometryRowCheckpoints/);
assert.match(imageProcessing, /GEOMETRY_ROW_CHECKPOINT_COLUMNS: u32 = 64/);
assert.match(imageProcessing, /pub struct GeometryWarpRows/);
assert.match(imageProcessing, /pub fn write_rgba16f_row/);
assert.match(imageProcessing, /pub fn write_rgba16f_band/);
assert.match(imageProcessing, /pub struct GeometryWarpSampler/);
assert.match(imageProcessing, /pub fn sample_rgba8_points/);
assert.match(imageProcessing, /GeometrySampleData::Rgba8/);
assert.match(imageProcessing, /GeometrySampleData::Rgba16/);
assert.match(imageProcessing, /GeometrySampleData::Rgba32F/);
assert.match(imageProcessing, /context\s*\.write_rgba32f_row/);
const geometryWarpStart = imageProcessing.indexOf('pub fn warp_image_geometry(');
const geometryWarpEnd = imageProcessing.indexOf('\n}\n', geometryWarpStart);
assert.ok(geometryWarpStart >= 0 && geometryWarpEnd > geometryWarpStart);
assert.doesNotMatch(
  imageProcessing.slice(geometryWarpStart, geometryWarpEnd),
  /image\.to_rgba32f\(\)/,
  'geometry warp must not stage every float source through a complete RGBA32F copy',
);
assert.match(exportProcessing, /enum PreparedExportSource/);
assert.match(exportProcessing, /StreamedGeometry\(Box<GeometryWarpRows/);
assert.match(exportProcessing, /fn can_stream_geometry_output/);
assert.match(exportProcessing, /GeometryWarpRows::try_new_transformed_borrowed/);
assert.match(exportProcessing, /prepared\.source\.gpu_input\(\)/);
assert.match(exportProcessing, /prepare_range_mask_sampler/);
const canStreamGeometryStart = exportProcessing.indexOf('fn can_stream_geometry_output(');
const canStreamGeometryEnd = exportProcessing.indexOf('\nfn prepare_export_render', canStreamGeometryStart);
assert.ok(canStreamGeometryStart >= 0 && canStreamGeometryEnd > canStreamGeometryStart);
assert.doesNotMatch(
  exportProcessing.slice(canStreamGeometryStart, canStreamGeometryEnd),
  /requires_range_source|requires_warped_image/,
  'range masks must not disable streamed geometry output',
);

assert.match(imageProcessing, /pub fn raw_default_display_channel\(/);
assert.match(imageProcessing, /pub fn new_with_raw_display\(/);
assert.match(maskGeneration, /pub trait RangeMaskSource: Sync/);
assert.match(maskGeneration, /impl RangeMaskSource for DynamicImage/);
assert.match(maskGeneration, /impl RangeMaskSource for GeometryWarpSampler/);
assert.match(maskGeneration, /pub fn resolve_range_mask_source_image/);
assert.match(maskGeneration, /pub fn prepare_range_mask_sampler/);
assert.match(maskGeneration, /GeometryWarpSampler::new_with_raw_display/);
assert.match(maskGeneration, /RangeMaskCoordinateMapper/);
assert.match(maskGeneration, /source\.sample_rgba8_points/);
assert.match(maskGeneration, /calculate_geometry_hash\(adjustments\)\.hash/);
assert.doesNotMatch(maskGeneration, /state\.full_warped_cache\.lock\(\)/);
assert.doesNotMatch(maskGeneration, /resolve_warped_image_for_masks|prepare_range_mask_source_image/);

assert.match(lensBlur, /enum LensBlurSource/);
assert.match(lensBlur, /fn select_dof_working_downsample\(/);
assert.match(lensBlur, /MAX_WORKING_PIXELS/);
assert.doesNotMatch(lensBlur, /let orig = buf\.to_vec\(\)/);

assert.match(androidIntegration, /ANDROID_MEDIA_STORE_CHUNK_BYTES: usize = 64 \* 1024/);
assert.match(androidIntegration, /pub fn save_file_to_android_gallery\(/);
assert.match(androidIntegration, /set_byte_array_region/);
assert.doesNotMatch(
  androidIntegration,
  /byte_array_from_slice/,
  'Android MediaStore writes must stream in 64KiB JNI chunks rather than copying the full file onto the JVM heap',
);
assert.doesNotMatch(
  exportProcessing,
  /Android exports do not select the filesystem streaming path/,
  'Android JPEG/PNG/TIFF exports must share the row-streaming pipeline',
);

assert.match(exportProcessing, /supports_streaming_export/);
assert.match(exportProcessing, /encode_streaming_jpeg/);
assert.match(exportProcessing, /encode_streaming_png/);
assert.match(exportProcessing, /encode_streaming_tiff/);
assert.match(exportProcessing, /encode_webp_to_file/);
assert.match(exportProcessing, /write_webp_bytes_to_file/);
assert.match(exportProcessing, /check_webp_encoding_progress/);
assert.match(exportProcessing, /libwebp_sys::WebPEncode/);
assert.match(exportProcessing, /picture\.0\.use_argb = 0/);
assert.match(exportProcessing, /rewrite_webp_icc_bounded/);
assert.match(exportProcessing, /WEBP_OUTPUT_COPY_BUFFER_BYTES: usize = 64 \* 1024/);
assert.match(exportProcessing, /"jpg" \| "jpeg" =>/);
assert.match(exportProcessing, /MozjpegCompressor::new\(MozjpegColorSpace::JCS_EXT_RGBA\)/);
assert.match(exportProcessing, /encoder\.write_scanlines\(rgba_row\)/);
assert.doesNotMatch(exportProcessing, /let mut rgb_row = vec!/);
assert.match(exportProcessing, /set_chroma_sampling_pixel_sizes\(\(1, 1\), \(1, 1\)\)/);
assert.match(exportProcessing, /set_optimize_coding\(false\)/);
assert.match(exportProcessing, /export_metadata_tiff_payload/);
assert.match(exportProcessing, /export_metadata_for_streaming_tiff/);
assert.match(exportProcessing, /write_tiff_metadata_group/);
assert.match(exportProcessing, /TiffTag::ExifDirectory/);
assert.match(exportProcessing, /TiffTag::GpsDirectory/);
assert.match(exportProcessing, /info\.exif_metadata = export_exif/);
assert.doesNotMatch(exifProcessing, /output_format\.to_lowercase\(\) == "tiff"/);
assert.doesNotMatch(exportProcessing, /fs::read\(temporary\.path\(\)\)/);
assert.doesNotMatch(exportProcessing, /\.finish_to\(/);
assert.doesNotMatch(exportProcessing, /zenjpeg/);
assert.match(exportProcessing, /transform_streaming_rgba_rows/);
assert.match(exportProcessing, /StreamingResize::new/);
assert.match(exportProcessing, /prepare_watermark/);
assert.match(exportProcessing, /create_temporary_export/);
assert.match(exportProcessing, /NamedTempFile::new_in\(output_parent\)/);
assert.match(exportProcessing, /temporary\.persist\(output_path\)/);
assert.match(exportProcessing, /final_temporary\.persist\(output_path\)/);
assert.match(exportProcessing, /reclaim_gpu_resources_after_export\(&context/);

const saveImageStart = exportProcessing.indexOf('fn save_image_with_metadata(');
const saveImageEnd = exportProcessing.indexOf('fn supports_streaming_export', saveImageStart);
assert.ok(saveImageStart >= 0 && saveImageEnd > saveImageStart);
const saveImageWithMetadata = exportProcessing.slice(saveImageStart, saveImageEnd);
assert.ok(
  saveImageWithMetadata.indexOf('save_webp_with_bounded_output') <
    saveImageWithMetadata.indexOf('encode_image_to_bytes'),
  'desktop WebP must bypass the complete compressed-memory encoder',
);

const pixels = 9504 * 6336;
const oldEmptyMaskBytes = pixels * 2;
const oldAnalyticsCloneBytes = pixels * 4;
const oldUnchangedRgb32fCloneBytes = pixels * 12;
const oldFullExportRgbaBytes = pixels * 4;
const streamedBandBytes = 9504 * 2048 * 4;
const geometryRgba32fBytes = pixels * 4 * 4;
const rawRgb32fBytes = pixels * 3 * 4;
const gpuRgba16fFullUploadBytes = pixels * 4 * 2;
const gpuRgba16fUploadBandBytes = Math.ceil((9504 * 8) / 256) * 256 * 64;
const rotatedGpuRgba16fUploadBandBytes = Math.ceil((6336 * 8) / 256) * 256 * 64;
const geometryCheckpointBytes = 6336 * Math.ceil(9504 / 64) * 3 * 4;
const rotatedGeometryTransposeBytes = 6336 * 64 * 4 * 2;
const activeMaskFullTextureBytes = pixels;
const activeMaskTileTextureBytes = (2048 + 128 * 2) ** 2;
const maskGenerationTileBytes = 2048 ** 2;
const maxRangeMaskHalo = 63 + 64;
const maxRangeMaskTileBytes = (2048 + maxRangeMaskHalo * 2) ** 2;
const maxAiDepthMaskHalo = 32 + maxRangeMaskHalo;
const maxAiDepthMaskTileBytes = (2048 + maxAiDepthMaskHalo * 2) ** 2;
assert.equal(oldEmptyMaskBytes, 120_434_688);
assert.equal(oldAnalyticsCloneBytes, 240_869_376);
assert.equal(oldUnchangedRgb32fCloneBytes, 722_608_128);
assert.equal(oldFullExportRgbaBytes, 240_869_376);
assert.equal(streamedBandBytes, 77_856_768);
assert.equal(oldFullExportRgbaBytes - streamedBandBytes, 163_012_608);
assert.equal(geometryRgba32fBytes, 963_477_504);
assert.equal(rawRgb32fBytes, 722_608_128);
assert.equal(rawRgb32fBytes + geometryRgba32fBytes, 1_686_085_632);
assert.equal(rawRgb32fBytes + geometryRgba32fBytes - rawRgb32fBytes, geometryRgba32fBytes);
assert.equal(geometryRgba32fBytes - rawRgb32fBytes, 240_869_376);
assert.equal(gpuRgba16fFullUploadBytes, 481_738_752);
assert.equal(gpuRgba16fUploadBandBytes, 4_866_048);
assert.equal(gpuRgba16fFullUploadBytes - gpuRgba16fUploadBandBytes, 476_872_704);
assert.equal(geometryRgba32fBytes + gpuRgba16fUploadBandBytes, 968_343_552);
assert.equal(geometryRgba32fBytes + gpuRgba16fUploadBandBytes - gpuRgba16fUploadBandBytes, geometryRgba32fBytes);
assert.equal(rotatedGpuRgba16fUploadBandBytes, 3_244_032);
assert.equal(geometryCheckpointBytes, 11_328_768);
assert.equal(geometryRgba32fBytes - geometryCheckpointBytes, 952_148_736);
assert.equal(rotatedGeometryTransposeBytes, 3_244_032);
assert.equal(geometryRgba32fBytes * 2 + rotatedGpuRgba16fUploadBandBytes, 1_930_199_040);
assert.equal(rotatedGpuRgba16fUploadBandBytes + geometryCheckpointBytes + rotatedGeometryTransposeBytes, 17_816_832);
assert.equal(activeMaskFullTextureBytes, 60_217_344);
assert.equal(activeMaskTileTextureBytes, 5_308_416);
assert.equal(activeMaskFullTextureBytes - activeMaskTileTextureBytes, 54_908_928);
assert.equal(activeMaskFullTextureBytes * 2 - (activeMaskFullTextureBytes + maskGenerationTileBytes), 56_023_040);
assert.equal(activeMaskFullTextureBytes * 3 - (activeMaskFullTextureBytes + maskGenerationTileBytes * 2), 112_046_080);
assert.equal(maxRangeMaskHalo, 127);
assert.equal(maxRangeMaskTileBytes, 5_299_204);
assert.equal(activeMaskFullTextureBytes * 3 - maxRangeMaskTileBytes * 3, 164_754_420);
assert.equal(maxAiDepthMaskHalo, 159);
assert.equal(maxAiDepthMaskTileBytes, 5_597_956);
assert.equal(activeMaskFullTextureBytes * 3 - maxAiDepthMaskTileBytes * 3, 163_858_164);
assert.match(packageJson.scripts['gpu-mask:check'], /tiled_mask_gpu_sampling/);
assert.match(packageJson.scripts['synthetic-mask:bench'], /synthetic_60mp_mask_cache_ownership/);
assert.match(packageJson.scripts['synthetic-mask-compose:bench'], /synthetic_60mp_mask_composition_scratch/);
assert.match(packageJson.scripts['synthetic-range-mask:bench'], /synthetic_60mp_range_mask_overlap_scratch/);
assert.match(packageJson.scripts['synthetic-range-source:bench'], /synthetic_60mp_range_mask_geometry_source/);
assert.match(packageJson.scripts['synthetic-ai-mask:bench'], /synthetic_60mp_ai_mask_overlap_scratch/);
assert.match(packageJson.scripts['synthetic-raw-handoff:bench'], /synthetic_60mp_raw_rgb_handoff/);
assert.match(packageJson.scripts['synthetic-geometry-output:bench'], /synthetic_60mp_geometry_output/);
assert.match(
  packageJson.scripts['synthetic-orthogonal-geometry-output:bench'],
  /synthetic_60mp_orthogonal_geometry_output/,
);

assert.match(exportProcessing, /composite_patches_on_image_cow/);
assert.match(exportProcessing, /estimate_transformed_dimensions\(/);
assert.match(exportProcessing, /save_webp_with_bounded_output_with_profile/);
assert.match(exportProcessing, /encode_streaming_webp/);
assert.match(exportProcessing, /WebPPictureView/);
assert.match(exportProcessing, /WebPPictureAlloc/);
assert.match(exportProcessing, /WEBP_IMPORT_BAND_ROWS: u32 = 64/);
assert.match(exportProcessing, /WEBP_YUV420A/);
assert.match(exportProcessing, /WEBP_YUV420/);
assert.match(exportProcessing, /StreamedCompositeGeometry\(Box<CompositeGeometryRows/);
assert.match(exportProcessing, /MaskLayerProvider::OnDemandTiled/);
assert.match(exportProcessing, /image\.as_rgba8\(\)/);
assert.match(exportProcessing, /image\.as_rgb8\(\)/);
assert.match(exportProcessing, /"avif" => "image\/avif"/);
assert.match(imageProcessing, /pub struct CompositeGeometryRows/);
assert.match(imageProcessing, /enum DownscaleRgbSource/);
assert.match(imageProcessing, /flip_horizontal_in_place/);
assert.match(imageProcessing, /flip_vertical_in_place/);
assert.match(imageProcessing, /sample_gray_bilinear_zero_border/);
assert.match(adjustmentUtils, /CompositeGeometryRows::new_borrowed/);
assert.match(gpuProcessing, /impl GpuInputSource for CompositeGeometryRows/);
assert.match(gpuProcessing, /pub enum MaskLayerProvider/);
assert.match(gpuProcessing, /OnDemandTiled\(/);
assert.match(gpuProcessing, /rasterize_tile_into/);
assert.match(maskGeneration, /pub struct PreparedMaskLayer/);
assert.match(maskGeneration, /sample_gray_bilinear_clamped/);
assert.match(maskGeneration, /source_dimensions/);
assert.match(lib, /MaskLayerProvider::OnDemandTiled/);
assert.match(lib, /AI_WARPED_PROXY_MAX_EDGE: u32 = 1024/);
assert.match(lib, /pub fn get_cached_ai_warped_preview/);
assert.doesNotMatch(appState, /full_warped_cache/);
assert.doesNotMatch(lib, /full_warped_cache|get_cached_full_warped_image/);
assert.doesNotMatch(aiCommands, /get_cached_full_warped_image/);
assert.match(aiCommands, /get_cached_ai_warped_preview/);
assert.match(aiCommands, /source_width: Some\(/);
assert.match(appState, /patch_cache: Mutex<BudgetedCache<String, serde_json::Value>>/);
assert.match(cacheUtils, /PATCH_CACHE_MAX_BYTES: usize = 64 \* MIB/);
assert.match(aiProcessing, /sam_bounded_decoder_dimensions/);
assert.match(aiProcessing, /run_lama_inpainting_patch/);
assert.match(aiProcessing, /image\.crop_imm\(x0, y0, crop_w, crop_h\)\.into_rgba8\(\)/);
assert.match(aiProcessing, /Rgb32FImage::from_raw\(width, height, acc\)/);
assert.match(culling, /MAX_CULLING_DECODE_THREADS/);
assert.match(imageLoader, /ai_state\.embeddings = None/);
assert.match(imageLoader, /ai_state\.depth_map = None/);

console.log(
  'Validated four render tiers, zero-copy RAW RGB handoff and in-place enhancement, row/band-streamed orthogonal geometry output, on-demand borrowed geometry sampling for range masks, bounded float-to-RGBA16F upload bands, shared CPU mask ownership, bounded programmatic/brush/range/AI mask generation, exact grow/feather/depth halos, tile-local active-mask textures, borrowed float geometry sources, direct JPEG/PNG/TIFF row pipelines, bounded WebP YUVA/file output, in-encoder JPEG/PNG/TIFF EXIF, bounded resize/watermark transforms, CPU-only GPU textures, and export high-water reclamation.',
);
