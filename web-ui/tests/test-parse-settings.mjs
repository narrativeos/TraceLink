// ============================================================================
// 解析链路前端纯逻辑：默认值 / 出境判定 / 探活提示 / 阶段名与后端一致
// ----------------------------------------------------------------------------
// 钉住三处最容易漂移、且错了就误导人的东西：
//   ① 默认端口必须是实测本机端口（上游 Popo 代码默认 8440，照抄即静默失效）；
//   ② 出境提示只能信后端 `net_class` 的 endpoint_class —— 前端自己猜「看着像本机」
//      就等于把一条真实出境通道说成不出境（红线 R-I8）；
//   ③ 前端 PARSE_STAGES 的 stage 键必须与 Rust `set_progress("…")` 用的键一一对应，
//      漂移会让进度条静默停在错误阶段上（同 test-command-contract.mjs 的跨语言思路）。
// 用法：node tests/test-parse-settings.mjs
// ============================================================================
import { readFileSync } from "fs";
import { fileURLToPath } from "url";
import { dirname, join } from "path";
import {
  MEASURED_MINERU_BASE,
  MEASURED_POPO_BASE,
  PARSE_DEFAULTS,
  POPO_MODELS,
  OCR_MODES,
} from "../src/parse/defaults.js";
import { remoteParseHosts, parseEgressNote, probeIssueNote } from "../src/parse/egress.js";
import {
  PARSE_STAGES,
  STD_STAGES,
  RPT_STAGES,
  stagesForKind,
} from "../src/components/import/stageDefs.js";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");

let pass = 0,
  fail = 0;
function t(name, actual, expected) {
  const ok = JSON.stringify(actual) === JSON.stringify(expected);
  if (ok) pass++;
  else {
    fail++;
    console.error(`FAIL ${name}: got ${JSON.stringify(actual)}, want ${JSON.stringify(expected)}`);
  }
}
function ttrue(name, cond, detail = "") {
  if (cond) pass++;
  else {
    fail++;
    console.error(`FAIL ${name}${detail ? ": " + detail : ""}`);
  }
}

// ---- ① 默认端口：JS 侧与 Rust 侧必须同值（实测本机端口，不是上游代码默认值）----
const rustSettings = readFileSync(join(root, "..", "trace-core", "src", "import", "parse", "settings.rs"), "utf8");
ttrue(
  "Rust DEFAULT_MINERU_BASE 与 JS 默认值同值",
  rustSettings.includes(`DEFAULT_MINERU_BASE: &str = "${MEASURED_MINERU_BASE}"`),
  MEASURED_MINERU_BASE
);
ttrue(
  "Rust DEFAULT_POPO_BASE 与 JS 默认值同值",
  rustSettings.includes(`DEFAULT_POPO_BASE: &str = "${MEASURED_POPO_BASE}"`),
  MEASURED_POPO_BASE
);
t("默认 Popo 端口不是上游代码默认 8440", MEASURED_POPO_BASE.includes("8440"), false);
t(
  "默认 tier / ocr_mode / 模型",
  [PARSE_DEFAULTS.tier, PARSE_DEFAULTS.ocr_mode, PARSE_DEFAULTS.popo_model],
  ["standard", "auto", "mineru"]
);
t("远端解析默认关闭（出境门禁默认拒绝）", PARSE_DEFAULTS.allow_remote, false);
t("默认产物格式 = P0 消费的两件", PARSE_DEFAULTS.output_formats, ["markdown", "middle_json"]);
ttrue("默认模型在可选清单内", POPO_MODELS.includes(PARSE_DEFAULTS.popo_model));
ttrue("ocr_mode 三值", OCR_MODES, ["auto", "txt", "ocr"]);

