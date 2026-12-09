// ============================================================================
// WP-05 结论归因显示（src/persistence/attribution.js）单测 —— 纯逻辑
// ----------------------------------------------------------------------------
// 记录里的归因只能来自落库时的那一次运行；缺字段的旧会话必须显示「未记录」，
// 绝不能用当前 LLM 设置去补（那等于给历史结论伪造归因，触红线 R-I8）。
// ============================================================================
import {
  attributionText,
  attributionParts,
  isRemoteAttribution,
} from "../src/persistence/attribution.js";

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

const recorded = {
  alignment_session: {
    llm_model: "qwen3.5:9b",
    llm_temperature: 0,
    llm_seed: 42,
    prompt_version: "v1",
    llm_endpoint_class: "local",
  },
};

t(
  "完整归因逐字段可取",
  attributionParts({
    ...recorded,
    alignment_session: {
      ...recorded.alignment_session,
      llm_endpoint_class: "remote:api.example.com",
    },
  }),
  {
    model: "qwen3.5:9b",
    temperature: 0,
    seed: 42,
    promptVersion: "v1",
    endpointClass: "remote:api.example.com",
    remoteHost: "api.example.com",
    complete: true,
  }
);

t(
  "本地产出一句话",
  attributionText(recorded),
  "由 qwen3.5:9b · temp=0 · seed=42 · prompt v1 · 本地处理 产出"
);
t(
  "远端产出点名主机",
  attributionText({
    ...recorded,
    alignment_session: {
      ...recorded.alignment_session,
      llm_endpoint_class: "remote:api.example.com",
    },
  }),
  "由 qwen3.5:9b · temp=0 · seed=42 · prompt v1 · 远端 api.example.com 产出"
);

// ---- 列表行是扁平形状（list_sessions 直接返回），详情页是嵌套形状，两者都要能解释 ----
t(
  "扁平列表行同样可解释",
  attributionParts({
    llm_model: "m",
    llm_temperature: 0,
    llm_seed: 1,
    prompt_version: "v1",
    llm_endpoint_class: "remote:h",
  }).remoteHost,
  "h"
);
t("空行按未记录", attributionText(null), "产出参数未记录，无法确认能否复现");

// ---- 旧会话（v50 之前落库，五列全 NULL）----
const legacy = { alignment_session: { engine_version: "0.9.0" } };
t("旧会话不完整", attributionParts(legacy).complete, false);
t("旧会话不显示模型", attributionText(legacy), "产出参数未记录，无法确认能否复现");
t("旧会话不判远端", isRemoteAttribution(legacy), false);
t("本地不判远端", isRemoteAttribution(recorded), false);
t(
  "远端才判远端",
  isRemoteAttribution({
    ...recorded,
    alignment_session: { ...recorded.alignment_session, llm_endpoint_class: "remote:x" },
  }),
  true
);

t(
  "端点类别 unconfigured 不得显示成本地",
  attributionText({
    alignment_session: { ...recorded.alignment_session, llm_endpoint_class: "unconfigured" },
  }),
  "产出参数未记录，无法确认能否复现"
);

// ---- 归因半缺（有人手改了库 / 迁移中途）：只要缺一律按「未记录」处理，不拼半句 ----
t(
  "缺 seed 视为未记录",
  attributionText({
    alignment_session: { ...recorded.alignment_session, llm_seed: null },
  }),
  "产出参数未记录，无法确认能否复现"
);

console.log(`\n${pass} passed, ${fail} failed`);
process.exit(fail ? 1 : 0);
