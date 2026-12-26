# V27 第九轮：α7R V 剥离诊断与实测传感器噪声先验透传验证

2026-12-26，Apple Silicon macOS。默认版本继续保持 [V26](four-camera-v26.md)，V1–V26 输出逐比特零变动。本记录归档两阶段工作：
1. 针对 [V27 第七轮](four-camera-v27-projection.md) 中反复出现粗尺度 NRMSE 退步的 5 张 Sony α7R V 裁片（`DSC02993`、`DSC00820`、`DSC08355`、`DSC01950`、`DSC00387`），通过 `#[cfg(test)]` 剥离测试 `v27_a7rv_five_crops_noise_vs_direction_ablation` 分离局部噪声估计与方向判断的影响；
2. 将 Bayer 阶段 `Noise::measured` 实测得到的传感器读出/散粒噪声先验（`SensorNoisePrior`）透传至 V27 空间细化（CPU [spatial.rs](../../src-tauri/src/image_processing/raw_enhance/spatial.rs) 与 Metal [detail.metal](../../src-tauri/src/image_processing/raw_enhance/detail.metal) 保持零比特差异），并在 **42 张低感四方向重采样**、**全套合成方向/弯曲/平坦暗场测试**及 **34 张四机型高感真实 RAW 实拍**上完成验证。

---

## 一、5 张 α7R V 重复退步裁片：噪声估计 vs 方向判断剥离（40 组方向 × ISO）

### `Profile::estimate` 分箱拒收实测证据

`adaptive.rs` 原 `Profile::estimate` 使用机身无关先验 `0.000004 + 0.00085 * m`，并规定 `!(0.12..1.8).contains(&power)` 时拒收该亮度分箱并回退至 `1.0`，最终比例夹紧到 `[0.55, 1.45]`。在 60MP α7R V（散粒噪声斜率 `0.00210`，约为通用先验的 2.47 倍）上：

- `DSC02993` ISO 2500：`raw_power = [1.47, 1.84, 4.81, 8.48, 16.83, NaN, NaN]` → `0.006` 以上分箱全部因 `>= 1.8` 被拒收并回退为 `1.0`。
- `DSC08355` ISO 2500：`raw_power = [NaN, NaN, 2.18, 2.31, 2.72, NaN, 4.39]` → **全部 7 个分箱被拒收**，退化为 `[1.0; 7]`。
- `DSC00820` / `DSC01950` / `DSC00387` ISO 2500：中暗部分箱在 `1.15–1.80` 处触顶夹紧 `1.45`，更高亮度分箱（`1.87–3.95`）直接回退 `1.0`。

### 8 组对照与剥离结果（40 组方向 × ISO 配对）

| 实验组 | 说明 | 粗尺度 NRMSE 优于 V26 | 粗尺度均差 ΔNRMSE | 粗尺度反差更近 1.0 | 细尺度 NRMSE 优于 V26 | 细尺度均差 ΔNRMSE |
| :--- | :--- | ---: | ---: | ---: | ---: | ---: |
| **`v27_prior`（第九轮）** | **接入实测 `SensorNoisePrior` 的生产 V27** | **22/40 (55.0%)** | **`-0.000548`** | **28/40** | **32/32** | **`-0.009791`** |
| `v27_round8`（第八轮） | 未透传传感器先验的上一版 V27 | 17/40 (42.5%) | `+0.000568` | **28/40** | 32/32 | `-0.008117` |
| `noise_1.0` | 禁用 `Profile`（固定 `v27_ratio = 1.0`） | 6/40 (15.0%) | `+0.007895` | 24/40 | 7/32 | `+0.007128` |
| `unclamped_prof` | 全局（含 V23–V26 段）放宽 `Profile` 上限 | 37/40 (92.5%) | `-0.006372` | 26/40 | 32/32 | `-0.020750` |
| `noise_2.0` | 固定 `v27_ratio = 2.0` | 40/40 (100.0%) | `-0.011286` | 21/40 | 32/32 | `-0.033989` |
| `no_dir_recov` | 置零 V27 方向恢复项 | 40/40 (100.0%) | `-0.010859` | 21/40 | 32/32 | `-0.011508` |
| `no_coarse_ov` | 置零第八轮粗尺度过冲保护（`broad`） | 3/40 (7.5%) | `+0.000903` | 18/40 | 32/32 | `-0.008747` |
| `noise2_nodir` | `v27_ratio = 2.0` 与置零方向恢复叠加 | 40/40 (100.0%) | `-0.021638` | 21/40 | 32/32 | `-0.035711` |

> 注：若将 `Profile` 的先验放宽直接套用到 V23–V26 基础段（如 `unclamped_prof`），会在 `v27_curved_shadow_response`（Z 7II / α7R V `10%` 低反差弯曲暗纹）上因 V23 `0.44 * texture_gain` 下降而损失 `> 0.003` 的弯曲细线反差。因此第九轮保持 V23–V26 段 `profile` 与 V26 完全一致，仅在 V27 阶段注入 `v27_profile`（`Profile::estimate_with_prior`），将先验超额比例 `excess_gate` 精准作用于方向判定分母、全向噪团峰 `radial_peak` 与粗尺度过冲抑制 `broad`。在零损失反差胜率（保持 **28/40**）且通过全部弯曲暗纹约束的前提下，5 张 α7R V 裁片的平均粗尺度 ΔNRMSE 由 `+0.000568`（净退步）翻转为 **`-0.000548`（净优于 V26）**。

---

## 二、实测传感器噪声先验透传架构与 CPU/Metal 逐比特等价

