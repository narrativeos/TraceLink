// ============================================================================
// 数据外发判定（WP-04 / §10 H3）：纯逻辑，无 React、无 Tauri、无网络
// ----------------------------------------------------------------------------
// 单机信任模型下，「报告与标准全文出境」是本应用最重的一条隐私/保密边界：
// ISO/IEC 17025 §7.1 要求检测机构对客户数据保密，而配置一个非本机 LLM 端点
// 即意味着文档正文会作为请求体发给第三方 —— 默认对接本地 Ollama 掩盖了这件事。
// 本模块只回答三个问题：哪些通道不在本机、外发的是哪些字段类别、告知文案长什么样。
// 交互（确认框）与落库（egressAck）在 src/utils/egressConfirm.js。
//
// 口径：只有回环地址算本机。局域网 / 内网域名的推理服务器同样算外发 ——
// 数据离开了这台机器、离开了机器 owner 的控制范围，保密义务审查关心的是这个。
// ============================================================================

/** 外发字段类别（逐项核对自 prompt 构造器，不得虚列也不得漏列） */
export const EGRESS_FIELD_CATEGORIES = [
  "报告标识与设备信息：报告编号、产品名称/型号、电压等级/容量、制造厂、送检与签发日期",
  "报告正文与检测数据：章节标题与原文节选、检测项名称、试验方法、实测值（含单位）、单项与总体结论",
  "标准原文：标准号、条款号与标题、条款正文、指标名与限值",
  "中间产物：上述内容组合成的审查上下文，以及上一轮的判定结果",
];

/** 触发外发的操作（用户可能在任一环节没意识到数据已出境） */
export const EGRESS_TRIGGERS = [
  "导入报告 / 导入标准（正文分段标引）",
  "执行对齐检验（逐条款判定与总结）",
  "建立向量索引（条款与检测项文本向量化）",
  "匹配前候选精排（条款查询与候选检测项文本送 rerank 端点）",
  "设置页「测试连接」与模型列表加载（含 API key）",
];

const CHANNEL_LABEL = {
  chat: "对话 / 结构化抽取",
  embedding: "向量化（embedding）",
  rerank: "重排序（rerank，条款→候选检测项精排）",
};

const DEFAULT_CANCEL_HINT = "取消则不保存本次设置，可在接口地址改回 127.0.0.1 后再保存。";

/**
 * 端点分类：`local`（回环）/ `remote`（含局域网与内网域名）/ `unconfigured`（留空）。
 * 无法解析的非空地址按 `remote` 处理 —— 宁可多提示一次，不放过一次出境。
 */
export function classifyEndpoint(raw) {
  const host = parsedHost(raw);
  if (host === null) return String(raw ?? "").trim() ? "remote" : "unconfigured";
  return isLoopback(host) ? "local" : "remote";
}

/**
 * 归一化主机名（跨语言契约测试用，与 Rust 侧 `net_class::parse_host` 同语义）：
 * 小写、去 IPv6 中括号；空串或解析不出主机 → null。
 */
export function parsedHost(raw) {
  const url = String(raw ?? "").trim();
  if (!url) return null;
  const h = parseHost(url);
  if (h === null) return null;
  return h.replace(/^\[|\]$/g, "").toLowerCase();
}

function parseHost(url) {
  const withScheme = url.includes("://") ? url : `http://${url}`;
  try {
    return new URL(withScheme).hostname;
  } catch {
    return null;
  }
}

function isLoopback(h) {
  if (h === "localhost" || h === "::" || h === "0.0.0.0") return true;
  if (h.endsWith(".localhost")) return true;
  if (isIpv4Loopback(h)) return true;
  return h === "::1";
}

/**
 * 点分 IPv4 回环（127/8，含 WHATWG 会把 `127.1` 展开成 `127.0.0.1` 的缩写形态）。
 * 不能用 `^127\.` 草率判定：`127.0.0.1.evil.com` 同样以 `127.` 开头，却是公网域名 ——
 * 判成本地等于把一次出境写成「本地」，告知与归因都会失效（契约 fixture 已钉住此例）。
 */
function isIpv4Loopback(h) {
  const parts = h.split(".");
  if (parts.length < 2 || parts.length > 4 || parts[0] !== "127") return false;
  return parts.every((p) => /^\d{1,3}$/.test(p) && Number(p) <= 255);
}

