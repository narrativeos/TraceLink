// ============================================================================
// LLM 设置：OpenAI 兼容接口（baseURL / apiKey / model）
// ----------------------------------------------------------------------------
// Tauri 环境：SQLite settings 表持久化（initSettings 时加载到内存缓存）
// 浏览器环境：localStorage 降级
// 兼容任意 OpenAI 兼容端点：OpenAI / DeepSeek / 通义 / vLLM / Ollama(/v1) 等。
// ============================================================================
import { db, isTauri } from "../persistence";

// ---- settings key 常量（A7：集中管理 tracelink.* 命名空间，避免字面量散落易拼错）----
export const SETTING_KEYS = {
  llmSettings: "tracelink.llm.settings",
  llmDebug: "tracelink.llmDebug",
  lastAlignmentError: "tracelink.last_alignment_error",
};

const KEY = SETTING_KEYS.llmSettings;

const DEFAULTS = {
  baseURL: "http://192.168.1.130:4000/v1",
  apiKey: "ollama",
  model: "qwen3.8-flash-next",
  temperature: 0.1,
  // 思考模型（Qwen3 等）是否开启思考；结构化抽取任务建议关闭以提速
  enableThinking: false,
  // 并发 LLM 调用数；本地推理服务建议 1（并发大请求会排队导致超时），云 API 可调大
  concurrency: 1,
  // ---- 向量化（embedding）接口：独立 OpenAI 兼容端点，可与 LLM 不同服务 ----
  // 留空 = 跟随 LLM 接口（baseURL / apiKey）
  embeddingBaseURL: "",
  embeddingApiKey: "",
  // 嵌入模型（用于语义检索增强匹配；默认对应 LiteLLM 部署 qwen3-embed，dim=1024）
  embeddingModel: "qwen3-embed",
  // ---- 重排序（rerank）接口：独立端点，留空跟随 LLM 接口（LiteLLM /v1/rerank）----
  // 默认关闭（宁缺勿多打一次网络）：设置页选模型后持久化即启用；留空 = 关闭
  //（旧 blob 缺键时 Rust 回退同为空 = 关闭，两侧口径一致，UI 不撒谎）
  rerankBaseURL: "",
  rerankApiKey: "",
  rerankModel: "",
  // ---- 匹配阈值（P2.3 阈值配置化，用户可配）----
  // 向量候选：topK 召回窗口（防真候选被截断漏掉）+ minScore 过滤阈值（余弦相似度，才是实际过滤）
  vectorTopK: 10,
  vectorMinScore: 0.5,
  // ---- 成本观测（P2.2）----
  // 流式请求附带 usage（stream_options.include_usage）以获取 token 数；
  // 部分 OpenAI 兼容端点不支持该参数时可关闭（关闭后仍追踪调用次数 + 耗时）
  trackUsage: true,
  // ---- 对齐引擎（P5 阶段 D：Rust 后台流水线为唯一引擎）----
  //   前端 JS 流水线已移除（pipeline.js/graphs/ 删除），对齐统一走 Rust run_alignment 命令
  //   （关窗不中断，进度经 alignment://progress 披露）。保留字段仅为向后兼容旧设置值。
  alignmentEngine: "rust",
  // ---- 预检门禁规则启停（v35）----
  // 设为 false 的规则不参与预检；缺省（undefined）= 全部启用
  preflightRules: { completeness: true, format: true, timeliness: true, consistency: true },
  // ---- 数据外发告知（WP-04）----
  // 用户在确认框点「确定」后写入 { hosts, at }：hosts = 当次确认时的远端主机集。
  // 主机集变化（新增 / 移除后重加）即需再确认一次。null = 从未确认。
  egressAck: null,
  // ---- 外部时间戳锚点（WP-44 RFC 3161）----
  // TSA 服务端点（留空 = 未配置，锚点功能不可用，完整性降级为「未锚定」）
  tsaUrl: "",
};

// 内存缓存（initSettings 后始终可用，同步读取）
let _cache = null;

// ---- 设置版本（供 UI 响应式感知设置变更，如状态栏实时显示模型名）----
// 纯逻辑（无 React 依赖）：initSettings / saveSettings 变更缓存时 bump
let _settingsVersion = 0;
const _settingsListeners = new Set();
function bumpSettings() {
  _settingsVersion += 1;
  _settingsListeners.forEach((l) => l());
}
export function subscribeSettings(cb) {
  _settingsListeners.add(cb);
  return () => _settingsListeners.delete(cb);
}
export function getSettingsVersion() {
  return _settingsVersion;
}

/**
 * 应用启动时调用一次：从 SQLite（或 localStorage）加载设置到内存缓存
 */
