// ============================================================================
// WP-04 数据外发判定（src/llm/egress.js）单测 —— 纯逻辑，无 React / 无 Tauri
// ----------------------------------------------------------------------------
// 覆盖：端点分类（本机 / 远端 / 未配置 / 解析失败按远端）、远端通道枚举、
//       已告知主机集（egressAck）与未告知主机的差集、告知文案内容。
// ============================================================================
import {
  EGRESS_FIELD_CATEGORIES,
  classifyEndpoint,
  egressChannels,
  endpointLabel,
  parsedHost,
  remoteChannels,
  remoteHosts,
  unackedRemoteHosts,
  acknowledgedHosts,
  egressAckFor,
  egressNotice,
} from "../src/llm/egress.js";
import { readFileSync } from "node:fs";

let pass = 0,
  fail = 0;
function t(name, actual, expected) {
  const ok = JSON.stringify(actual) === JSON.stringify(expected);
  if (ok) {
    pass++;
  } else {
    fail++;
    console.error(`FAIL ${name}: got ${JSON.stringify(actual)}, want ${JSON.stringify(expected)}`);
  }
}
function tTrue(name, cond) {
  if (cond) {
    pass++;
  } else {
    fail++;
    console.error(`FAIL ${name}: expected truthy`);
  }
}

// ---- 端点分类 ----
t("本机 IPv4", classifyEndpoint("http://127.0.0.1:11434/v1"), "local");
t("本机 IPv4 变体（127/8 全段）", classifyEndpoint("http://127.8.9.10:11434/v1"), "local");
t("本机 localhost", classifyEndpoint("http://localhost:11434/v1"), "local");
t("本机 https", classifyEndpoint("https://localhost:8443/v1"), "local");
t("本机 IPv6", classifyEndpoint("http://[::1]:11434/v1"), "local");
t("缺省协议前缀", classifyEndpoint("127.0.0.1:11434/v1"), "local");
t("*.localhost 后缀", classifyEndpoint("http://ollama.localhost:11434/v1"), "local");
t("通配本机绑定地址", classifyEndpoint("http://0.0.0.0:11434/v1"), "local");
t("远端公有云", classifyEndpoint("https://api.openai.com/v1"), "remote");
t(
  "远端国内兼容端点",
  classifyEndpoint("https://dashscope.aliyuncs.com/compatible-mode/v1"),
  "remote"
);
// 局域网推理服务器：报告离开本机 ⇒ 属外发（本 WP 的口径，见 REMEDIATION_PLAN §10 H3）
t("局域网地址算远端", classifyEndpoint("http://192.168.1.20:8000/v1"), "remote");
t("内网域名算远端", classifyEndpoint("http://llm.lab.internal:11434/v1"), "remote");
t("空串未配置", classifyEndpoint(""), "unconfigured");
t("空白未配置", classifyEndpoint("   "), "unconfigured");
t("缺省未配置", classifyEndpoint(undefined), "unconfigured");
// 解析失败按远端处理（fail closed：宁可多提示一次）
t("非法地址按远端", classifyEndpoint("not a url"), "remote");

// ---- 主机标签 ----
t("标签含端口", endpointLabel("http://127.0.0.1:11434/v1"), "127.0.0.1:11434");
t("默认端口不带", endpointLabel("https://api.openai.com/v1"), "api.openai.com");
t("未配置无标签", endpointLabel(""), "");

// ---- 通道枚举：向量化留空时跟随 LLM 接口 ----
const local = {
  baseURL: "http://127.0.0.1:11434/v1",
  model: "qwen3.5:9b",
  embeddingBaseURL: "",
  embeddingModel: "qwen3-embedding:4b",
};
t("本机无远端通道", remoteHosts(local), []);
t("本机通道数", egressChannels(local).length, 2);
t(
  "本机通道 kind",
  egressChannels(local).map((c) => c.kind),
  ["chat", "embedding"]
);
t("本机告知文案为空", egressNotice(local), "");

const chatOnlyRemote = { ...local, baseURL: "https://api.openai.com/v1", model: "gpt-4o" };
t("LLM 远端 ⇒ 向量化跟随", remoteHosts(chatOnlyRemote), ["api.openai.com"]);
t("跟随产生的远端通道数", remoteChannels(chatOnlyRemote).length, 2);
t(
  "通道带模型",
  remoteChannels(chatOnlyRemote).map((c) => c.model),
  ["gpt-4o", "qwen3-embedding:4b"]
);

const embOnlyRemote = {
  ...local,
  embeddingBaseURL: "https://embed.example.com/v1",
};
t("仅向量化远端", remoteHosts(embOnlyRemote), ["embed.example.com"]);
t(
  "仅向量化远端时 LLM 通道不外发",
  remoteChannels(embOnlyRemote).map((c) => c.kind),
  ["embedding"]
);

const bothRemote = {
  baseURL: "https://api.openai.com/v1",
  model: "gpt-4o",
  embeddingBaseURL: "http://192.168.1.20:8000/v1",
  embeddingModel: "bge-m3",
};
t("两通道各自远端按通道序去重", remoteHosts(bothRemote), ["api.openai.com", "192.168.1.20:8000"]);