1. **全链路透传**：`bayer::develop` 在 `neural::prefilter`（`version >= 18 && iso > 1600`）中调用 `Noise::measured` 拟合真实 CFA 绿通道读出与散粒方差，折算为 ISO 6400 基准的 `SensorNoisePrior { read, shot }`（通用默认先验精确对应 `0.000004` 与 `0.00085`），经 `SensorOutput` → `SensorEnhancement` → `enhance_sensor_rgb_with_prior` → `bands::enhance` 传入 `spatial::refine` 与 `metal::Detail`（`Params.v27_profile`）。
2. **真机 Metal 逐比特等价**：
   - 单元测试 `metal_detail_matches_legacy_recipes_and_skips_experimental`（覆盖 V19–V28 及 `prior = None` / `Some(α7R V 0.00210)`）与 `metal_rgb_matches_cpu` 全部 `diff = 0` 通过；
   - 桌面隔离包全分辨率四机型高感导出（`tests/desktop/full-size.py output/batch-check/ui --process-version 27 --high-iso` vs `--cpu-rgb`）：**4/4 张 JPEG SHA-256 逐字节完全一致**，总耗时由 `30.655 s`（CPU）降至 **`11.041 s`**（Metal），CPU 时间由 `136.097 s` 降至 `24.058 s`（节省 5.66×），峰值 RSS **2.419 GiB**。

---

## 三、42 张低感裁片四方向重采样全量验证

在同一套 42 张低感真实 RAW 中心 `640 × 640` 裁片（23 张 α7R V、12 张 Z 7II、7 张 α7 IV）上，对比第八轮与第九轮：

| 方向与测试 | 细尺度误差优于 V26 | 粗尺度误差优于 V26（第八轮 → 第九轮） | 粗尺度反差优于 V26（第八轮 → 第九轮） | 第九轮优于第八轮（粗 / 细） | RGB RMSE 优于 V26 |
| :--- | ---: | ---: | ---: | ---: | ---: |
| 0° `v27_noisy_remosaic` (ISO 2500/6400) | **64/64 (100.0%)** | `64/70` → **67/70 (95.7%)** | `64/70` → **66/70 (94.3%)** | **70/70** / **64/64** | 84/84 |
| 90° `v27_rotated_noisy_remosaic` (ISO 3200/8000) | **64/64 (100.0%)** | `64/70` → **67/70 (95.7%)** | `67/70` → **67/70 (95.7%)** | **70/70** / **64/64** | 84/84 |
| 180° `v27_half_turn_noisy_remosaic` (ISO 4000/10000) | **64/64 (100.0%)** | `62/70` → **64/70 (91.4%)** | `68/70` → **68/70 (97.1%)** | **70/70** / **64/64** | 84/84 |
| 270° `v27_three_quarter_turn_noisy_remosaic` (ISO 5000/12500) | **64/64 (100.0%)** | `61/70` → **63/70 (90.0%)** | `64/70` → **63/70 (90.0%)** | **70/70** / **64/64** | 84/84 |
| **四方向合计** | **256/256 (100.0%)** | `251/280 (89.6%)` → **261/280 (93.2%)** | `263/280` → **264/280 (94.3%)** | **280/280 (0 退步)** | **336/336** |

同时，`v27_curved_shadow_response`、`v27_oriented_response`、`v27_oblique_shadow_response`、`v27_flat_noise_concentration`、`v27_flat_noise_concentration_alternate`、`v27_shadow_stripe_response`、`v27_shadow_target_response`、`v27_dim_crosshatch_response`、`v27_combined_shadow_detail_and_flat_noise`、`v27_weak_edge_error_and_response` 全部通过。

---

## 四、34 张四机型高感真实 RAW 实拍验证（`v27_four_camera_34_high_iso_real_raw_audit`）

对 `four-camera-raw.json` 与 `four-camera-extra-40.json` 中全部 **34 张 `ISO > 1600` 真实 RAW**（Z 6 18 张、α7 IV 10 张、Z 7II 5 张、α7R V 1 张）实测：

- **真实 CFA 拟合散粒噪声斜率（折算至 ISO 6400）**：
  - `NIKON Z 6`（18 张）：`0.000780 – 0.000995`（8 位 sRGB 相对第八轮中位变化像素 **`0.000%`**，最高 `0.137%`，最大码值差 `1`，对低噪声机身零多余扰动）
  - `ILCE-7M4`（10 张）：`0.000983 – 0.001213`（中位变化像素 `0.021%`，最高 `0.302%`，最大码值差 `1`）
  - `NIKON Z 7_2`（5 张）：`0.001934 – 0.002158`（最高变化像素 `3.479%`，最大码值差 `1`）
  - `ILCE-7RM5`（`Sony_A7RV-DSC06520`，ISO 2500）：**`0.002368`**（变化像素 **`3.629%`**，最大码值差 `2`；`shadowCoarse` 由 `2.86960` 降至 **`2.86720`**，`shadowPeak90` 由 `5.29602` 降至 **`5.28420`**，`weakEdgeGap` 由 `45.40990` 收窄至 **`45.21024`**，三项同步改善）
- **整批 34 张分块指标（对照机内直出参考与 V26 / 第八轮）**：
  - 弱边缘反差（28 张有效）：`21/28` 比 V26 更接近参考；相对第八轮 **6 张进一步改善、22 张持平、0 张退步**；
  - 细颗粒（29 张有效）：`29/29` 低于 V26（相对第八轮 2 张进一步降低、24 张持平）；
  - 粗颗粒（29 张有效）：`20/29` 低于 V26（相对第八轮 2 张进一步降低、24 张持平）；
  - 聚集度（29 张有效）：`23/29` 低于 V26（相对第八轮 3 张进一步改善、22 张持平）。

同源 Camera Raw 16-bit TIFF 配对与同场景高低感独立补拍仍待后续实拍完成后复核，默认版本继续保留 V26。
