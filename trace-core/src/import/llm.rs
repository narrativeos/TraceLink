// ============================================================================
// LLM 客户端（Rust 侧，后台导入任务用）：OpenAI 兼容接口
// ----------------------------------------------------------------------------
// 与前端 src/llm/client.js 行为对齐：
//   - 结构化输出走 tools + tool_choice:"required"，端点不支持时降级 "auto"
//   - 设置从 SQLite settings 表读取（key: tracelink.llm.settings）
// 同步 HTTP（ureq）跑在后台任务线程上，无需 tokio runtime。
// ============================================================================
use serde_json::{json, Value};
use std::sync::Mutex;
use std::time::Duration;

use super::blog;

/// 全局 LLM 串行锁：导入流水线与本体重跑（rerun_*_ontology）共用本地 Ollama，
/// 并发请求会让 9B 模型互相抢占（内存压力 / 推理变慢 → 超时或报错）。
/// 锁粒度为「单次调用（含重试）」，不同调用方（导入任务 / 重跑命令）依次执行。
static LLM_LOCK: Mutex<()> = Mutex::new(());

#[derive(Clone)]
pub struct LlmSettings {
    pub base_url: String,
    pub api_key: String,
    pub model: String,
    pub temperature: f64,
    pub enable_thinking: bool,
    /// 向量化接口独立端点（留空 = 跟随 LLM 接口 base_url / api_key）
    pub embedding_base_url: String,
    pub embedding_api_key: String,
    pub embedding_model: String,
    /// 重排序接口独立端点（留空 = 跟随 LLM 接口 base_url / api_key）；
    /// rerank_model 为空 = 关闭重排序（golden 确定性路径与旧配置零变化）
    pub rerank_base_url: String,
    pub rerank_api_key: String,
    pub rerank_model: String,
    /// 向量候选检索 top-K（与前端 vectorTopK 一致）
    pub vector_top_k: i32,
    /// 向量候选余弦相似度阈值（与前端 vectorMinScore 一致）
    pub vector_min_score: f64,
}

/// 从 SQLite settings 表加载 LLM 设置（与前端 DEFAULTS 一致）
pub fn load_settings(conn: &rusqlite::Connection) -> Result<LlmSettings, String> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT value FROM settings WHERE key = ?1",
            ["tracelink.llm.settings"],
            |r| r.get(0),
        )
        .ok();
    let v: Value = raw
        .as_deref()
        .and_then(|s| serde_json::from_str(s).ok())
        .unwrap_or(json!({}));
    // WP-32: apiKey / embeddingApiKey 从 OS 钥匙串读（keyring 不可用降级 blob 回退）；
    // 回退到 LLM blob 旧值（迁移前数据）或默认值。
    let api_key = crate::db::secret::secret_get_default(conn, "llm.apiKey")
        .ok()
        .flatten()
        .or_else(|| {
            v.get("apiKey")
                .and_then(|x| x.as_str())
                .map(|s| s.to_string())
        })
        .unwrap_or_else(|| "ollama".to_string());
    let embedding_api_key = crate::db::secret::secret_get_default(conn, "llm.embeddingApiKey")
        .ok()
        .flatten()
        .or_else(|| {
            v.get("embeddingApiKey")
                .and_then(|x| x.as_str())
                .map(|s| s.to_string())
        })
        .unwrap_or_default();
    let rerank_api_key = crate::db::secret::secret_get_default(conn, "llm.rerankApiKey")
        .ok()
        .flatten()
        .or_else(|| {
            v.get("rerankApiKey")
                .and_then(|x| x.as_str())
                .map(|s| s.to_string())
        })
        .unwrap_or_default();
    Ok(LlmSettings {
        base_url: v
            .get("baseURL")
            .and_then(|x| x.as_str())
            .unwrap_or("http://192.168.1.130:4000/v1")
            .to_string(),
        api_key,
        model: v
            .get("model")
            .and_then(|x| x.as_str())
            .unwrap_or("qwen3.8-flash-next")
            .to_string(),
        temperature: v.get("temperature").and_then(|x| x.as_f64()).unwrap_or(0.1),
        enable_thinking: v
            .get("enableThinking")
            .and_then(|x| x.as_bool())
            .unwrap_or(false),
        embedding_base_url: v
            .get("embeddingBaseURL")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string(),
        embedding_api_key,
        embedding_model: v
            .get("embeddingModel")
            .and_then(|x| x.as_str())
            // 默认对应 LiteLLM 部署 qwen3-embed（dim=1024；旧 Ollama 默认 qwen3-embedding:4b 已退役）
            .unwrap_or("qwen3-embed")
            .to_string(),
        rerank_base_url: v
            .get("rerankBaseURL")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string(),
        rerank_api_key,
        rerank_model: v
            .get("rerankModel")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string(),
        vector_top_k: v.get("vectorTopK").and_then(|x| x.as_i64()).unwrap_or(10) as i32,
        vector_min_score: v
            .get("vectorMinScore")
            .and_then(|x| x.as_f64())
            .unwrap_or(0.5),
    })
}

impl LlmSettings {
    /// 向量化接口端点：embedding_base_url / embedding_api_key 留空时回退 LLM 接口
    fn embedding_endpoint(&self) -> (String, String) {
        let base = self.embedding_base_url.trim();
        let key = self.embedding_api_key.trim();
        (
            if base.is_empty() {
                self.base_url.clone()
            } else {
                base.to_string()
            },
            if key.is_empty() {
                self.api_key.clone()
            } else {
                key.to_string()
            },
        )
    }

    /// 重排序接口端点：rerank_base_url / rerank_api_key 留空时回退 LLM 接口
    fn rerank_endpoint(&self) -> (String, String) {
        let base = self.rerank_base_url.trim();
        let key = self.rerank_api_key.trim();
        (
            if base.is_empty() {
                self.base_url.clone()
            } else {
                base.to_string()
            },
            if key.is_empty() {
                self.api_key.clone()
            } else {
                key.to_string()
            },
        )
    }

