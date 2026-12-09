// ============================================================================
// WP-06 能力档位声明 —— 结论「现在能当真到什么程度」的唯一事实来源
// ----------------------------------------------------------------------------
// 为什么存在：本引擎的定位是质量记录（REMEDIATION_PLAN D-1），而记录控制要求
// 的一整套能力（角色分级、追加式审计、哈希链、职责分离门禁、外部时间戳锚点）是**逐项落地**的。
// 已落地几项、还缺哪几项，UI 与导出物必须说准：含糊其辞就等于让读者以为结论比实际更硬
// （红线 R-I8）。本模块把「已达档位」算出来而不是写出来，缺项清单同样算出来：
//   1. 档位只能由 CONTROL_IMPLEMENTED（控制完成度）+ 会话自身字段推出，无自由文本入口；
//   2. 三档文案取自枚举，改措辞只能改这张表；
//   3. 信任上限句 TRUST_CEILING 与档位无关、常驻显示（红线 R-I9）—— D-1b 选了单机多身份，
//      这个上限是长期的，不是过渡期的，因此它不随档位升级而消失。
// R6 每完成一个工单，就把 CONTROL_IMPLEMENTED 对应项翻成 true；档位显示随之自动升级。
// ============================================================================
import { attributionParts } from "./attribution.js";

/** 三档枚举：会话当前具备哪一层记录控制，就落在哪一档。 */
export const CAPABILITY_TIER = {
  DRAFT: "draft",
  APPROVED: "approved",
  VERIFIED: "verified",
};

/**
 * 记录控制完成度登记表：只有已落地工单对应的项为 true，其余保持 false。
 * 每项对应 REMEDIATION_PLAN 的一个工单；实现落地后翻 true，不得反向手填档位。
 * tests/test-capability.mjs ① 用白名单核对本表 —— 提前翻 true 与忘记翻 true 都会红。
 */
export const CONTROL_IMPLEMENTED = {
  roleModel: false, // WP-37 身份与角色（creator / reviewer / approver）
  appendOnlyAudit: true, // WP-38 追加式审计（v51 audit_log + 逐行哈希链，改动可检出）
  hashChain: true, // WP-39 结论哈希链 + verify_integrity（v56 conclusion_snapshots，改动可检出；
  //   v60 起哈希只覆盖结构化结论字段，LLM 自由文本证据字段不入哈希 —— 见 REMEDIATION_PLAN WP-39）
  segregationGate: false, // WP-40 职责分离门禁（批准要求 approver ≠ creator）
  externalAnchor: true, // WP-44 RFC 3161 外部时间戳锚点（v57 timestamp_anchors + verify_integrity 锚点维度）
};

export const TIER_LABEL = {
  [CAPABILITY_TIER.DRAFT]: "草稿（未批准）",
  [CAPABILITY_TIER.APPROVED]: "已批准记录",
  [CAPABILITY_TIER.VERIFIED]: "完整性已验证",
};

/**
 * 红线 R-I9：单机形态的信任上限。前半句逐字固定、不随档位消失 —— D-1b 选了单机多身份，
 * 这个上限是长期的而非过渡的。
 * 后半句（身份如何被校验）按 R-I8 由控制完成度决定：WP-32/37 未落地前不得声称「经密钥核验」。
 */
const CEILING_LEAD =
  "本应用的完整性校验与身份记录均在本机完成，可检出误改与局部改动，但不能防住该计算机的使用者；";
const CEILING_IDENTITY = {
  pending: "操作身份为用户自声明，本机暂无独立校验手段。",
  keyVerified: "操作身份为用户自声明并经本机密钥核验。",
};

export function trustCeiling(controls = CONTROL_IMPLEMENTED) {
  return (
    CEILING_LEAD + (controls.roleModel ? CEILING_IDENTITY.keyVerified : CEILING_IDENTITY.pending)
  );
}

/** 出厂态（身份控制尚未落地）的上限句。 */
export const TRUST_CEILING = trustCeiling(CONTROL_IMPLEMENTED);

/** 档位标签：未知/缺失一律降为草稿，绝不默认成正式档。 */
export function tierLabel(tier) {
  return TIER_LABEL[tier] || TIER_LABEL[CAPABILITY_TIER.DRAFT];
}

