// ============================================================================
// WP-06 能力档位声明（src/persistence/capability.js）单测 —— 纯逻辑 + 源码扫描
// ----------------------------------------------------------------------------
// 两条纪律在此被钉住：
//   R-I8 档位是**算出来的**，不是写出来的：三档只能由控制完成度 + 会话字段推出，
//        且当前（R6 未开工）出厂的控制表必须让任何会话都只能落到「草稿」。
//   R-I9 单机信任上限是**常驻**的：它不属于任何一档，档位升到多高都不许消失。
// 以及一条措辞红线：禁用词表在 src/ 与 README.md 中一律不得出现（防篡改 /
// 不可抵赖 / 符合 17025 / 可采信 / 权威认定）—— 本文件是唯一允许出现这些词的地方，
// 因为它是执法者。
// ============================================================================
import { readFileSync, readdirSync, statSync } from "node:fs";
import { join, dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import {
  CAPABILITY_TIER,
  CONTROL_IMPLEMENTED,
  TRUST_CEILING,
  capabilityText,
  capabilityTier,
  tierLabel,
  trustCeiling,
} from "../src/persistence/capability.js";

const here = dirname(fileURLToPath(import.meta.url));
const repoRoot = resolve(here, "..");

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

// ---------------------------------------------------------------------------
// ① 控制表：只有已落地工单对应的项可以为 true，其余必须仍为 false
// ---------------------------------------------------------------------------
// 白名单式精确匹配（不是"允许若干为 true"）：任何一项被提前翻成 true —— 也就是
// 能力声明超前于实现（红线 R-I8）—— 都会在这里红。每落地一个工单，改的是这张表 *和*
// 下面的白名单，两处必须同时改，缺一即红。
const SHIPPED_CONTROLS = [
  "appendOnlyAudit",
  "hashChain",
  "externalAnchor",
]; // WP-38 追加式审计 + WP-39 结论哈希链 + WP-44 外部时间戳锚点
t("控制表是枚举而非自由文本", typeof CONTROL_IMPLEMENTED, "object");
t(
  "为 true 的控制恰为已落地工单（当前：appendOnlyAudit · WP-38 + hashChain · WP-39 + externalAnchor · WP-44）",
  Object.entries(CONTROL_IMPLEMENTED)
    .filter(([, v]) => v !== false)
    .map(([k]) => k)
    .sort(),
  SHIPPED_CONTROLS.slice().sort()
);

const done = {
  roleModel: true,
  appendOnlyAudit: true,
  hashChain: true,
  segregationGate: true,
  externalAnchor: true,
};

// ---------------------------------------------------------------------------
// ② 三档只能由「控制完成度 + 会话字段」推出
// ---------------------------------------------------------------------------
const plain = { alignment_session: { status: "completed" } };
t("未批准会话 = 草稿", capabilityTier(plain), CAPABILITY_TIER.DRAFT);
t(
  "控制全未实现时，已批准会话仍是草稿",
  capabilityTier(
    { alignment_session: { status: "approved" }, creator: "A", approver: "B" },
    CONTROL_IMPLEMENTED
  ),
  CAPABILITY_TIER.DRAFT
);
t(
  "角色与职责分离到位 + 已批准 = 已批准记录",
  capabilityTier(
    { alignment_session: { status: "approved" }, creator: "A", approver: "B" },
    { ...CONTROL_IMPLEMENTED, ...done, hashChain: false, externalAnchor: false }
  ),
  CAPABILITY_TIER.APPROVED
);
// 「已批准记录」这句文案写着"改动可被检出"，所以追加式审计必须是它的门槛（R-I8）
t(
  "追加式审计未落地 ⇒ 角色与门禁齐备也不升档",
  capabilityTier(
    { alignment_session: { status: "approved" }, creator: "A", approver: "B" },
    {
      ...CONTROL_IMPLEMENTED,
      ...done,
      appendOnlyAudit: false,
      hashChain: false,
      externalAnchor: false,
    }
  ),
  CAPABILITY_TIER.DRAFT
);
t(
  "缺外部锚点不得升到「完整性已验证」",
  capabilityTier(
    {
      alignment_session: { status: "approved", integrity_verified: true },
      creator: "A",
      approver: "B",
    },
    { ...CONTROL_IMPLEMENTED, ...done, externalAnchor: false }
  ),
  CAPABILITY_TIER.APPROVED
);
t(
  "哈希链 + 锚点在位 + 会话已校验 = 完整性已验证",
  capabilityTier(
    {
      alignment_session: { status: "approved", integrity_verified: true },
      creator: "A",
      approver: "B",
    },
    { ...CONTROL_IMPLEMENTED, ...done }
  ),
  CAPABILITY_TIER.VERIFIED
);
// 自批准（同一身份编制又批准）不得算已批准 —— WP-40 的门禁在档位层的反映
t(
  "编制人=批准人 不得升档",
  capabilityTier(
    { alignment_session: { status: "approved" }, creator: "B", approver: "B" },
    { ...CONTROL_IMPLEMENTED, ...done }
  ),
  CAPABILITY_TIER.DRAFT
);
t(
  "失败/中断会话不得因为控制到位就升档",
  capabilityTier(
    { alignment_session: { status: "failed" }, creator: "A", approver: "B" },
    { ...CONTROL_IMPLEMENTED, ...done }
  ),
  CAPABILITY_TIER.DRAFT
);

// ---------------------------------------------------------------------------
// ③ 档位名一律取枚举，且三档标签齐备
// ---------------------------------------------------------------------------
t("三档标签取自枚举", Object.values(CAPABILITY_TIER).map(tierLabel), [
  "草稿（未批准）",
  "已批准记录",
  "完整性已验证",
]);
t("未知档位不会静默变成正式档", tierLabel("nonsense"), "草稿（未批准）");

// ---------------------------------------------------------------------------
// ④ 草稿档必须说清「差在哪」，且带 WP-05 的复现性保留
// ---------------------------------------------------------------------------
const draftText = capabilityText(plain);
t("草稿档声明不具备记录控制要求", draftText.includes("不具备记录控制要求"), true);
// 缺失项清单由控制完成度算出（WP-38 起）：落地一项就少一项，写死的清单必然说谎
t(
  "两项未落地的控制逐条点名",
  ["无角色分级", "无职责分离门禁"].map((g) => draftText.includes(g)),
  [true, true]
);
t(
  "WP-44 已落地 ⇒「无外部时间戳锚点」必须从草稿档文案里消失（不得继续自我贬低）",
  draftText.includes("无外部时间戳锚点"),
  false
);
t(
  "WP-39 已落地 ⇒「无结论哈希链」必须从草稿档文案里消失（不得继续自我贬低）",
  draftText.includes("无结论哈希链"),
  false
);
t(
  "WP-38 已落地 ⇒「改动不可检出」必须从草稿档文案里消失（不得继续自我贬低）",
  draftText.includes("改动不可检出"),
  false
);
t(
  "把 appendOnlyAudit 收回 false，该缺失项就重新出现 —— 措辞跟着实现走，两头都不许超前",
  capabilityText(plain, { ...CONTROL_IMPLEMENTED, appendOnlyAudit: false }).includes(
    "改动不可检出"
  ),
  true
);
t(
  "控制全部落地时草稿档说的是「未获不同身份批准」而非缺失控制清单",
  capabilityText(plain, done).includes("尚未经与编制人不同的身份批准"),
  true
);
t("草稿档禁止直接进质量管理体系", draftText.includes("不得直接进入实验室质量管理体系"), true);
t(
  "复现性是「模型+端点」的属性，不是引擎的属性（WP-05 实测结论）",
  draftText.includes("能否复现取决于产出它的模型与端点"),
  true
);

// 归因缺失（v50 之前的会话）时必须改口，不能说「参数已随结论记录」
t(
  "归因缺失时如实说未记录",
  capabilityText({
    alignment_session: { status: "completed", llm_model: null },
  }).includes("产出参数未记录"),
  true
);
t(
  "归因完整时说明已随结论记录",
  capabilityText({
    alignment_session: {
      status: "completed",
      llm_model: "qwen3.5:9b",
      llm_temperature: 0,
      llm_seed: 42,
      prompt_version: "v1",
      llm_endpoint_class: "local",
    },
  }).includes("产出参数已随结论记录"),
  true
);

// ---------------------------------------------------------------------------
// ⑤ R-I9：信任上限常驻，且不随档位消失；R-I8：上限句里也不得超前于控制
// ---------------------------------------------------------------------------
t("上限说明点名「本机使用者」", TRUST_CEILING.includes("不能防住该计算机的使用者"), true);
t("身份表述为自声明", TRUST_CEILING.includes("自声明"), true);
// 出厂态：身份与密钥（WP-32/37）未落地，声称「经本机密钥核验」就是超前表述
t("出厂态不得声称经密钥核验", TRUST_CEILING.includes("经本机密钥核验"), false);
t("出厂态如实说明身份无独立校验", TRUST_CEILING.includes("本机暂无独立校验手段"), true);
t(
  "WP-37 落地后才出现「经本机密钥核验」",
  trustCeiling({ ...CONTROL_IMPLEMENTED, roleModel: true }).includes("经本机密钥核验"),
  true
);
t(
  "最高档也带着上限句",
  capabilityText(
    {
      alignment_session: { status: "approved", integrity_verified: true },
      creator: "A",
      approver: "B",
    },
    { ...CONTROL_IMPLEMENTED, ...done }
  ).includes(trustCeiling({ ...CONTROL_IMPLEMENTED, ...done })),
  true
);
t("草稿档同样带上限句", capabilityText(plain).includes(TRUST_CEILING), true);

// ---------------------------------------------------------------------------
// ⑥ 措辞门禁：src/ 与 README.md 里不得出现禁用词（R-I8）
// ---------------------------------------------------------------------------
const BANNED = ["防篡改", "不可抵赖", "符合 17025", "符合17025", "可采信", "权威认定"];
function walk(dir, out = []) {
  for (const name of readdirSync(dir)) {
    if (name === "node_modules" || name.startsWith(".")) continue;
    const p = join(dir, name);
    if (statSync(p).isDirectory()) walk(p, out);
    else if (/\.(js|jsx|md)$/.test(name)) out.push(p);
  }
  return out;
}
const selfPath = resolve(here, "test-capability.mjs");
const offenders = [];
for (const file of [...walk(join(repoRoot, "src")), resolve(repoRoot, "..", "README.md")]) {
  if (resolve(file) === selfPath) continue;
  const text = readFileSync(file, "utf8");
  for (const word of BANNED) {
    if (text.includes(word)) offenders.push(`${file.replace(repoRoot + "/", "")}: ${word}`);
  }
}
t("禁用词在 src/ 与 README.md 中零命中", offenders, []);

console.log(`\n${pass} passed, ${fail} failed`);
process.exit(fail > 0 ? 1 : 0);