    /// 是否启用重排序：仅以模型名是否配置为准（空 = 关闭，行为与引入前完全一致）
    pub fn rerank_enabled(&self) -> bool {
        !self.rerank_model.trim().is_empty()
    }
}

fn agent() -> ureq::Agent {
    // 本地推理慢（9B 模型 + 长上下文单批可达数分钟），
    // 与前端 client.js 的 timeout: 600000 对齐
    ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(600))
        .build()
}

/// 给最终错误信息追加可操作提示（本地推理超时 / 服务不可达）
fn with_hint(msg: String) -> String {
    let lower = msg.to_lowercase();
    if lower.contains("timed out") || lower.contains("timeout") {
        format!("{}（推理超时：请确认 Ollama 正在运行且模型已加载；大模型或高负载下可稍后「断点续跑」）", msg)
    } else if lower.contains("network error") {
        format!(
            "{}（无法连接推理服务：请确认 Ollama 正在运行，且 baseURL 设置正确）",
            msg
        )
    } else {
        msg
    }
}

/// 从自由文本中提取 JSON 对象：整体解析 → 去 markdown 围栏 → 首个 { 到末个 } 子串
/// （本地小模型偶发在 JSON 前后加解释文字或 ```json 围栏，直接 from_str 会失败）
fn extract_json_object(s: &str) -> Option<Value> {
    let trimmed = s.trim();
    if let Ok(v) = serde_json::from_str::<Value>(trimmed) {
        if v.is_object() {
            return Some(v);
        }
    }
    // 去 markdown 围栏（```json ... ```）
    let replaced = trimmed
        .replace("```json", "")
        .replace("```JSON", "")
        .replace("```", "");
    let un_fenced = replaced.trim();
    if un_fenced != trimmed {
        if let Ok(v) = serde_json::from_str::<Value>(un_fenced) {
            if v.is_object() {
                return Some(v);
            }
        }
    }
    // 首个 { 到末个 } 子串
    if let (Some(start), Some(end)) = (trimmed.find('{'), trimmed.rfind('}')) {
        if end > start {
            if let Ok(v) = serde_json::from_str::<Value>(&trimmed[start..=end]) {
                if v.is_object() {
                    return Some(v);
                }
            }
        }
    }
    None
}

/// 本地小模型偶发把数组/对象字段双重序列化成 JSON 字符串
/// （如 "chapters": "[{\"chapter_id\":...}]"，内容完整但 as_array() 取不到）。
/// 递归解包：可解析为 JSON 数组/对象的字符串值替换为解析结果。
fn unwrap_double_encoded(v: &Value) -> Value {
    match v {
        Value::Object(m) => Value::Object(
            m.iter()
                .map(|(k, val)| (k.clone(), unwrap_double_encoded(val)))
                .collect(),
        ),
        Value::Array(a) => Value::Array(a.iter().map(unwrap_double_encoded).collect()),
        Value::String(s) => {
            let t = s.trim();
            if t.starts_with('[') || t.starts_with('{') {
                // 模型偶发双重序列化时弄丢外层数组括号（真实样本两种形态）：
                //   "{...}, {...}"   首尾括号都丢 → 补 [ ]
                //   "{...}, {...}]"  只丢首括号   → 只补 [
                // 直接解析失败时按形态补括号再试。
                let mut candidates: Vec<String> = vec![t.to_string()];
                if t.starts_with('{') {
                    if t.ends_with(']') {
                        candidates.push(format!("[{}", t));
                    } else {
                        candidates.push(format!("[{}]", t));
                    }
                } else if !t.ends_with(']') {
                    candidates.push(format!("{}]", t));
                }
                for c in &candidates {
                    if let Ok(parsed) = serde_json::from_str::<Value>(c) {
                        if parsed.is_array() || parsed.is_object() {
                            return unwrap_double_encoded(&parsed);
                        }
                    }
                }
            }
            v.clone()
        }
        other => other.clone(),
    }
}

/// 从 chat completions 响应中提取结构化结果
fn extract_structured(data: &Value) -> Result<Value, String> {
    let calls = data
        .pointer("/choices/0/message/tool_calls")
        .and_then(|t| t.as_array());
    if let Some(calls) = calls {
        let call = calls
            .iter()
            .find(|c| c.pointer("/function/name").and_then(|n| n.as_str()) == Some("submit_result"))
            .or_else(|| calls.first());
        if let Some(call) = call {
            let args = call.pointer("/function/arguments");
            if let Some(s) = args.and_then(|a| a.as_str()) {
                if let Some(v) = extract_json_object(s) {
                    return Ok(unwrap_double_encoded(&v));
                }
            }
            if let Some(v) = args.filter(|a| a.is_object()) {
                return Ok(unwrap_double_encoded(v));
            }
        }
    }
    // 部分端点直接把 JSON 放在 content 里（含 JSON 前后带解释文字的情况）
    if let Some(content) = data
        .pointer("/choices/0/message/content")
        .and_then(|c| c.as_str())
    {
        if let Some(v) = extract_json_object(content) {
            return Ok(unwrap_double_encoded(&v));
        }
        // 失败时输出原始内容（截断），供调试判断模型实际返回了什么
        let preview: String = content.chars().take(500).collect();
        blog::log(&format!(
            "[LLM] 结构化提取失败，原始 content 预览：{}",
            preview
        ));
    }
    Err("模型未返回结构化结果（tool call）".into())
}

// ----------------------------------------------------------------------------
// LLM/embedding 用量统计（完善统计）：每次调用解析响应 usage 后推入全局缓冲，
// 由 llm_usage_stats command 在任意调用点落库（llm_usage 表，v63）并聚合返回。
// 为什么缓冲：structured_call/embed_batch 的调用方（导入流水线 / 对齐编排 / 前端
// command）大多只持有 LlmSettings 而非 DB 连接，逐点透传连接会污染全部签名；
// 进程级缓冲 + 惰性落库把「记录」与「落库」解耦，且前端轮询即天然驱动落库。
// ----------------------------------------------------------------------------