/** 展示用主机标签：`host[:port]`（默认端口省略），未配置时为空串 */
export function endpointLabel(raw) {
  const url = String(raw ?? "").trim();
  if (!url) return "";
  const withScheme = url.includes("://") ? url : `http://${url}`;
  try {
    const u = new URL(withScheme);
    return u.port ? `${u.hostname}:${u.port}` : u.hostname;
  } catch {
    return url;
  }
}

/**
 * 出站通道清单：chat = LLM 接口；embedding = 向量化接口；rerank = 重排序接口
 *（后两者留空跟随 chat，口径与 settings.js::getEmbeddingEndpoint /
 * getRerankEndpoint 一致 —— 跟随即同样出境）。
 * rerank 是可选通道：仅配置了 rerankModel（会真实发请求）才列入告知。
 */
export function egressChannels(s) {
  const settings = s || {};
  const chatBase = String(settings.baseURL ?? "").trim();
  const embBase = String(settings.embeddingBaseURL ?? "").trim() || chatBase;
  const channels = [
    { kind: "chat", baseURL: chatBase, model: settings.model || "", host: endpointLabel(chatBase) },
    {
      kind: "embedding",
      baseURL: embBase,
      model: settings.embeddingModel || "",
      host: endpointLabel(embBase),
      followsChat: !String(settings.embeddingBaseURL ?? "").trim(),
    },
  ];
  if (String(settings.rerankModel ?? "").trim()) {
    const rrBase = String(settings.rerankBaseURL ?? "").trim() || chatBase;
    channels.push({
      kind: "rerank",
      baseURL: rrBase,
      model: settings.rerankModel,
      host: endpointLabel(rrBase),
      followsChat: !String(settings.rerankBaseURL ?? "").trim(),
    });
  }
  return channels;
}

/** 目标地址不在本机的通道 */
export function remoteChannels(s) {
  return egressChannels(s).filter((c) => c.baseURL && classifyEndpoint(c.baseURL) === "remote");
}

/** 远端主机集（按通道序去重） */
export function remoteHosts(s) {
  const out = [];
  for (const c of remoteChannels(s)) if (!out.includes(c.host)) out.push(c.host);
  return out;
}

/** 用户已显式确认过的主机集；记录损坏（非预期形状）时视为「从未确认」 */
export function acknowledgedHosts(s) {
  const ack = (s || {}).egressAck;
  if (!ack || typeof ack !== "object" || !Array.isArray(ack.hosts)) return [];
  return ack.hosts.filter((h) => typeof h === "string");
}

/**
 * 需要告知、但用户尚未确认过的主机。
 * ack 只覆盖「当次确认时的主机集」：新增主机、或移除后又重新添加的主机，都要再确认一次。
 */
export function unackedRemoteHosts(s) {
  const acked = acknowledgedHosts(s);
  return remoteHosts(s).filter((h) => !acked.includes(h));
}

/**
 * 告知文案（确认框正文）。无远端通道时返回空串 —— 本机推理不出境，无需打断。
 * @param {object} s 设置对象
 * @param {string} [cancelHint] 取消语义的说明；保存路径与启动路径不同，由调用方给
 */
export function egressNotice(s, cancelHint = DEFAULT_CANCEL_HINT) {
  const remotes = remoteChannels(s);
  if (!remotes.length) return "";
  const lines = remotes.map(
    (c) =>
      `· ${CHANNEL_LABEL[c.kind]}：${c.host}${c.model ? `（模型 ${c.model}）` : ""}${
        c.kind !== "chat" && c.followsChat ? " [跟随上方 LLM 接口]" : ""
      }`
  );
  return [
    "数据外发确认",
    "",
    "下列 LLM 接口不在本机，文档正文将离开这台机器：",
    ...lines,
    "",
    "确认后，TraceLink 会在这些请求里发送：",
    ...EGRESS_FIELD_CATEGORIES.map((c) => `· ${c}`),
    "",
    "触发时机：" + EGRESS_TRIGGERS.join("；") + "。",
    "",
    "检测机构对客户数据负保密义务（ISO/IEC 17025 §7.1 / CMA 相关要求）。",
    "请确认上述地址确由你所在机构授权处理这些数据。",
    cancelHint,
  ].join("\n");
}

/**
 * 确认框「取消」的语义就是不改主机集 —— 只有点「确定」才写回这份记录。
 */
export function egressAckFor(s, at) {
  return { hosts: remoteHosts(s), at };
}