export async function initSettings() {
  if (_cache) return _cache;
  if (isTauri) {
    try {
      const raw = await db.invoke("get_setting", { key: KEY });
      const base = raw ? { ...DEFAULTS, ...JSON.parse(raw) } : { ...DEFAULTS };
      // WP-32: 密钥从 OS 钥匙串读（keyring 不可用时降级 blob 回退），不再从 LLM blob 读
      const [apiKey, embeddingApiKey, rerankApiKey] = await Promise.all([
        db.invoke("get_secret", { key: "llm.apiKey" }),
        db.invoke("get_secret", { key: "llm.embeddingApiKey" }),
        db.invoke("get_secret", { key: "llm.rerankApiKey" }),
      ]);
      _cache = {
        ...base,
        // 密钥存储里的值优先；无则回退 blob 旧值（迁移前）或默认值
        apiKey: apiKey ?? base.apiKey ?? DEFAULTS.apiKey,
        embeddingApiKey: embeddingApiKey ?? base.embeddingApiKey ?? "",
        rerankApiKey: rerankApiKey ?? base.rerankApiKey ?? "",
      };
      bumpSettings();
      return _cache;
    } catch (e) {
      console.warn("[settings] SQLite 读取失败，降级 localStorage:", e);
    }
  }
  // localStorage fallback
  try {
    const raw = localStorage.getItem(KEY);
    _cache = raw ? { ...DEFAULTS, ...JSON.parse(raw) } : { ...DEFAULTS };
  } catch (e) {
    console.debug("[settings] localStorage 数据损坏，使用默认值:", e);
    _cache = { ...DEFAULTS };
  }
  bumpSettings();
  return _cache;
}

/**
 * 重新读取设置（丢弃内存缓存后再加载）：设置/密钥被外部改动（钥匙串、DB、另一窗口）
 * 后让 UI 取到最新值，不必重启应用。设置页打开时调用。
 */
export async function reloadSettings() {
  _cache = null;
  return initSettings();
}

/**
 * 同步读取设置（返回内存缓存；若 initSettings 尚未完成则返回 defaults）
 * 所有现有同步调用方无需修改
 */
export function loadSettings() {
  if (_cache) return _cache;
  // 尚未初始化：尝试同步读 localStorage（浏览器环境首次加载）
  try {
    const raw = localStorage.getItem(KEY);
    return raw ? { ...DEFAULTS, ...JSON.parse(raw) } : { ...DEFAULTS };
  } catch (e) {
    console.debug("[settings] localStorage 数据损坏，使用默认值:", e);
    return { ...DEFAULTS };
  }
}

/**
 * 保存设置（更新内存缓存 + 持久化到 SQLite / localStorage）
 */
export async function saveSettings(patch) {
  const current = _cache || loadSettings();
  const next = { ...current, ...patch };
  _cache = next;
  bumpSettings();

  if (isTauri) {
    try {
      // WP-32: 密钥走 OS 钥匙串（或降级 blob 回退），不进 LLM blob
      if (patch.apiKey !== undefined) {
        await db.invoke("set_secret", { key: "llm.apiKey", value: patch.apiKey });
      }
      if (patch.embeddingApiKey !== undefined) {
        await db.invoke("set_secret", {
          key: "llm.embeddingApiKey",
          value: patch.embeddingApiKey,
        });
      }
      if (patch.rerankApiKey !== undefined) {
        await db.invoke("set_secret", {
          key: "llm.rerankApiKey",
          value: patch.rerankApiKey,
        });
      }
      const nonSecret = { ...next };
      delete nonSecret.apiKey;
      delete nonSecret.embeddingApiKey;
      delete nonSecret.rerankApiKey;
      await db.invoke("set_setting", { key: KEY, value: JSON.stringify(nonSecret) });
      return next;
    } catch (e) {
      console.warn("[settings] SQLite 写入失败，降级 localStorage:", e);
    }
  }
  // localStorage fallback
  try {
    localStorage.setItem(KEY, JSON.stringify(next));
  } catch (e) {
    console.warn("[settings] localStorage 写入失败（配额/隐私模式？）:", e);
  }
  return next;
}

/**
 * 同步检查是否已配置（用于 UI 快速判断）
 */
export function isConfigured() {
  const s = _cache || loadSettings();
  return Boolean(s.baseURL && s.apiKey && s.model);
}

/**
 * 解析向量化接口端点：embeddingBaseURL / embeddingApiKey 留空时回退 LLM 接口
 * 返回 { baseURL, apiKey, model }
 */
export function getEmbeddingEndpoint(s = _cache || loadSettings()) {
  return {
    baseURL: (s.embeddingBaseURL || "").trim() || s.baseURL,
    apiKey: (s.embeddingApiKey || "").trim() || s.apiKey,
    model: s.embeddingModel,
  };
}

/**
 * 解析重排序接口端点：rerankBaseURL / rerankApiKey 留空时回退 LLM 接口
 * 返回 { baseURL, apiKey, model }；model 空 = 精排通道关闭（不发请求）
 */
export function getRerankEndpoint(s = _cache || loadSettings()) {
  return {
    baseURL: (s.rerankBaseURL || "").trim() || s.baseURL,
    apiKey: (s.rerankApiKey || "").trim() || s.apiKey,
    model: s.rerankModel || "",
  };
}