/// 一条用量记录：`(channel, model, prompt_tokens, completion_tokens, total_tokens, duration_ms)`
/// （命名出来既为 clippy 的 type_complexity，也让下面的缓冲/落库两处读得懂位置含义）
type UsageRow = (String, String, i64, i64, i64, i64);

/// 全局用量缓冲：log_llm / embed_batch 推入，llm_usage_stats 取出落库
static USAGE_BUFFER: Mutex<Vec<UsageRow>> = Mutex::new(Vec::new());

/// 从响应 JSON 解析 usage（prompt/completion tokens）+ 缓冲一条用量记录。
/// 端点未回传 usage 时记 0（调用次数与耗时仍然真实）。
fn record_usage(channel: &str, model: &str, data: &Value, elapsed: std::time::Duration) {
    let usage = data.get("usage");
    let in_tok = usage
        .and_then(|u| u.get("prompt_tokens"))
        .and_then(|v| v.as_i64())
        .unwrap_or(0);
    let out_tok = usage
        .and_then(|u| u.get("completion_tokens"))
        .and_then(|v| v.as_i64())
        .unwrap_or(0);
    let ms = elapsed.as_millis() as i64;
    USAGE_BUFFER
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .push((
            channel.to_string(),
            model.to_string(),
            in_tok,
            out_tok,
            in_tok + out_tok,
            ms,
        ));
}

/// 取出并清空缓冲（llm_usage_stats 落库用；单测可注入形态）
pub fn drain_usage_buffer() -> Vec<(String, String, i64, i64, i64, i64)> {
    std::mem::take(&mut *USAGE_BUFFER.lock().unwrap_or_else(|p| p.into_inner()))
}

/// 缓冲中未落库的调用数（前端 client.js 取增量用：本端点一次调用对应缓冲中的一条）
pub fn usage_buffer_len() -> usize {
    USAGE_BUFFER.lock().unwrap_or_else(|p| p.into_inner()).len()
}

/// 记录单次 LLM 调用：指标（模型 / 耗时 / token 用量）+ 返回结果一手数据 + 用量缓冲
fn log_llm(s: &LlmSettings, data: &Value, result: &Value, elapsed: std::time::Duration) {
    let usage = data.get("usage");
    let in_tok = usage
        .and_then(|u| u.get("prompt_tokens"))
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let out_tok = usage
        .and_then(|u| u.get("completion_tokens"))
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let total = in_tok + out_tok;
    let result_str = serde_json::to_string_pretty(result).unwrap_or_else(|_| result.to_string());
    blog::log(&format!(
        "[LLM←] {} · {}ms · tokens={} (in {} / out {})\n  ── result ──\n{}",
        s.model,
        elapsed.as_millis(),
        total,
        in_tok,
        out_tok,
        result_str
    ));
    record_usage("chat", &s.model, data, elapsed);
}

/// 判定链路恒定解码温度（WP-05）。0 = 贪心解码：同一输入逐字复现。
/// 本机 qwen3.5:9b 实测（structured_call 等价请求，3 跑）：temp=0.1 得 3 个不同输出
/// （其中一次还没返回 tool call）；temp=0 三次逐字一致。**该常数是结论可复现的前提，
/// 改动等于让 WP-39 的哈希链去锁一个随机抽样结果（红线 R-I8）。**
pub const JUDGMENT_TEMPERATURE: f64 = 0.0;
/// 判定链路恒定采样种子。temp=0 下本机 Ollama 已复现，seed 对它是惰性的
/// （实测 seed=42 与 seed=7 输出相同）；保留透传是为了 vLLM / llama.cpp 等非贪心端点
/// 以及「记录里写明了当时用什么解码」这一归因需要。
pub const JUDGMENT_SEED: i64 = 42;

/// tools + tool_choice 形态的请求体（纯函数，便于单测钉住解码参数；见 tests）
fn tool_body(s: &LlmSettings, temperature: f64, prompt: &str, schema: &Value, mode: &str) -> Value {
    // Ollama：限制上下文窗口 32K（对齐前端 modelKwargs.options.num_ctx），
    // 避免默认超大上下文拖慢 prompt 处理；非 Ollama 端点忽略未知字段
    let mut options = json!({ "num_ctx": 32768 });
    if !s.enable_thinking {
        // 关键：Ollama 0.33 的 Qwen3 系模型只认 options.think（顶层 think 字段被忽略），
        // 不关思考时模型会先长推理，思考 token 占满 max_tokens → finish_reason:"length"
        // → content/tool_calls 全空（表现为「模型未返回结构化结果」，且单批极慢）。
        options["think"] = json!(false);
    }
    let mut body = json!({
        "model": s.model,
        "temperature": temperature,
        // 采样种子恒定 ⇒ 结论可复现（WP-05）；不识别该字段的端点会忽略
        "seed": JUDGMENT_SEED,
        "messages": [{ "role": "user", "content": prompt }],
        "tools": [{
            "type": "function",
            "function": {
                "name": "submit_result",
                "description": "提交结构化结果",
                "parameters": schema
            }
        }],
        "tool_choice": mode,
        // 限制生成长度：本地 9B 约 19 t/s，8192 tokens ≈ 7 分钟（仍在 600s 超时内）。
        // 不设上限时思考模型（思考 token 计入 completion）可能生成数万 token，
        // 单批挂 10 分钟以上（前端 client.js 用 maxTokens: 1000，后台批次输出更大故放宽）
        "max_tokens": 8192,
        "options": options
    });
    if !s.enable_thinking {
        // 关闭思考模式（思考模型如 Qwen3 默认会先长推理，慢数倍）：
        // - reasoning_effort:"none"：OpenAI 标准字段，Ollama ≥0.33 / OpenAI 识别
        // - enable_thinking:false：vLLM 风格字段，双发以兼容不同端点；不识别的端点会忽略
        // - think:false：顶层兜底（Ollama 0.33 实际只认 options.think，见上）
        body["reasoning_effort"] = json!("none");
        body["enable_thinking"] = json!(false);
        body["think"] = json!(false);
    }
    body
}

