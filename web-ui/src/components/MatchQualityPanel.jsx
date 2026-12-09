// ============================================================================
// 匹配质量概览面板（P1 匹配质量可视化）
// ----------------------------------------------------------------------------
// 从 mapping_layer.mappings + unmatched 聚合出匹配质量指标（computeMatchQuality），
// 以可视化方式展示：环形图（匹配率）+ 堆叠条形图（相似度/方式/置信度分布）。
// 目的：让用户一眼看出「匹配得怎么样」，而不必逐条翻矩阵。
// 无匹配数据（total=0）时不渲染。
// ============================================================================
import { computeMatchQuality, mappingRateTier } from "../utils/matchQuality";
import { COLOR } from "../utils/status";

const TIER_COLOR = { good: COLOR.green, fair: COLOR.yellow, poor: "#e07b00", degraded: COLOR.red };
const TIER_LABEL = { good: "良好", fair: "一般", poor: "偏低", degraded: "过低" };

// 环形图：SVG donut chart
function DonutChart({ pct, color, size = 44, strokeWidth = 5 }) {
  const r = (size - strokeWidth) / 2;
  const c = 2 * Math.PI * r;
  const offset = c * (1 - pct / 100);
  return (
    <svg width={size} height={size} viewBox={`0 0 ${size} ${size}`} className="mq-donut">
      <circle
        cx={size / 2}
        cy={size / 2}
        r={r}
        fill="none"
        stroke="var(--surface2)"
        strokeWidth={strokeWidth}
      />
      <circle
        cx={size / 2}
        cy={size / 2}
        r={r}
        fill="none"
        stroke={color}
        strokeWidth={strokeWidth}
        strokeDasharray={c}
        strokeDashoffset={offset}
        strokeLinecap="round"
        transform={`rotate(-90 ${size / 2} ${size / 2})`}
        style={{ transition: "stroke-dashoffset 0.4s ease" }}
      />
      <text
        x="50%"
        y="50%"
        textAnchor="middle"
        dominantBaseline="central"
        className="mq-donut-text"
      >
        {pct}%
      </text>
    </svg>
  );
}

// 堆叠条形图：单行多段
function StackedBar({ segments, total, height = 10 }) {
  return (
    <div className="mq-bar" style={{ height }}>
      {segments.map((seg, i) =>
        seg.value > 0 ? (
          <div
            key={i}
            className="mq-bar-seg"
            style={{
              width: `${(seg.value / total) * 100}%`,
              background: seg.color,
            }}
            title={`${seg.label}: ${seg.value}`}
          />
        ) : null
      )}
    </div>
  );
}

export default function MatchQualityPanel({ mappings, unmatched }) {
  const q = computeMatchQuality(mappings, unmatched);
  if (q.total === 0) return null;
  const tier = mappingRateTier(q.mappingRate);
  const ratePct = Math.round(q.mappingRate * 100);
  const tierColor = TIER_COLOR[tier];

  // 相似度分布段
  const simSegments = [
    { label: "高", value: q.simBuckets.high, color: COLOR.green },
    { label: "中", value: q.simBuckets.mid, color: COLOR.yellow },
    { label: "低", value: q.simBuckets.low, color: "#e07b00" },
    { label: "无", value: q.simBuckets.none, color: "var(--gray)" },
  ];
  const simTotal = q.simBuckets.high + q.simBuckets.mid + q.simBuckets.low + q.simBuckets.none;

  // 匹配方式分布段
  const typeColors = { exact: COLOR.green, semantic: "#002554", partial: "#7c3aed" };
  const typeSegments = Object.entries(q.matchTypeDist).map(([k, v]) => ({
    label: { exact: "精确", semantic: "语义", partial: "部分" }[k] || k,
    value: v,
    color: typeColors[k] || "var(--gray)",
  }));
  const typeTotal = Object.values(q.matchTypeDist).reduce((a, b) => a + b, 0);

  // 置信度分布段
  const confSegments = [
    { label: "高", value: q.confidenceDist.high || 0, color: COLOR.green },
    { label: "中", value: q.confidenceDist.medium || 0, color: COLOR.yellow },
    { label: "低", value: q.confidenceDist.low || 0, color: COLOR.red },
  ];
  const confTotal = confSegments.reduce((a, s) => a + s.value, 0);

  return (
    <div className="match-quality" title="匹配质量概览（聚合自映射层）">
      {/* 覆盖率组：匹配率衡量「多少条款被匹配上」，分母为全部标准条款 */}
      <div className="mq-group mq-group-rate">
        <div className="mq-group-title">覆盖率</div>
        <div className="mq-donut-wrap">
          <DonutChart pct={ratePct} color={tierColor} />
          <div className="mq-donut-label">
            <span className="mq-donut-title">匹配率</span>
            <span className="mq-donut-tier" style={{ color: tierColor }}>
              {TIER_LABEL[tier]}
            </span>
            <span className="mq-donut-sub">
              已匹配 {q.matched} / 全部 {q.total}
            </span>
          </div>
        </div>
      </div>

      <div className="mq-divider" />

      {/* 匹配质量组：仅针对「已匹配」的条目，衡量匹配得好不好 */}
      <div className="mq-group mq-group-bars">
        <div className="mq-group-title">匹配质量（已匹配 {q.matched} 条）</div>
        <div className="mq-bars">
          {/* 相似度分布 */}
          <div className="mq-metric">
            <div className="mq-metric-header">
              <span className="mq-metric-name">相似度</span>
              <span className="mq-metric-vals">
                {simSegments.map((s) => (
                  <span key={s.label} className="mq-metric-val" style={{ color: s.color }}>
                    {s.label}
                    {s.value}
                  </span>
                ))}
              </span>
            </div>
            <StackedBar segments={simSegments} total={simTotal} />
          </div>

          {/* 匹配方式 */}
          <div className="mq-metric">
            <div className="mq-metric-header">
              <span className="mq-metric-name">方式</span>
              <span className="mq-metric-vals">
                {typeSegments.map((s) => (
                  <span key={s.label} className="mq-metric-val" style={{ color: s.color }}>
                    {s.label}×{s.value}
                  </span>
                ))}
              </span>
            </div>
            <StackedBar segments={typeSegments} total={typeTotal} />
          </div>

          {/* 置信度 */}
          <div className="mq-metric">
            <div className="mq-metric-header">
              <span className="mq-metric-name">置信</span>
              <span className="mq-metric-vals">
                {confSegments.map((s) => (
                  <span key={s.label} className="mq-metric-val" style={{ color: s.color }}>
                    {s.label}
                    {s.value}
                  </span>
                ))}
              </span>
            </div>
            <StackedBar segments={confSegments} total={confTotal} />
          </div>
        </div>
      </div>
    </div>
  );
}
