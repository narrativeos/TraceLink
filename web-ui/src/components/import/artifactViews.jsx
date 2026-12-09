// ============================================================================
// 导入任务阶段成果展示组件（import_jobs.artifacts：stage 键 → 成果对象）
// ----------------------------------------------------------------------------
// 纯展示组件集合，由 ImportJobArtifacts.renderArtifact 按 stage 键分发渲染。
// 独立文件：满足 react-refresh「组件文件只导出组件」约束（fast refresh 友好）。
// ============================================================================

const META_FIELDS = [
  ["product_name", "设备名称"],
  ["product_model", "型号"],
  ["voltage_class", "电压等级"],
  ["capacity", "容量"],
  ["connection_group", "接线组别"],
  ["tap_type", "调压方式"],
  ["installation", "安装场合"],
  ["manufacturer", "制造商"],
  ["test_date", "试验日期"],
  ["received_date", "接收日期"],
  ["report_date", "报告日期"],
  ["test_env", "试验环境"],
  ["domain", "领域"],
  ["front_conclusion", "总体结论"],
];

export function MetaArtifact({ meta }) {
  const rows = META_FIELDS.map(([k, label]) => [label, meta?.[k]]).filter(
    ([, v]) => v != null && v !== ""
  );
  const standards = Array.isArray(meta?.declared_standards) ? meta.declared_standards : [];
  const subject = Array.isArray(meta?.subject?.["适用对象"]) ? meta.subject["适用对象"] : [];
  if (!rows.length && !standards.length && !subject.length) {
    return (
      <div className="text-muted-foreground py-2 text-[11px]">
        元数据为空（LLM 未提取到设备参数）
      </div>
    );
  }
  return (
    <div className="grid grid-cols-[88px_1fr] gap-x-3 gap-y-1 text-[11px]">
      {rows.map(([label, v]) => (
        <div key={label} className="contents">
          <span className="text-muted-foreground">{label}</span>
          <span className="break-all">{String(v)}</span>
        </div>
      ))}
      {standards.length > 0 && (
        <div className="contents">
          <span className="text-muted-foreground">声明标准</span>
          <span className="flex flex-wrap gap-1">
            {standards.map((s) => (
              <span key={s} className="chip blue">
                {s}
              </span>
            ))}
          </span>
        </div>
      )}
      {subject.length > 0 && (
        <div className="contents">
          <span className="text-muted-foreground">适用对象</span>
          <span className="flex flex-wrap gap-1">
            {subject.map((s) => (
              <span key={s} className="chip gray">
                {s}
              </span>
            ))}
          </span>
        </div>
      )}
    </div>
  );
}

export function TocArtifact({ sections }) {
  if (!sections?.length)
    return <div className="text-muted-foreground py-2 text-[11px]">无章节结构</div>;
  return (
    <div className="max-h-48 overflow-y-auto">
      {sections.map((s) => (
        <div
          key={s.index}
          className="border-border/40 flex items-baseline gap-2 border-b py-0.5 text-[11px] last:border-0"
        >
          <span className="text-muted-foreground w-5 flex-none text-right tabular-nums">
            {s.index}
          </span>
          <span className="min-w-0 flex-1 truncate" title={s.title}>
            {s.title || "（无标题）"}
          </span>
          <span className="text-muted-foreground flex-none tabular-nums">P{s.page ?? "?"}</span>
          <span className="text-muted-foreground/60 w-12 flex-none text-right tabular-nums">
            {s.chars != null ? `${s.chars} 字` : s.clauses != null ? `${s.clauses} 条` : ""}
          </span>
        </div>
      ))}
    </div>
  );
}

export function StdMetaArtifact({ data }) {
  const rows = [
    ["标准编号", data?.standard_no],
    ["标准名称", data?.standard_name],
    ["性质", data?.nature],
    ["版本状态", data?.version_status],
    ["替代标准", data?.supersedes],
  ].filter(([, v]) => v != null && v !== "");
  if (!rows.length) return <div className="text-muted-foreground py-2 text-[11px]">元数据为空</div>;
  return (
    <div className="grid grid-cols-[88px_1fr] gap-x-3 gap-y-1 text-[11px]">
      {rows.map(([label, v]) => (
        <div key={label} className="contents">
          <span className="text-muted-foreground">{label}</span>
          <span className="break-all">{String(v)}</span>
        </div>
      ))}
    </div>
  );
}

