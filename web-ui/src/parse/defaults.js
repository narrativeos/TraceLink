// ============================================================================
// 解析链路默认值（纯常量层：不 import 任何东西，测试可直接测）
// ----------------------------------------------------------------------------
// 默认端口是**实测值**（MinerU `:8401` / Popo `:8412`）：上游 Popo 代码默认 8440，
// 写死上游默认会在别的机器上静默失效（PARSE_PIPELINE_DESIGN §2.2）。
// 与 Rust `import/parse/settings.rs` 的 DEFAULT_MINERU_BASE / DEFAULT_POPO_BASE 同值，
// 由 tests/test-parse-settings.mjs 跨语言核对（两边漂移即红）。
// ============================================================================

// 与 Rust 侧同名常量的字面值（测试用这两个串去 Rust 源码里核对）
export const MEASURED_MINERU_BASE = "http://127.0.0.1:8401";
export const MEASURED_POPO_BASE = "http://127.0.0.1:8412";

export const PARSE_DEFAULTS = {
  mineru_base: MEASURED_MINERU_BASE,
  popo_base: MEASURED_POPO_BASE,
  tier: "standard",
  ocr_mode: "auto",
  output_formats: ["markdown", "middle_json"],
  popo_model: "mineru",
  poll_interval_ms: 2000,
  timeout_secs: 1800,
  allow_remote: false,
  // 后端视图字段：密钥只以「是否已配置 + 存储位置」的形式回传（不回传明文）
  has_mineru_api_key: false,
  secret_storage: "blob",
  endpoint_class: { mineru: "local", popo: "local" },
};

// Popo 可选 OCR 模型（与 Rust settings.rs 注释同一份清单，也是 /health 的 supported_models）
export const POPO_MODELS = ["mineru", "monkeyocr", "PaddleOCR-VL-1.5", "dolphin", "glm-ocr"];
// MinerU ocr_mode 取值
export const OCR_MODES = ["auto", "txt", "ocr"];
