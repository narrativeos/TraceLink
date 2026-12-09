// ============================================================================
// 结论归因（WP-05）：把 sessions 表里的 LLM 快照五列渲染成一句人话
// ----------------------------------------------------------------------------
// 归因只能来自产出该结论的那一次运行（Rust 侧 `record_llm_attribution` 落库，只补空不覆盖）。
// 因此这里**绝不回落到当前 LLM 设置**：五列任一缺失、或端点类别无法解释时，一律显示
// 「未记录」，而不是拿今天的配置去补一条昨天的结论（红线 R-I8：声明不得超前于控制）。
// ============================================================================

const MISSING_TEXT = "产出参数未记录，无法确认能否复现";

/**
 * 取归因五列（会话详情 / 导出物 / 列表角标共用同一份解释逻辑）。
 * 两种入参形态都接受：完整会话对象（`session.alignment_session.*`，get_session_full 归一化后的形状）
 * 与会话列表行（list_sessions 直接返回的扁平形状）。
 */
export function attributionParts(session) {
  const s = session?.alignment_session ?? session ?? {};
  const model = s.llm_model ?? null;
  const temperature = s.llm_temperature ?? null;
  const seed = s.llm_seed ?? null;
  const promptVersion = s.prompt_version ?? null;
  const endpointClass = s.llm_endpoint_class ?? null;
  const remoteHost =
    typeof endpointClass === "string" && endpointClass.startsWith("remote:")
      ? endpointClass.slice("remote:".length)
      : null;
  const known = [model, temperature, seed, promptVersion, endpointClass].every(
    (v) => v !== null && v !== undefined && v !== ""
  );
  // 端点类别只认「本地」与「远端:主机」；其余（unconfigured / 脏值）按未记录处理，
  // 否则会把这些老记录显示成「本地处理」——恰好是这句话最不该撒的谎。
  const interpretable = endpointClass === "local" || remoteHost !== null;
  return {
    model,
    temperature,
    seed,
    promptVersion,
    endpointClass,
    remoteHost,
    complete: known && interpretable,
  };
}

/** 一句话归因：`由 <model> · temp=0 · seed=42 · prompt v1 · 本地处理|远端 <host> 产出` */
export function attributionText(session) {
  const p = attributionParts(session);
  if (!p.complete) return MISSING_TEXT;
  const where = p.remoteHost !== null ? `远端 ${p.remoteHost}` : "本地处理";
  return `由 ${p.model} · temp=${p.temperature} · seed=${p.seed} · prompt ${p.promptVersion} · ${where} 产出`;
}

/** 该结论是否由远端端点产出（列表 / 详情页的 per-record 角标） */
export function isRemoteAttribution(session) {
  return attributionParts(session).remoteHost !== null;
}
