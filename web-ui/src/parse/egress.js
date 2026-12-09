// ============================================================================
// 解析通道出境判定与探活提示（纯函数层：不 import，测试可直接测）
// ----------------------------------------------------------------------------
// 为什么单独一层：解析通道的「会不会把 PDF 全文送出去」是安全声明（README 安全说明
// 第 1 条），判错即误导（红线 R-I8）。判据必须与后端 `net_class` 一致 —— 本层只读
// 后端回传的 `endpoint_class`，绝不自己猜「看着像本机」。
// ============================================================================

// URL → 主机（提示文案用；解析不出来就原样显示，不假装是本机）
function hostOf(base) {
  if (!base) return "";
  try {
    return new URL(base).host || base;
  } catch {
    return base;
  }
}

/**
 * 远端主机清单（endpoint_class 由后端 net_class 判定，与 LLM 通道同一判据）
 */
export function remoteParseHosts(s) {
  const cls = s?.endpoint_class || {};
  return [
    cls.mineru !== "local" ? hostOf(s?.mineru_base) : "",
    cls.popo !== "local" ? hostOf(s?.popo_base) : "",
  ].filter(Boolean);
}

/**
 * 出境提示（如实描述：解析外送的是 PDF 全文，比 LLM 文本出境更重）
 * tone: ok 不出境 / warn 已授权出境 / err 指向远端但开关未开（提交会被后端拒绝）
 */
export function parseEgressNote(s) {
  const hosts = remoteParseHosts(s);
  if (!hosts.length) {
    return { tone: "ok", text: "数据出境：两个解析端点均在本机，PDF 全文不出境。" };
  }
  if (s?.allow_remote) {
    return {
      tone: "warn",
      text: `数据出境：已允许远端解析，PDF 全文（含版面与图片）将发送至 ${hosts.join("、")}。`,
    };
  }
  return {
    tone: "err",
    text: `数据出境：解析端点指向非本机主机（${hosts.join("、")}），当前未打开「允许远端解析服务」⇒ 提交解析会被拒绝。`,
  };
}

/**
 * 探活结果 → 可操作文案（服务没起不是代码的错，要给下一步，而不是只说「失败」）
 * 「未开启本机文件来源」单独一条：MinerU 需要 --allow-local-source 才能收本机路径。
 */
export function probeIssueNote(probe) {
  if (!probe) return [];
  const issues = [];
  if (!probe.mineru?.ok) {
    issues.push(`MinerU 不可用（${probe.mineru?.error || "未知错误"}）：确认服务已启动且地址正确`);
  } else if (!probe.mineru.supports_local_source) {
    issues.push("MinerU 未开启本机文件来源（--allow-local-source）：本机 PDF 无法提交");
  }
  if (!probe.popo?.ok) {
    issues.push(`Popo 不可用（${probe.popo?.error || "未知错误"}）：确认服务已启动且地址正确`);
  }
  return issues;
}