/// 纯 JSON 兜底请求体：不带 tools，把 schema 写进 prompt 要求只回 JSON 对象
/// （本地小模型偶发只回 content 不回 tool call 时的第二条路）
fn plain_json_body(s: &LlmSettings, temperature: f64, plain_prompt: &str) -> Value {
    let mut options = json!({ "num_ctx": 32768 });
    if !s.enable_thinking {
        options["think"] = json!(false);
    }
    let mut body = json!({
        "model": s.model,
        "temperature": temperature,
        "seed": JUDGMENT_SEED,
        "messages": [{ "role": "user", "content": plain_prompt }],
        "max_tokens": 8192,
        "options": options
    });
    if !s.enable_thinking {
        body["reasoning_effort"] = json!("none");
        body["enable_thinking"] = json!(false);
        body["think"] = json!(false);
    }
    body
}

/// 判定链路调用（match / review / execute / consistency / check_plan / 门控复核）。
/// 与 `structured_call(settings, None, …)` 的唯一区别就是把温度钉死在 0，
/// 使同一输入重跑得到逐字一致的结论 —— 结论记录要签名、要进哈希链，前提在此。
pub fn judgment_call(s: &LlmSettings, prompt: &str, schema: &Value) -> Result<Value, String> {
    structured_call(s, Some(JUDGMENT_TEMPERATURE), prompt, schema)
}

/// 结构化调用：tools + tool_choice（required → 端点不支持时降级 auto）。
/// 瞬时错误（超时 / 连接失败）与「未返回结构化结果」退避重试，最多 3 次尝试
/// （对齐前端 structuredCall retries=2：本地小模型偶发只回 content 不回 tool call，重试可恢复）；
/// HTTP 状态错误（4xx/5xx）直接失败不重试。
#[allow(unused_assignments)]
pub fn structured_call(
    s: &LlmSettings,
    temperature_override: Option<f64>,
    prompt: &str,
    schema: &Value,
) -> Result<Value, String> {
    // 串行化：等待其他调用方（导入流水线 / 启动补全）的 LLM 调用完成
    let _llm_guard = LLM_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let base = s.base_url.trim_end_matches('/');
    let url = format!("{}/chat/completions", base);
    let mut mode = "required";
    let mut last_err = String::new();
    let t0 = std::time::Instant::now();
    // 输出请求的提取数据格式（schema），供用户在 console 观察（不显示完整 prompt）
    let schema_str = serde_json::to_string_pretty(schema).unwrap_or_else(|_| schema.to_string());
    blog::log(&format!(
        "[LLM→] {} · temp={} · max_tokens=8192\n  ── schema ──\n{}",
        s.model,
        temperature_override.unwrap_or(s.temperature),
        schema_str
    ));
    for attempt in 0..4u32 {
        if attempt > 0 {
            // 退避 2s / 5s，给本地推理服务恢复时间
            std::thread::sleep(Duration::from_secs(if attempt == 1 { 2 } else { 5 }));
        }
        let body = tool_body(
            s,
            temperature_override.unwrap_or(s.temperature),
            prompt,
            schema,
            mode,
        );
        match agent()
            .post(&url)
            .set("Authorization", &format!("Bearer {}", s.api_key))
            .send_json(body)
        {
            Ok(resp) => match resp.into_json() {
                Ok(data) => match extract_structured(&data) {
                    Ok(v) => {
                        log_llm(s, &data, &v, t0.elapsed());
                        return Ok(v);
                    }
                    // 模型未返回结构化结果：本地小模型偶发只回 content 不回 tool call，
                    // 退避重试（对齐前端 structuredCall retries=2）
                    Err(e) => {
                        last_err = e;
                        blog::log(&format!(
                            "[LLM] 未返回结构化结果，重试 {}/4：{}",
                            attempt + 1,
                            last_err
                        ));
                    }
                },
                Err(e) => return Err(format!("响应解析失败: {}", e)),
            },
            Err(e) => {
                // 状态错误（4xx/5xx）时读取响应体：端点会在 body 里说明原因
                // （如 tool_choice 不支持），ureq 的 Display 只含 "status code N"
                let msg = e.to_string();
                let is_http = msg.contains("status code");
                let detail = e
                    .into_response()
                    .and_then(|r| r.into_string().ok())
                    .unwrap_or_default();
                last_err = if detail.trim().is_empty() {
                    msg
                } else {
                    format!("{}: {}", msg, detail.trim())
                };
                // 端点不支持 tool_choice:"required" 时降级为 "auto" 再试
                if mode == "required" && last_err.to_lowercase().contains("tool_choice") {
                    mode = "auto";
                    continue;
                }
                // 服务返回 HTTP 状态错误 → 非瞬时，直接失败
                if is_http {
                    break;
                }
                // 瞬时错误（超时 / 连接失败）→ 退避重试
            }
        }
    }

    // 兜底：tool call 连续失败（本地小模型偶发只回空 content 不回 tool call）时，
    // 改用「纯 JSON 提示」（不带 tools，把 schema 拼进 prompt，要求只回 JSON 对象）再试一次。
    // 不同的输出格式给模型第二条路；extract_json_object 容忍 markdown 围栏 / 前后解释文字。
    let plain_prompt = format!(
        "{}\n\n【输出要求】请只返回一个 JSON 对象，不要 markdown 围栏、不要任何解释文字。JSON 结构（字段名与类型）如下：\n{}",
        prompt, schema_str
    );
    let plain_body = plain_json_body(
        s,
        temperature_override.unwrap_or(s.temperature),
        &plain_prompt,
    );
    blog::log("[LLM] tool call 多次失败，改用纯 JSON 提示兜底重试");
    match agent()
        .post(&url)
        .set("Authorization", &format!("Bearer {}", s.api_key))
        .send_json(plain_body)
    {
        Ok(resp) => match resp.into_json::<Value>() {
            Ok(data) => {
                if let Some(content) = data
                    .pointer("/choices/0/message/content")
                    .and_then(|c| c.as_str())
                {
                    if let Some(v) = extract_json_object(content) {
                        log_llm(s, &data, &v, t0.elapsed());
                        return Ok(v);
                    }
                }
                last_err = "纯 JSON 兜底：模型未返回可解析的 JSON 对象".into();
            }
            Err(e) => last_err = format!("纯 JSON 兜底：响应解析失败: {}", e),
        },
        Err(e) => last_err = format!("纯 JSON 兜底：请求失败: {}", e),
    }
    Err(with_hint(last_err))
}