export function StdTocArtifact({ data }) {
  const chapters = Array.isArray(data?.chapters) ? data.chapters : [];
  if (!chapters.length)
    return <div className="text-muted-foreground py-2 text-[11px]">无章节结构</div>;
  return (
    <div>
      <div className="text-muted-foreground mb-1 text-[11px]">
        共 {data?.total ?? "?"} 条条款 · {chapters.length} 个顶层章
      </div>
      <TocArtifact sections={chapters} />
    </div>
  );
}

export function AnnotateArtifact({ data }) {
  const chapters = Array.isArray(data?.chapters) ? data.chapters : [];
  if (!chapters.length)
    return <div className="text-muted-foreground py-2 text-[11px]">尚未开始标引</div>;
  return (
    <div>
      <div className="text-muted-foreground mb-1 text-[11px]">
        批次 {data?.done ?? 0}/{data?.total ?? "?"} · {chapters.length} 个章
      </div>
      <div className="max-h-48 overflow-y-auto">
        {chapters.map((c, i) => (
          <div
            key={i}
            className="border-border/40 flex items-baseline gap-2 border-b py-0.5 text-[11px] last:border-0"
          >
            <span className="min-w-0 flex-1 truncate" title={c.title}>
              {c.title}
            </span>
            <span
              className={
                "flex-none tabular-nums " +
                (c.done >= c.clauses ? "text-green-600" : "text-muted-foreground")
              }
            >
              {c.done}/{c.clauses}
            </span>
          </div>
        ))}
      </div>
    </div>
  );
}

export function ScopeArtifact({ data }) {
  if (data?.skipped)
    return <div className="text-muted-foreground py-2 text-[11px]">已跳过：{data.skipped}</div>;
  const concepts = Array.isArray(data?.concepts) ? data.concepts : [];
  const properties = Array.isArray(data?.properties) ? data.properties : [];
  if (!data?.scope_text && !concepts.length && !properties.length) {
    return <div className="text-muted-foreground py-2 text-[11px]">无范围/本体结果</div>;
  }
  return (
    <div className="space-y-2">
      {data.scope_text && <div className="text-[11px] leading-relaxed">{data.scope_text}</div>}
      {concepts.length > 0 && (
        <div>
          <div className="text-muted-foreground mb-1 text-[10px]">概念（{concepts.length}）</div>
          <div className="flex flex-wrap gap-1">
            {concepts.map((c) => (
              <span key={c} className="chip blue">
                {c}
              </span>
            ))}
          </div>
        </div>
      )}
      {properties.length > 0 && (
        <div>
          <div className="text-muted-foreground mb-1 text-[10px]">属性（{properties.length}）</div>
          <div className="flex flex-wrap gap-1">
            {properties.map((p) => (
              <span key={p} className="chip gray">
                {p}
              </span>
            ))}
          </div>
        </div>
      )}
    </div>
  );
}

export function ReportOntologyArtifact({ data }) {
  if (data?.skipped)
    return <div className="text-muted-foreground py-2 text-[11px]">已跳过：{data.skipped}</div>;
  const concepts = Array.isArray(data?.concepts) ? data.concepts : [];
  const properties = Array.isArray(data?.properties) ? data.properties : [];
  if (!concepts.length && !properties.length) {
    return <div className="text-muted-foreground py-2 text-[11px]">无本体标引结果</div>;
  }
  return (
    <div className="space-y-2">
      {concepts.length > 0 && (
        <div>
          <div className="text-muted-foreground mb-1 text-[10px]">概念（{concepts.length}）</div>
          <div className="flex flex-wrap gap-1">
            {concepts.map((c) => (
              <span key={c} className="chip blue">
                {c}
              </span>
            ))}
          </div>
        </div>
      )}
      {properties.length > 0 && (
        <div>
          <div className="text-muted-foreground mb-1 text-[10px]">
            属性值（{properties.length}）
          </div>
          <div className="flex flex-wrap gap-1">
            {properties.map((p, i) => (
              <span key={i} className="chip gray">
                {p.name}
                {p.value ? ` = ${p.value}` : ""}
              </span>
            ))}
          </div>
        </div>
      )}
    </div>
  );
}

const CHECK_ICON = {
  ok: ["✓", "text-green-600"],
  adjusted: ["✎", "text-blue-600"],
  warning: ["⚠", "text-amber-600"],
};

