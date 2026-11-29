# BR.5 真实接痕标注数据集协议与评测脚手架（`br5-seam-dataset/v1`）

> [返回 BR 任务台账](brightness-seam.md) · [分区亮度与接缝诊断文档](../adaptive-brightness.md) · [任务 10 诊断卡](../artwork-lanes/10-seam-diagnostic-audit.md)

本文定义 `BR.5` 真实书画接痕评测的数据集清单协议、防泄漏边界、三维分离指标与命令行评测脚手架。**本协议与脚手架仅提供评测基础设施，不替代真实人工标注数据本身**；在独立实图标注集完成并经人工复核前，`BR.5` 保持 `[ ]`，`BR.7` 自动修复继续关闭且零修改预览/导出像素。

---

## 1. 清单格式（`br5-seam-dataset/v1`）

类型与 fail-closed 校验器位于 [seamBenchmarkProtocol.ts](../../src/utils/seamBenchmarkProtocol.ts)，评测命令行入口位于 [evaluate-seam-benchmark.mjs](../../scripts/evaluate-seam-benchmark.mjs)。

```json
{
  "schemaVersion": "br5-seam-dataset/v1",
  "datasetOrigin": "real_annotated_artwork",
  "description": "Independent native-resolution scroll seam benchmark",
  "createdAt": "2026-11-29T10:00:00Z",
  "tuningArtworkIds": ["dev-jiangshan", "dev-sijing", "dev-weimo"],
  "entries": [
    {
      "imageId": "holdout-scroll-01-full",
      "artworkId": "museum-scroll-01",
      "split": "holdout",
      "sourcePath": "images/museum-scroll-01.tif",
      "sourceSha256": "<64-char lowercase hex SHA-256>",
      "width": 12000,
      "height": 4800,
      "isNativeResolution": true,
      "annotator": "curator-a",
      "annotatedAt": "2026-11-29T10:00:00Z",
      "annotations": [
        {
          "id": "seam-v1",
          "kind": "true_exposure_seam",
          "orientation": "vertical",
          "centerline": [
            [5998, 240],
            [6001, 4560]
          ],
          "tolerancePx": 4
        },
        {
          "id": "crack-v2",
          "kind": "true_seam_with_damage",
          "orientation": "vertical",
          "centerline": [
            [8400, 300],
            [8400, 4500]
          ],
          "tolerancePx": 4,
          "expectedDamageFlags": ["narrow_crack"]
        },
        {
          "id": "neg-border-top",
          "kind": "negative_mounting_border",
          "orientation": "horizontal",
          "centerline": [
            [120, 420],
            [11880, 420]
          ],
          "tolerancePx": 4
        }
      ]
    }
  ]
}
```

### 标注类别（`AnnotationKind`）

| 类别                               | 语义                                        | `expectedDamageFlags`                                          |
| ---------------------------------- | ------------------------------------------- | -------------------------------------------------------------- |
| `true_exposure_seam`               | 真实纯曝光/亮度拼接缝（两侧纹理与几何连续） | 必须省略/为空                                                  |
| `true_seam_with_damage`            | 存在物理/几何损伤的接缝反例                 | 必填非空：`narrow_crack` / `misalignment` / `ghosting_or_blur` |
| `negative_ink_stroke`              | 正常笔墨轮廓/山脊/水岸边界（负例）          | 省略                                                           |
| `negative_mounting_border`         | 装裱边/绫边/纸绢拼接边界（负例）            | 省略                                                           |
| `negative_shadow_or_lighting`      | 拍摄阴影或平滑照度变化（负例）              | 省略                                                           |
| `negative_glare_or_reflection`     | 反光或高光带（负例）                        | 省略                                                           |
| `negative_normal_material_texture` | 正常纸纹/绢本经纬周期纹理（负例）           | 省略                                                           |

---

## 2. 防泄漏与 Fail-Closed 验收硬边界

校验器（`validateSeamBenchmarkManifest`）与门禁判定（`evaluateBr5Benchmark`）强制执行以下硬拒绝规则：

1. **禁止跨集画作与文件泄漏**：`dev`、`tuningArtworkIds`（例如历史调参用三张画作）与 `holdout` 的 `artworkId` 不得有任何交集；`dev` 与 `holdout` 的 `sourceSha256` 亦不得重复（防止更名拷贝泄漏）。
2. **禁止合成/降采样冒充实图原尺寸验收**：
   - `datasetOrigin !== 'real_annotated_artwork'`（如 `synthetic_smoke`）时，`eligibleForBr5Review` 恒为 `false`；
   - `holdout` 中存在 `isNativeResolution === false`（例如 2400px 缩图副本）时，`eligibleForBr5Review` 恒为 `false`。
3. **独立画作数与负例/损伤覆盖门槛**：
   - `holdout` 默认要求至少 `5` 幅独立非调参画作（`--min-holdout-artworks` 可显式配置，但不可规避防泄漏检查）；
   - `holdout` 必须包含至少 1 条 `true_exposure_seam`，并完整覆盖 4 类必选负例（`negative_ink_stroke`、`negative_mounting_border`、`negative_shadow_or_lighting`、`negative_normal_material_texture`）以及 3 类物理损伤反例（`narrow_crack`、`misalignment`、`ghosting_or_blur`）。
4. **物理损伤反例零泄漏**：`holdout` 中任何 `true_seam_with_damage` 若被诊断为 `supported`（`damageFalseAcceptCount > 0`），直接阻断 `BR.5` 验收资格。
5. **未标注区域不冒充无缝真值**：落在所有标注折线之外的联合通过命中单独记为 `unannotatedAreaJointHits`（诊断告警），既不静默忽略，也不直接等同于“已标注无缝误检”。
6. **`BR.7` 永不自动开启**：报告中 `acceptance.autoRepairEligible` 固定为字面量 `false`。

---

## 3. 三维分离指标输出

`evaluateSeamBenchmarkSplit` 严格按 `dev` 与 `holdout` 分别输出三套独立指标：

- **位置（Position）**：真缝定位召回率（`locatedCount / trueSeamCount`，默认路径 ≥75% 采样点落在 `tolerancePx` 内且法线余弦对齐 `≥0.85`）、未匹配/落入负例的稳定路径数、定位误差中位数/P95/最大值（源像素）。
- **纹理（Texture）**：纯曝光真缝（`supported` / `inconsistent` / `insufficient` / `notLocated`）、损伤反例（`caughtAsInconsistent` / `leakedAsSupported` / `insufficient` / 按 3 类损伤标签分项检出率）、显式负例区纹理分类分布。
- **语义（Semantic）**：纯曝光接缝联合通过 TP/FN 与语义召回率、`damageFalseAcceptCount`、按 5 类负例细分的语义误检数，以及 `unannotatedAreaJointHits`。

---

## 4. 命令行用法与合约回归

```bash
# 1. 仅校验标注清单结构、坐标边界与防泄漏规则
node scripts/evaluate-seam-benchmark.mjs path/to/manifest.json --validate-only

# 2. 对磁盘原图（TIFF/PNG/JPEG via ffmpeg 或原始 .rgba）校验 SHA-256 并运行现行诊断管线
node scripts/evaluate-seam-benchmark.mjs path/to/manifest.json output/br5-report.json

# 3. 复用已生成的预测结果重新评分
node scripts/evaluate-seam-benchmark.mjs path/to/manifest.json output/br5-report.json --predictions output/predictions.json

# 4. 运行仓库自包含合约回归（已接入 scripts/run-contracts.mjs）
npm run seam-benchmark-protocol:check
```