/// 批量生成嵌入向量（OpenAI 兼容 /embeddings，每批 ≤20 条）
pub fn embed_batch(s: &LlmSettings, texts: &[String]) -> Result<Vec<Vec<f32>>, String> {
    let _llm_guard = LLM_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let (emb_base, emb_key) = s.embedding_endpoint();
    let base = emb_base.trim_end_matches('/');
    let url = format!("{}/embeddings", base);
    let body = json!({ "model": s.embedding_model, "input": texts });
    let t0 = std::time::Instant::now();
    let resp = agent()
        .post(&url)
        .set("Authorization", &format!("Bearer {}", emb_key))
        .send_json(body)
        .map_err(|e| format!("Embedding API 请求失败: {}", e))?;
    let data: Value = resp
        .into_json()
        .map_err(|e| format!("Embedding 响应解析失败: {}", e))?;
    // 用量统计：embedding 也计入（channel='embedding'，completion 恒 0）
    record_usage("embedding", &s.embedding_model, &data, t0.elapsed());
    let mut items: Vec<Value> = data
        .get("data")
        .and_then(|d| d.as_array())
        .cloned()
        .unwrap_or_default();
    items.sort_by_key(|it| it.get("index").and_then(|i| i.as_u64()).unwrap_or(0));
    let mut out = Vec::with_capacity(items.len());
    for it in items {
        let vec: Vec<f32> = it
            .get("embedding")
            .and_then(|e| e.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_f64().map(|f| f as f32))
                    .collect()
            })
            .unwrap_or_default();
        out.push(vec);
    }
    Ok(out)
}

/// 重排序（Cohere/Jina 兼容 POST {base}/rerank，LiteLLM 网关同形状）。
/// 返回按相关度降序的 (documents 下标, relevance_score)；调用方据此重排候选。
/// 与 rerank 端点交互的内容 = 条款查询文本 + 候选检测项文本（属外发字段类别中的
/// 「检测项名称/试验方法」，通道告知见前端 egress.js）。
pub fn rerank(
    s: &LlmSettings,
    query: &str,
    documents: &[String],
) -> Result<Vec<(usize, f64)>, String> {
    let (base_raw, key) = s.rerank_endpoint();
    let base = base_raw.trim_end_matches('/');
    let url = format!("{}/rerank", base);
    let body = json!({ "model": s.rerank_model, "query": query, "documents": documents });
    let t0 = std::time::Instant::now();
    let resp = agent()
        .post(&url)
        .set("Authorization", &format!("Bearer {}", key))
        .send_json(body)
        .map_err(|e| format!("Rerank API 请求失败: {}", e))?;
    let data: Value = resp
        .into_json()
        .map_err(|e| format!("Rerank 响应解析失败: {}", e))?;
    // 用量统计：rerank 无 completion，token 记 0，仅耗时可比
    record_usage("rerank", &s.rerank_model, &data, t0.elapsed());
    let mut hits: Vec<(usize, f64)> = data
        .get("results")
        .and_then(|r| r.as_array())
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|r| {
            let idx = r.get("index").and_then(|v| v.as_u64())? as usize;
            let score = r.get("relevance_score").and_then(|v| v.as_f64())?;
            Some((idx, score))
        })
        .collect();
    hits.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    Ok(hits)
}

/// 非结构化调用：返回模型 content 字符串（用于设置页「测试连接」）。
/// 与 structured_call 共享 LLM_LOCK 串行化 + 思考模式关闭逻辑（P5 阶段 A：前端 testConnection 下沉）。
pub fn chat(s: &LlmSettings, prompt: &str) -> Result<String, String> {
    let _llm_guard = LLM_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let base = s.base_url.trim_end_matches('/');
    let url = format!("{}/chat/completions", base);
    let mut options = json!({ "num_ctx": 32768 });
    if !s.enable_thinking {
        options["think"] = json!(false);
    }
    let mut body = json!({
        "model": s.model,
        "temperature": s.temperature,
        "messages": [{ "role": "user", "content": prompt }],
        "max_tokens": 16,
        "options": options
    });
    if !s.enable_thinking {
        body["reasoning_effort"] = json!("none");
        body["enable_thinking"] = json!(false);
        body["think"] = json!(false);
    }
    let data: Value = agent()
        .post(&url)
        .set("Authorization", &format!("Bearer {}", s.api_key))
        .send_json(body)
        .map_err(|e| format!("请求失败: {}", e))?
        .into_json()
        .map_err(|e| format!("响应解析失败: {}", e))?;
    let content = data["choices"][0]["message"]["content"]
        .as_str()
        .unwrap_or("")
        .to_string();
    Ok(content)
}

/// P5 阶段 A：前端结构化 LLM 调用下沉到 Rust（复用 structured_call）。
/// 前端传 prompt + JSON Schema（zod 转），Rust 返回结构化 JSON，前端用 zod 校验。
/// P5 阶段 A：前端非结构化 LLM 调用下沉到 Rust（设置页「测试连接」）。
/// 模型列表请求该用哪个 key（纯函数，便于单测）：
/// - 表单里填了 → 用表单的（用户可能正在试另一个端点/另一个 key）；
/// - 表单留空 → 仅当请求地址就是设置里已配置的 LLM 地址，才回退已存密钥。
///   已存的 key 属于那个端点，不能顺手发给用户在表单里手填的陌生地址
///   （与 WP-04 出境边界同一口径：凭据也不得出境到未确认的主机）。
pub fn resolve_models_key(
    passed: &str,
    requested_base: &str,
    configured_base: &str,
    stored: Option<&str>,
) -> String {
    let p = passed.trim();
    if !p.is_empty() {
        return p.to_string();
    }
    let norm = |s: &str| s.trim().trim_end_matches('/').to_string();
    if !configured_base.trim().is_empty() && norm(configured_base) == norm(requested_base) {
        stored.map(|s| s.trim().to_string()).unwrap_or_default()
    } else {
        String::new()
    }
}

