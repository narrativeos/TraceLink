// ============================================================================
// LLM 客户端：P5 阶段 A —— LLM 调用下沉到 Rust 后端
// ----------------------------------------------------------------------------
// 前端不再直连 LLM（不再用 ChatOpenAI / @langchain/openai）。所有 LLM 调用通过
// Tauri command 走 Rust 侧（import/llm.rs::structured_call / chat），与导入流水线
// 同一实现（串行化 / 重试 / tool_choice 降级 / 思考模式关闭均由 Rust 处理）。
// 前端只负责：zod schema → JSON Schema 转换 + 结果 zod 校验 + 成本/调试日志。
// ============================================================================
import { call as invoke } from "../persistence/transport.js";
import { isTauri } from "../persistence";
import { z } from "zod";
import { loadSettings, SETTING_KEYS } from "./settings.js";
import { recordLLMCall, getCostStats } from "./costTracker.js";

// LLM 调用详细日志开关（调试用）。默认开启；在 console 执行
// localStorage.setItem('tracelink.llmDebug','false') 可关闭（刷新后生效）。
function llmDebugEnabled() {
  try {
    return localStorage.getItem(SETTING_KEYS.llmDebug) !== "false";
  } catch (e) {
    console.debug("[llm] llmDebug 开关读取失败，默认开启:", e);
    return true;
  }
}

// 输出一次 LLM 调用的调试日志（P5 阶段 A：token usage 由 Rust 侧记录到 blog 与
// llm_usage 表；前端从 llm_usage 累计总量取本次调用的 usage 增量，见 structuredCall）。
function logLLMCall({ label, durationMs, error }) {
  if (!llmDebugEnabled()) return;
  const err = error ? ` · ⚠ ${error}` : "";
  console.log(
    `[LLM] ${label || "call"} · ${loadSettings().model} · ${durationMs}ms${err} · 累计 ${getCostStats().calls} 次`
  );
}

// 设置页「测试连接」：走 Rust llm_chat command（非结构化，返回 content 前 50 字符）
export async function testConnection() {
  if (!isTauri) throw new Error("LLM 调用仅在 Tauri 环境可用");
  const res = await invoke("llm_chat", { prompt: "只回复一个词：ok" });
  return String(res || "").slice(0, 50);
}

// 设置页「填写地址后自动加载模型列表」：走 Rust llm_list_models（GET {baseURL}/models）。
// 前端 webview 直连第三方端点会被 CORS 拦截，故经 Rust 代理。
export async function listModels(baseURL, apiKey, mode) {
  if (!isTauri) throw new Error("LLM 调用仅在 Tauri 环境可用");
  // 注意：Tauri v2 command 参数默认 camelCase（base_url → baseUrl），不是 baseURL
  // mode（可选）：按 LiteLLM /models 的 mode 字段过滤（chat/embedding/rerank）
  const args = { baseUrl: baseURL, apiKey };
  if (mode) args.mode = mode;
  const res = await invoke("llm_list_models", args);
  return Array.isArray(res) ? res : [];
}

// 结构化输出调用：走 Rust llm_structured_call command（复用 structured_call）。
// 前端把 zod schema 转 JSON Schema（draft-7）传给 Rust；Rust 返回结构化 JSON，
// 前端用 zod schema.parse 校验（保持与旧 withStructuredOutput 一致的返回形状）。
// 重试 / 超时 / tool_choice 降级均由 Rust 侧处理。
export async function structuredCall(schema, messages, { label } = {}) {
  if (!isTauri) throw new Error("LLM 调用仅在 Tauri 环境可用");
  const prompt = typeof messages[0] === "string" ? messages[0] : JSON.stringify(messages);
  const jsonSchema = z.toJSONSchema(schema, { target: "draft-7" });
  const t0 = Date.now();
  try {
    // 完善统计：调用前取 Rust llm_usage 累计总量基线，调用后取增量（本次调用的真实 usage）
    const before = await getUsageTotals();
    const result = await invoke("llm_structured_call", {
      prompt,
      schema: jsonSchema,
      temperature: null,
      label: label || null,
    });
    const after = await getUsageTotals();
    const delta = (k) => Math.max(0, (after[k] || 0) - (before[k] || 0));
    recordLLMCall({
      prompt: delta("promptTokens"),
      completion: delta("completionTokens"),
      total: delta("totalTokens"),
      durationMs: Date.now() - t0,
    });
    logLLMCall({ label, durationMs: Date.now() - t0 });
    return schema.parse(result);
  } catch (e) {
    logLLMCall({ label, durationMs: Date.now() - t0, error: String(e.message || e) });
    throw e;
  }
}

// llm_usage 累计总量（Rust 侧 llm_usage_stats 顺带落库缓冲；失败降级为全 0，不阻断调用）
async function getUsageTotals() {
  try {
    const res = await invoke("llm_usage_stats");
    return res?.totals || {};
  } catch (e) {
    console.debug("[llm] llm_usage_stats 不可用（旧后端？）:", e);
    return {};
  }
}