// ---- ② 出境判定：只认后端 endpoint_class，不自行猜本机 ----
t("两端本机 ⇒ 无远端主机", remoteParseHosts({ ...PARSE_DEFAULTS }), []);
t(
  "endpoint_class=remote 才计远端（地址看着像本机也不算）",
  remoteParseHosts({
    ...PARSE_DEFAULTS,
    mineru_base: "http://127.0.0.1:8401",
    endpoint_class: { mineru: "remote", popo: "local" },
  }),
  ["127.0.0.1:8401"]
);
t(
  "坏 URL 原样显示，不假装本机",
  remoteParseHosts({
    mineru_base: "not-a-url",
    popo_base: "",
    endpoint_class: { mineru: "remote", popo: "remote" },
  }),
  ["not-a-url"]
);
t("本机 ⇒ tone ok", parseEgressNote({ ...PARSE_DEFAULTS }).tone, "ok");
t(
  "远端未开开关 ⇒ tone err（提交会被后端拒绝）",
  parseEgressNote({
    ...PARSE_DEFAULTS,
    popo_base: "http://10.0.0.5:8412",
    endpoint_class: { mineru: "local", popo: "remote" },
  }).tone,
  "err"
);
ttrue(
  "远端未开开关的文案点明会被拒绝",
  parseEgressNote({
    ...PARSE_DEFAULTS,
    popo_base: "http://10.0.0.5:8412",
    endpoint_class: { mineru: "local", popo: "remote" },
  }).text.includes("会被拒绝")
);
t(
  "远端已开开关 ⇒ tone warn 且列出主机",
  parseEgressNote({
    ...PARSE_DEFAULTS,
    mineru_base: "https://mineru.example.com",
    allow_remote: true,
    endpoint_class: { mineru: "remote", popo: "local" },
  }),
  {
    tone: "warn",
    text: "数据出境：已允许远端解析，PDF 全文（含版面与图片）将发送至 mineru.example.com。",
  }
);

// ---- 探活提示：服务没起 / 未开本机来源 都要给下一步 ----
t("probe 缺失 ⇒ 无提示", probeIssueNote(null), []);
t(
  "两端可用 ⇒ 无提示",
  probeIssueNote({ mineru: { ok: true, supports_local_source: true }, popo: { ok: true } }),
  []
);
ttrue(
  "MinerU 未开 local source ⇒ 指向 --allow-local-source",
  probeIssueNote({
    mineru: { ok: true, supports_local_source: false },
    popo: { ok: true },
  })[0].includes("--allow-local-source")
);
ttrue(
  "Popo 不可达 ⇒ 提示确认服务已启动",
  probeIssueNote({
    mineru: { ok: true, supports_local_source: true },
    popo: { ok: false, error: "connection_refused" },
  })[0].includes("确认服务已启动")
);
t(
  "两端都不可用 ⇒ 两条提示",
  probeIssueNote({ mineru: { ok: false, error: "timeout" }, popo: { ok: false, error: "timeout" } })
    .length,
  2
);

// ---- ③ 阶段名跨语言契约：PARSE_STAGES ↔ Rust set_progress 的 stage 键 ----
const pipeline = readFileSync(join(root, "..", "trace-core", "src", "import", "parse", "pipeline.rs"), "utf8");
const rustStages = [
  ...new Set([...pipeline.matchAll(/set_progress\(\s*"([a-z_]+)"/g)].map((m) => m[1])),
].sort();
ttrue(
  "Rust set_progress 阶段名已抓到（扫描器不空转）",
  rustStages.length >= 6,
  JSON.stringify(rustStages)
);
t("PARSE_STAGES 与后端阶段键一一对应", PARSE_STAGES.map((s) => s.key).sort(), rustStages);
t("done 是末位阶段", PARSE_STAGES[PARSE_STAGES.length - 1].key, "done");
t(
  "stagesForKind 按 kind 分流",
  [
    stagesForKind("parse") === PARSE_STAGES,
    stagesForKind("report") === RPT_STAGES,
    stagesForKind("standard") === STD_STAGES,
  ],
  [true, true, true]
);

// 解析产物成果挂在 done 阶段键下（前端按 stage 键展开成果，键不一致就看不见证据）
ttrue(
  "解析成果落 done 阶段键（Rust set_artifact）",
  /set_artifact\(db, job_id, "done", &summary\)/.test(pipeline)
);

console.log(`parse-settings: ${pass} passed, ${fail} failed`);
if (fail) process.exit(1);