/// 401/403 时补可操作提示：LiteLLM 等代理要求 sk- 开头的虚拟 key，
/// 本地 Ollama 的占位 key（"ollama"）发给这类端点会被拒。
pub fn with_auth_hint(msg: String) -> String {
    if msg.contains("status code 401") || msg.contains("status code 403") {
        format!(
            "{}（鉴权被拒：确认 API Key 已填写且属于该端点 —— LiteLLM 类代理要求 sk- 开头的虚拟 key）",
            msg
        )
    } else {
        msg
    }
}

/// 设置页「填写地址后自动加载模型列表」：GET {baseURL}/models（OpenAI 兼容）。
/// 前端 webview 直连第三方端点会被 CORS 拦截，故经 Rust 代理。
/// 短超时（10s）：设置页交互场景，不应像推理调用那样等 600s。
/// key 解析见 resolve_models_key：表单留空且地址即已配置端点时回退已存密钥
/// （密钥存于 keyring/blob，表单里不回显，留空是常态而非错误）。
/// 从 /models 响应提取 id；mode 非空时按条目 mode 字段过滤
/// （LiteLLM 网关返回 mode=chat/embedding/rerank）。
/// 无 mode 字段的条目始终保留：Ollama 等不返 mode，不能因筛选把下拉列表清空。
pub fn model_ids_from_data(data: &Value, mode: Option<&str>) -> Vec<String> {
    data.get("data")
        .and_then(|d| d.as_array())
        .map(|arr| {
            arr.iter()
                .filter(|it| match (mode, it.get("mode").and_then(|v| v.as_str())) {
                    (Some(want), Some(got)) => got.eq_ignore_ascii_case(want),
                    _ => true,
                })
                .filter_map(|it| it.get("id").and_then(|v| v.as_str()).map(String::from))
                .collect()
        })
        .unwrap_or_default()
}

/// LLM/embedding 用量统计（完善统计）：把缓冲中的用量记录落库（llm_usage 表），
/// 并返回聚合结果：总量 + 按模型明细 + 本次落库数。前端轮询本命令即天然驱动落库
/// （流水线在后台线程跑，只有这里能拿到 DB 连接）。
// ---- WP-4 抽取（壳 desktop-app/src/commands/import/llm.rs → impl）----
pub fn llm_structured_call_impl(
    db: &crate::db::DbState,
    prompt: String,
    schema: Value,
    temperature: Option<f64>,
    label: Option<String>,
) -> Result<Value, String> {
    let conn = db.lock();
    let settings = load_settings(&conn)?;
    drop(conn);
    if let Some(l) = &label {
        blog::log(&format!("[LLM] 前端调用: {}", l));
    }
    structured_call(&settings, temperature, &prompt, &schema)
}

// ---- WP-4 抽取（壳 desktop-app/src/commands/import/llm.rs → impl）----
pub fn llm_chat_impl(db: &crate::db::DbState, prompt: String) -> Result<String, String> {
    let conn = db.lock();
    let settings = load_settings(&conn)?;
    drop(conn);
    chat(&settings, &prompt)
}

// ---- WP-4 抽取（壳 desktop-app/src/commands/import/llm.rs → impl）----
pub fn llm_list_models_impl(
    db: &crate::db::DbState,
    base_url: String,
    api_key: String,
    mode: Option<String>,
) -> Result<Vec<String>, String> {
    let base = base_url.trim().trim_end_matches('/');
    if base.is_empty() {
        return Err("Base URL 为空".into());
    }
    let configured = {
        let conn = db.lock();
        load_settings(&conn).ok()
    };
    let key = match &configured {
        Some(s) => resolve_models_key(&api_key, base, &s.base_url, Some(&s.api_key)),
        None => api_key.trim().to_string(),
    };
    let url = format!("{}/models", base);
    let resp = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(10))
        .build()
        .get(&url)
        .set("Authorization", &format!("Bearer {}", key))
        .call()
        .map_err(|e| with_auth_hint(format!("请求失败: {}", e)))?;
    let data: Value = resp
        .into_json()
        .map_err(|e| format!("响应解析失败: {}", e))?;
    let ids = model_ids_from_data(&data, mode.as_deref());
    if ids.is_empty() {
        return Err(
            "端点未返回模型列表（确认 Base URL 以 /v1 结尾，如 http://127.0.0.1:11434/v1）".into(),
        );
    }
    Ok(ids)
}