export function TocCheckArtifact({ data }) {
  const checks = data?.checks || [];
  if (!checks.length)
    return <div className="text-muted-foreground py-2 text-[11px]">无校验结果</div>;
  return (
    <div>
      {checks.map((c) => {
        const [icon, cls] = CHECK_ICON[c.status] || ["·", "text-muted-foreground"];
        return (
          <div
            key={c.name}
            className="border-border/40 flex items-start gap-2 border-b py-1 text-[11px] last:border-0"
          >
            <span className={cls + " w-3 flex-none text-center"}>{icon}</span>
            <span className="w-16 flex-none">{c.name}</span>
            <span className="text-muted-foreground break-all">{c.detail}</span>
          </div>
        );
      })}
      {(data?.toc?.sections?.length > 0 || data?.chapters?.length > 0) && (
        <div className="mt-2">
          <div className="text-muted-foreground mb-1 text-[10px]">
            调整后目录（{data.toc?.sections?.length || data.chapters.length} 节）
          </div>
          <TocArtifact sections={data.toc?.sections?.length ? data.toc.sections : data.chapters} />
        </div>
      )}
    </div>
  );
}

export function ItemsArtifact({ sections }) {
  if (!sections?.length)
    return <div className="text-muted-foreground py-2 text-[11px]">尚未提取到章节结果</div>;
  const total = sections.reduce((n, s) => n + (s.items || 0), 0);
  return (
    <div>
      <div className="max-h-48 overflow-y-auto">
        {sections.map((s) => (
          <div
            key={s.index}
            className="border-border/40 flex items-baseline gap-2 border-b py-0.5 text-[11px] last:border-0"
          >
            <span className="text-muted-foreground w-5 flex-none text-right tabular-nums">
              {s.index}
            </span>
            <span className="min-w-0 flex-1 truncate" title={s.title}>
              {s.title || "（无标题）"}
            </span>
            <span
              className={
                "flex-none tabular-nums " + (s.items ? "text-green-600" : "text-amber-600")
              }
            >
              {s.items} 项
            </span>
          </div>
        ))}
      </div>
      <div className="text-muted-foreground mt-1 text-[11px]">
        共 {total} 项（去重合并后以入库为准）
      </div>
    </div>
  );
}

// 自提解析链路成果（import_jobs.kind='parse'，stage 键 done）：
// 复现归因必需字段 —— 产物 sha / MinerU 版本+tier+parse_mode / Popo 模型 / 统计 / 出境类别。
// 产物文件是否仍在盘上由「解析产物」浏览器如实回答（artifacts_present），此处不臆断。
export function ParseArtifact({ data }) {
  if (!data || typeof data !== "object") {
    return <div className="text-muted-foreground py-2 text-[11px]">尚未产出解析产物</div>;
  }
  const st = data.stats || {};
  const rows = [
    ["产物标识", data.doc_id],
    ["产物 sha256", data.sha256],
    ["MinerU 版本", data.mineru_version],
    ["MinerU tier", data.mineru_tier],
    ["MinerU parse_mode", data.mineru_parse_mode],
    ["MinerU 任务号", data.mineru_job_id],
    ["Popo 模型", data.popo_model],
    ["Popo 版本", data.popo_version],
    ["Popo 任务号", data.popo_task_id],
    [
      "页面 / 节点",
      st.page_count != null || st.node_count != null
        ? `${st.page_count ?? "-"} / ${st.node_count ?? "-"}`
        : null,
    ],
    [
      "表格 / 定位",
      st.grid_count != null || st.location_count != null
        ? `${st.grid_count ?? "-"} / ${st.location_count ?? "-"}`
        : null,
    ],
    [
      "目录条目 / 块 ID",
      st.toc_entry_count != null || st.block_id_count != null
        ? `${st.toc_entry_count ?? "-"} / ${st.block_id_count ?? "-"}`
        : null,
    ],
    [
      "数据出境",
      data.endpoint_class === "remote"
        ? "远端（PDF 全文已外送）"
        : data.endpoint_class === "local"
          ? "本机（未出境）"
          : data.endpoint_class,
    ],
  ].filter(([, v]) => v != null && v !== "");
  return (
    <div className="grid gap-1.5">
      <div className="grid grid-cols-[104px_1fr] gap-x-3 gap-y-1 text-[11px]">
        {rows.map(([label, v]) => (
          <div key={label} className="contents">
            <span className="text-muted-foreground">{label}</span>
            <span className="mono min-w-0 break-all">{String(v)}</span>
          </div>
        ))}
      </div>
      {data.artifact_dir && (
        <div
          className="text-muted-foreground mono truncate text-[10.5px]"
          title={data.artifact_dir}
        >
          产物目录 {data.artifact_dir}
        </div>
      )}
      {data.reused_artifacts && (
        <div className="text-muted-foreground text-[11px]">
          复用已落盘产物（同 PDF sha / 同 tier / 同 Popo 模型）⇒ 未重复消耗解析配额
        </div>
      )}
    </div>
  );
}