// ---- 已告知主机集 ----
t("无 ack 记录 ⇒ 全部未告知", unackedRemoteHosts(bothRemote), [
  "api.openai.com",
  "192.168.1.20:8000",
]);
t("本机配置永无未告知", unackedRemoteHosts(local), []);
const acked = {
  ...bothRemote,
  egressAck: { hosts: ["api.openai.com", "192.168.1.20:8000"], at: "2026-09-23T00:00:00Z" },
};
t("已告知后差集为空", unackedRemoteHosts(acked), []);
t("ack 读取主机集", acknowledgedHosts(acked), ["api.openai.com", "192.168.1.20:8000"]);
t("损坏的 ack 视为未告知", unackedRemoteHosts({ ...bothRemote, egressAck: "x" }), [
  "api.openai.com",
  "192.168.1.20:8000",
]);
// 换掉一个主机 ⇒ 新的那个需重新告知；旧主机即便仍留在 ack 里也不影响
const hostSwapped = {
  ...acked,
  embeddingBaseURL: "https://new-embed.example.com/v1",
};
t("新增远端主机需再告知", unackedRemoteHosts(hostSwapped), ["new-embed.example.com"]);
// 远端主机被移除后重新添加 ⇒ 需再告知（ack 只覆盖当次确认时的主机集）
t(
  "移除后重新添加需再告知",
  unackedRemoteHosts({ ...bothRemote, egressAck: { hosts: ["api.openai.com"], at: "x" } }),
  ["192.168.1.20:8000"]
);

// ---- 确认后写回的记录（时间戳由调用方注入，保证可测）----
t("ack 记录当次全部远端主机", egressAckFor(bothRemote, "2026-09-23T10:00:00Z"), {
  hosts: ["api.openai.com", "192.168.1.20:8000"],
  at: "2026-09-23T10:00:00Z",
});
t("本机配置 ack 为空集", egressAckFor(local, "2026-09-23T10:00:00Z"), {
  hosts: [],
  at: "2026-09-23T10:00:00Z",
});
t(
  "ack 写回后即无未告知主机",
  unackedRemoteHosts({ ...bothRemote, egressAck: egressAckFor(bothRemote, "x") }),
  []
);

// ---- 告知文案 ----
const notice = egressNotice(bothRemote);
tTrue("文案非空", notice.length > 0);
tTrue("文案列出 LLM 主机", notice.includes("api.openai.com"));
tTrue("文案列出向量化主机", notice.includes("192.168.1.20:8000"));
tTrue("文案列出模型名", notice.includes("gpt-4o") && notice.includes("bge-m3"));
for (const cat of EGRESS_FIELD_CATEGORIES) {
  tTrue(`文案含字段类别「${cat.slice(0, 12)}…」`, notice.includes(cat));
}
tTrue("文案写明保密义务依据", notice.includes("ISO/IEC 17025"));
tTrue("文案写明取消即不保存", notice.includes("不保存"));
// 启动路径的取消语义不同（不改设置，只是不记录确认），尾句由调用方按场景给
t(
  "取消尾句可替换",
  egressNotice(bothRemote, "取消则不记录本次确认。").includes("取消则不记录本次确认。"),
  true
);
t(
  "替换后原默认尾句不再出现",
  egressNotice(bothRemote, "取消则不记录本次确认。").includes("取消则不保存本次设置"),
  false
);
tTrue("文案不出现虚构的「客户名称」字段", !notice.includes("客户名称"));
// 本机配置不产生任何文案
t(
  "本机文案仍为空",
  egressNotice({
    ...bothRemote,
    baseURL: "http://localhost:11434/v1",
    embeddingBaseURL: "http://localhost:11434/v1",
  }),
  ""
);

// ---- 同形域名不得判为本地（WP-04 遗留缺陷，由 WP-05 契约 fixture 暴露并修复）----
t("127 前缀的公网域名算远端", classifyEndpoint("http://127.0.0.1.evil.com/v1"), "remote");
t("127 缩写形态仍算本地", classifyEndpoint("http://127.1:1/"), "local");
t("越界八位组算远端", classifyEndpoint("http://127.0.0.999/"), "remote");

// ---- 跨语言契约（WP-05/H3）：与 src-tauri/src/net_class.rs 共用同一份用例 ----
// 外发告知走 JS、结论归因走 Rust，判据必须逐例一致；否则会出现「告知说本地、
// 记录写远端」，或更糟的「告知漏报」。用例文件是唯一事实源，两侧各自读取。
const contract = JSON.parse(
  readFileSync(new URL("./fixtures/endpoint_class.json", import.meta.url), "utf8")
);
for (const c of contract.cases) {
  t(`契约 host ${JSON.stringify(c.url)}`, parsedHost(c.url), c.expect_host);
  t(`契约 class ${JSON.stringify(c.url)}`, classifyEndpoint(c.url), c.expect_class);
}
tTrue("契约用例数足够（>=20）", contract.cases.length >= 20);

console.log(`\n${pass} passed, ${fail} failed`);
process.exit(fail ? 1 : 0);