// ---- WP-4 抽取（壳 desktop-app/src/commands/import/llm.rs → impl）----
pub fn llm_usage_stats_impl(db: &crate::db::DbState) -> Result<Value, String> {
    let rows = drain_usage_buffer();
    let conn = db.lock();
    if !rows.is_empty() {
        for (channel, model, in_tok, out_tok, total, ms) in &rows {
            conn.execute(
                "INSERT INTO llm_usage (model, channel, prompt_tokens, completion_tokens, total_tokens, duration_ms) VALUES (?1,?2,?3,?4,?5,?6)",
                rusqlite::params![model, channel, in_tok, out_tok, total, ms],
            )
            .map_err(|e| format!("llm_usage 落库失败: {}", e))?;
        }
    }
    let mut stmt = conn
        .prepare(
            "SELECT model, channel, COUNT(*) AS calls,
                    COALESCE(SUM(prompt_tokens),0), COALESCE(SUM(completion_tokens),0),
                    COALESCE(SUM(total_tokens),0), COALESCE(SUM(duration_ms),0)
             FROM llm_usage GROUP BY model, channel ORDER BY calls DESC",
        )
        .map_err(|e| e.to_string())?;
    let by_model: Vec<Value> = stmt
        .query_map([], |r| {
            Ok(json!({
                "model": r.get::<_, String>(0)?,
                "channel": r.get::<_, String>(1)?,
                "calls": r.get::<_, i64>(2)?,
                "promptTokens": r.get::<_, i64>(3)?,
                "completionTokens": r.get::<_, i64>(4)?,
                "totalTokens": r.get::<_, i64>(5)?,
                "durationMs": r.get::<_, i64>(6)?,
            }))
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<_, _>>()
        .map_err(|e| e.to_string())?;
    let totals: (i64, i64, i64, i64, i64) = conn
        .query_row(
            "SELECT COUNT(*), COALESCE(SUM(prompt_tokens),0), COALESCE(SUM(completion_tokens),0),
                    COALESCE(SUM(total_tokens),0), COALESCE(SUM(duration_ms),0) FROM llm_usage",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .unwrap_or((0, 0, 0, 0, 0));
    Ok(json!({
        "flushed": rows.len(),
        "pending": usage_buffer_len(),
        "totals": {
            "calls": totals.0,
            "promptTokens": totals.1,
            "completionTokens": totals.2,
            "totalTokens": totals.3,
            "durationMs": totals.4,
        },
        "byModel": by_model,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_ids_mode_filter() {
        let data = json!({ "data": [
            { "id": "chatm", "mode": "chat" },
            { "id": "embm", "mode": "embedding" },
            { "id": "rrm", "mode": "rerank" },
            { "id": "nomode" }
        ] });
        assert_eq!(
            model_ids_from_data(&data, Some("embedding")),
            vec!["embm", "nomode"]
        );
        assert_eq!(model_ids_from_data(&data, Some("rerank")).len(), 2);
        assert_eq!(model_ids_from_data(&data, None).len(), 4);
        // Ollama 风格：全无 mode 字段 → 过滤项退化为不过滤，列表不致为空
        let ollama = json!({ "data": [{ "id": "a" }, { "id": "b" }] });
        assert_eq!(model_ids_from_data(&ollama, Some("embedding")).len(), 2);
    }

    fn test_settings() -> LlmSettings {
        LlmSettings {
            base_url: "http://127.0.0.1:11434/v1".into(),
            api_key: "ollama".into(),
            model: "qwen3.5:9b".into(),
            temperature: 0.7,
            enable_thinking: false,
            embedding_base_url: String::new(),
            embedding_api_key: String::new(),
            embedding_model: "qwen3-embedding:4b".into(),
            rerank_base_url: String::new(),
            rerank_api_key: String::new(),
            rerank_model: String::new(),
            vector_top_k: 10,
            vector_min_score: 0.5,
        }
    }

    fn tiny_schema() -> Value {
        json!({ "type": "object", "properties": { "verdict": { "type": "string" } } })
    }

    /// WP-05：判定链路的解码参数恒为 temp=0 + 固定 seed。
    /// 温度常数若被改回 >0，同一输入的重跑结论会飘（本机 qwen3.5:9b 实测：temp=0.1 三跑三样，
    /// temp=0 三跑逐字一致），而这条链的产物正是结论记录本身 —— 故把常数钉住。
    #[test]
    fn judgment_chain_pins_greedy_decoding() {
        assert_eq!(JUDGMENT_TEMPERATURE, 0.0, "判定链路必须贪心解码（WP-05）");
        let s = test_settings();
        let body = tool_body(&s, JUDGMENT_TEMPERATURE, "p", &tiny_schema(), "required");
        assert_eq!(body["temperature"], json!(0.0));
        assert_ne!(
            body["temperature"],
            json!(s.temperature),
            "判定链路温度不得跟随用户设置"
        );
        assert_eq!(body["seed"], json!(JUDGMENT_SEED));
    }

    /// WP-05：所有请求（含非判定链路）都带 seed，OpenAI 兼容端点忽略未知字段，
    /// 不忽略的端点（vLLM / llama.cpp）才有复现的可能。
    #[test]
    fn every_request_carries_a_seed_and_resolves_temperature_from_override() {
        let s = test_settings();
        let body = tool_body(&s, s.temperature, "p", &tiny_schema(), "required");
        assert_eq!(body["temperature"], json!(0.7));
        assert_eq!(body["seed"], json!(JUDGMENT_SEED));
        let fallback = plain_json_body(&s, s.temperature, "p");
        assert_eq!(fallback["seed"], json!(JUDGMENT_SEED));
        // 兜底路径不带 tools（否则端点仍按 tool_choice 要求返回，达不到「只回 JSON」）
        assert!(fallback.get("tools").is_none());
    }

    /// WP-05 结构性约束：对齐模块里的判定节点必须走 `judgment_call`。
    /// 新增节点若图省事直接 `structured_call(settings, None, …)`，结论会静默变回不可复现，
    /// 且没有任何运行期信号 —— 故在此钉成编译期之外的第二道闸。
    #[test]
    fn alignment_judgment_nodes_use_the_pinned_call() {
        let nodes = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/src/alignment/llm_nodes.rs"
        ))
        .expect("读不到 alignment/llm_nodes.rs");
        let plan = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/src/alignment/check_plan.rs"
        ))
        .expect("读不到 alignment/check_plan.rs");
        // summarize 是唯一「纯生成」节点，保留用户可配温度 ⇒ 只允许 1 处 structured_call
        assert_eq!(
            nodes.matches("structured_call(").count(),
            1,
            "llm_nodes.rs 出现新的非判定调用；判定节点必须用 judgment_call"
        );
        assert_eq!(nodes.matches("judgment_call(").count(), 6);
        assert_eq!(plan.matches("structured_call(").count(), 0);
        assert_eq!(plan.matches("judgment_call(").count(), 1);
    }

    #[test]
    fn test_unwrap_double_encoded_array_string() {
        // 模型把 chapters 数组双重序列化成字符串（真实故障样本形态）
        let arr = json!({ "chapters": "[{\"chapter_id\": \"1\"}, {\"chapter_id\": \"2\"}]" });
        let out = unwrap_double_encoded(&arr);
        assert_eq!(out["chapters"].as_array().unwrap().len(), 2);
        // 普通字符串不受影响
        let v = json!({ "note": "普通文本" });
        assert!(unwrap_double_encoded(&v)["note"].as_str().is_some());
    }

    #[test]
    fn test_unwrap_double_encoded_missing_brackets() {
        // 真实故障样本 A：首尾括号都丢（逗号分隔的对象串）
        let v = json!({
            "chapters": "{\"chapter_id\": \"1\", \"title\": \"范围\"}, {\"chapter_id\": \"2\", \"title\": \"术语\"}"
        });
        let out = unwrap_double_encoded(&v);
        let arr = out["chapters"].as_array().expect("应解包为数组");
        assert_eq!(arr.len(), 2);
        assert_eq!(arr[0]["chapter_id"], "1");
        // 真实故障样本 B：只丢首括号（保留尾 ]）
        let v3 = json!({
            "chapters": "{\"chapter_id\": \"1\"}, {\"chapter_id\": \"2\"}]"
        });
        let out3 = unwrap_double_encoded(&v3);
        assert_eq!(out3["chapters"].as_array().unwrap().len(), 2);
        // 普通中文文本（含花括号但非 JSON）不受影响
        let v2 = json!({ "note": "{见附录}，{见表3}" });
        assert!(unwrap_double_encoded(&v2)["note"].as_str().is_some());
    }

    #[test]
    fn test_unwrap_double_encoded_nested_and_plain() {
        let v = json!({
            "items": [{ "sub": "[{\"a\": 1}]" }, { "sub": "正常文本" }],
            "keep": "[1, 2] 不是合法 JSON 字段值"
        });
        let out = unwrap_double_encoded(&v);
        assert!(out["items"][0]["sub"].as_array().is_some());
        assert!(out["items"][1]["sub"].as_str().is_some());
        // 整体不是合法 JSON → 保持字符串
        assert!(out["keep"].as_str().is_some());
    }

    #[test]
    fn test_extract_json_object_plain() {
        let v = extract_json_object(r#"{"test_items": []}"#).unwrap();
        assert!(v.get("test_items").is_some());
    }

    #[test]
    fn test_extract_json_object_markdown_fence() {
        // 模型偶发用 ```json 围栏包裹
        let s = "```json\n{\"test_items\": [{\"name\": \"x\"}]}\n```";
        let v = extract_json_object(s).unwrap();
        assert_eq!(v["test_items"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn test_extract_json_object_surrounding_text() {
        // JSON 前后带解释文字
        let s = "好的，以下是提取结果：\n{\"test_items\": []}\n希望对你有帮助。";
        let v = extract_json_object(s).unwrap();
        assert!(v.get("test_items").is_some());
    }

    #[test]
    fn test_extract_json_object_empty_or_garbage() {
        assert!(extract_json_object("").is_none());
        assert!(extract_json_object("   \n  ").is_none());
        // 纯文本无 JSON
        assert!(extract_json_object("抱歉，我无法处理这个请求。").is_none());
        // 数组不是对象 → 拒绝
        assert!(extract_json_object("[1,2,3]").is_none());
    }

    #[test]
    fn test_extract_json_object_nested_braces() {
        // 嵌套对象：首个 { 到末个 } 子串
        let s = "结果：{\"a\": {\"b\": 1}} 完毕";
        let v = extract_json_object(s).unwrap();
        assert_eq!(v["a"]["b"], 1);
    }

    /// 用量缓冲：record_usage 解析 usage 入缓冲，drain 取出并清空；无 usage 记 0
    #[test]
    fn usage_buffer_records_and_drains() {
        // 单测串行性：先清掉其他测试可能留下的缓冲
        drain_usage_buffer();
        let data = json!({ "usage": { "prompt_tokens": 120, "completion_tokens": 34 } });
        record_usage("chat", "m1", &data, std::time::Duration::from_millis(250));
        // 端点不回传 usage → tokens 全 0，但调用仍被计数
        record_usage(
            "embedding",
            "e1",
            &json!({}),
            std::time::Duration::from_millis(50),
        );
        let rows = drain_usage_buffer();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0], ("chat".into(), "m1".into(), 120, 34, 154, 250));
        assert_eq!(rows[1], ("embedding".into(), "e1".into(), 0, 0, 0, 50));
        // 取空后缓冲为空
        assert_eq!(usage_buffer_len(), 0);
    }

    /// 模型列表 key 解析：表单填了用表单的；留空且地址即已配置端点才回退已存 key
    #[test]
    fn models_key_prefers_form_and_falls_back_only_to_configured_endpoint() {
        // 表单填了 → 原样用（用户在试别的 key）
        assert_eq!(
            resolve_models_key(
                "sk-form",
                "http://h:4000/v1",
                "http://h:4000/v1",
                Some("sk-stored")
            ),
            "sk-form"
        );
        // 留空 + 地址就是已配置端点（尾斜杠/空格差异容忍）→ 回退已存 key
        assert_eq!(
            resolve_models_key(
                "",
                "http://h:4000/v1",
                "http://h:4000/v1/",
                Some("sk-stored")
            ),
            "sk-stored"
        );
        // 留空 + 地址是手填的陌生端点 → 不回退（已存凭据不发往陌生主机）
        assert_eq!(
            resolve_models_key(
                "",
                "http://evil:9/v1",
                "http://h:4000/v1",
                Some("sk-stored")
            ),
            ""
        );
        // 未配置过端点 / 无已存 key → 空串（不带 Authorization 值）
        assert_eq!(
            resolve_models_key("", "http://h:4000/v1", "", Some("sk-stored")),
            ""
        );
        assert_eq!(
            resolve_models_key("", "http://h:4000/v1", "http://h:4000/v1", None),
            ""
        );
    }

    /// 401/403 补可操作提示；其它错误原样
    #[test]
    fn auth_error_gets_actionable_hint() {
        let hinted = with_auth_hint("请求失败: status code 401".into());
        assert!(hinted.contains("status code 401"));
        assert!(hinted.contains("sk-"), "401 必须给出 key 提示");
        assert_eq!(
            with_auth_hint("请求失败: timeout".into()),
            "请求失败: timeout"
        );
    }
}