function recordOf(session) {
  return session?.alignment_session ?? session ?? {};
}

/** 详情是嵌套形状（alignment_session 下），列表行是扁平形状，两处都要能取到。 */
function field(session, name) {
  const rec = recordOf(session);
  const v = rec[name];
  return v === undefined || v === null ? (session?.[name] ?? null) : v;
}

/** 会话是否已「经不同身份批准」。审批字段（status=approved / creator / approver）由 WP-37、WP-40 产出。 */
function isApprovedUnder(records, session) {
  // 追加式审计（WP-38）是「已批准记录」这一档的门槛之一：改动不可检出的批准记录不成立，
  // 而 APPROVED 档文案写着「改动可被检出」—— 门槛不全时该句就是超前表述。
  if (!records.roleModel || !records.segregationGate || !records.appendOnlyAudit) return false;
  if (field(session, "status") !== "approved") return false;
  const creator = field(session, "creator");
  const approver = field(session, "approver");
  return Boolean(creator) && Boolean(approver) && creator !== approver;
}

/**
 * 计算档位。`controls` 参数存在是为了让「控制逐项落地后档位随之上升」这条规则本身可测；
 * 生产调用一律用默认的完成度登记表，调用方无权指定档位。
 */
export function capabilityTier(session, controls = CONTROL_IMPLEMENTED) {
  if (!isApprovedUnder(controls, session)) return CAPABILITY_TIER.DRAFT;
  if (!controls.hashChain || !controls.externalAnchor) return CAPABILITY_TIER.APPROVED;
  return field(session, "integrity_verified") === true
    ? CAPABILITY_TIER.VERIFIED
    : CAPABILITY_TIER.APPROVED;
}

/** 复现性说明：WP-05 实测的结论 —— 确定性属于「模型 + 端点」，不属于引擎。 */
function reproducibilityNote(session) {
  const { complete } = attributionParts(session);
  const recorded = complete
    ? "产出参数已随结论记录"
    : "产出参数未记录（早于 v50 的会话），无法确认能否复现";
  return `结论能否复现取决于产出它的模型与端点（判定链路以贪心解码 temp=0 运行，引擎不另行保证跨模型复现）；${recorded}。`;
}

/**
 * 草稿档「差在哪」按控制完成度逐条算出：落地一项少一项。
 * 写死清单会在 WP-38 之后继续声称"改动不可检出"（自我贬低同样是失真），
 * 也会在 WP-37 之后仍然漏说新缺失项 —— 两端都不许超前于实现。
 */
const CONTROL_GAPS = [
  ["roleModel", "无角色分级"],
  ["appendOnlyAudit", "改动不可检出"],
  ["segregationGate", "无职责分离门禁"],
  ["hashChain", "无结论哈希链"],
  ["externalAnchor", "无外部时间戳锚点"],
];

function draftBody(controls) {
  const gaps = CONTROL_GAPS.filter(([key]) => !controls[key]).map(([, label]) => label);
  // 控制齐备却仍是草稿 ⇒ 差的不是控制，是这份会话本身没被不同身份批准
  const paren = gaps.length ? `（${gaps.join("、")}）` : "（尚未经与编制人不同的身份批准）";
  return `本工具产出的结论尚不具备记录控制要求${paren}，不得直接进入实验室质量管理体系，须由授权人员复核后方可使用。`;
}

const TIER_BODY = {
  [CAPABILITY_TIER.APPROVED]:
    "本结论已由与编制人不同的身份批准，改动可被检出；尚未经完整性链与外部时间戳锚点校验。",
  [CAPABILITY_TIER.VERIFIED]:
    "本结论已由不同身份批准、改动可检出，且已通过完整性校验与外部时间戳锚点核对。",
};

/**
 * 面向读者的一句话：档位 + 该档具备与不具备什么 + 复现性保留 + 信任上限。
 * 三处落点（工作区角标、导出物首页、README）都渲染本函数，措辞只有一处。
 */
export function capabilityText(session, controls = CONTROL_IMPLEMENTED) {
  const tier = capabilityTier(session, controls);
  const body = tier === CAPABILITY_TIER.DRAFT ? draftBody(controls) : TIER_BODY[tier];
  return `能力档位：${tierLabel(tier)}。${body}${reproducibilityNote(session)}${trustCeiling(controls)}`;
}
