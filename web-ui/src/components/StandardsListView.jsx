// 标准列表视图：按类别分组的标准卡片（类别/性质 chip、领域标签、条款统计、操作按钮）
import { BookOpen, Eye, RefreshCw, Trash2, Sparkles, Tag } from "lucide-react";
import { useMemo, useState } from "react";
import { classifyStandardNo, CATEGORIES } from "../utils/standardClassify";
import {
  ContextMenu,
  ContextMenuTrigger,
  ContextMenuContent,
  ContextMenuItem,
} from "./ui/context-menu";

// 类别短名（chip 用，组头用全名）
const CATEGORY_SHORT = {
  国家标准: "国标",
  电力行业标准: "电力行标",
  机械行业标准: "机械行标",
  石化行业标准: "石化行标",
  化工行业标准: "化工行标",
  地方标准: "地标",
  团体标准: "团标",
  企业标准: "企标",
  其他: "其他",
};

// 性质 → chip 颜色
const GRADE_CHIP = {
  强制性: "red",
  推荐性: "blue",
  指导性技术文件: "gray",
};

function fmtTime(iso) {
  if (!iso) return "";
  return iso.slice(0, 16).replace("T", " ");
}

export default function StandardsListView({
  stds,
  domainMap,
  sugMap,
  stdRefCount,
  deleting,
  onSuggest,
  onAssignDomain,
  onDetail,
  onReimport,
  onDelete,
}) {
  const [categoryFilter, setCategoryFilter] = useState("all");
  const [gradeFilter, setGradeFilter] = useState("all");

  // 每个标准解析类别 + 性质（纯函数，展示层）
  const enriched = useMemo(
    () =>
      stds.map((s) => {
        const { category, grade } = classifyStandardNo(s.standard_no, s.nature);
        return { ...s, category, grade };
      }),
    [stds]
  );

  // 筛选（类别 + 性质）
  const filtered = enriched.filter(
    (s) =>
      (categoryFilter === "all" || s.category === categoryFilter) &&
      (gradeFilter === "all" || s.grade === gradeFilter)
  );

  // 按类别分组（CATEGORIES 展示顺序）
  const groups = useMemo(() => {
    const map = new Map();
    for (const s of filtered) {
      if (!map.has(s.category)) map.set(s.category, []);
      map.get(s.category).push(s);
    }
    return CATEGORIES.filter((c) => map.has(c)).map((c) => ({
      category: c,
      items: map.get(c),
    }));
  }, [filtered]);

  if (stds.length === 0) {
    return (
      <div className="empty-state">
        <BookOpen size={28} />
        <span className="t1">标准库为空</span>
        <span className="t2">点击下方「导入标准」添加</span>
      </div>
    );
  }
  return (
    <>
      {/* 分类分级筛选器 */}
      <div className="mb-2 flex items-center gap-2">
        <select
          className="field-input"
          value={categoryFilter}
          onChange={(e) => setCategoryFilter(e.target.value)}
          title="按标准类别筛选"
        >
          <option value="all">全部类别（{stds.length}）</option>
          {CATEGORIES.map((c) => (
            <option key={c} value={c}>
              {CATEGORY_SHORT[c]}
            </option>
          ))}
        </select>
        <select
          className="field-input"
          value={gradeFilter}
          onChange={(e) => setGradeFilter(e.target.value)}
          title="按性质筛选"
        >
          <option value="all">全部性质</option>
          <option value="强制性">强制性</option>
          <option value="推荐性">推荐性</option>
        </select>
      </div>

      {groups.length === 0 ? (
        <div className="empty-state">
          <BookOpen size={28} />
          <span className="t1">无匹配标准</span>
          <span className="t2">调整筛选条件试试</span>
        </div>
      ) : (
        groups.map((g) => (
          <div key={g.category}>
            {/* 组头：类别 + 数量 */}
            <div className="mt-2 mb-1 flex items-center gap-1.5 px-1 first:mt-0">
              <span className="text-[11px] font-semibold text-slate-500">{g.category}</span>
              <span className="chip gray">{g.items.length}</span>
            </div>
            {g.items.map((s) => (
              // 右键菜单（HIG Rule 1.4）：与卡片操作按钮同一套命令
              <ContextMenu key={s.standard_id}>
                <ContextMenuTrigger asChild>
                  <div className="list-card">
                    <div className="flex items-start gap-2.5">
                      <span className="icon-tile blue">
                        <BookOpen size={15} />
                      </span>
                      <div className="min-w-0 flex-1">
                        <div className="flex items-center gap-2">
                          <span className="min-w-0 truncate text-[12.5px] font-semibold text-slate-800">
                            {s.standard_no}
                          </span>
                        </div>
                        {s.standard_name && (
                          <div className="text-muted-foreground mt-0.5 truncate text-[11px]">
                            {s.standard_name}
                          </div>
                        )}
                      </div>
                    </div>
                    <div className="mt-2 flex flex-wrap items-center gap-1.5 pl-[42px]">
                      {/* 类别 + 性质 chip（分类分级） */}
                      <span className="chip blue" title={`类别：${s.category}`}>
                        {CATEGORY_SHORT[s.category]}
                      </span>
                      {s.grade && (
                        <span className={`chip ${GRADE_CHIP[s.grade] || "gray"}`} title="性质">
                          {s.grade}
                        </span>
                      )}
                      {domainMap[s.standard_id]?.map((n) => (
                        <span key={n} className="chip purple" title="领域">
                          ◈ {n}
                        </span>
                      ))}
                      {s.trace_standard_snapshot && (
                        <span
                          className="chip blue"
                          title={`来源：TraceStandard 仓库 · 快照 ${s.trace_standard_snapshot.slice(0, 8)}`}
                        >
                          仓库
                        </span>
                      )}
                      <span className="chip gray">{s.clause_count} 条款</span>
                      <span className={`chip ${s.testable_count > 0 ? "green" : "red"}`}>
                        {s.testable_count} 可检{s.testable_count === 0 ? " ⚠" : ""}
                      </span>
                      {s.failed_count > 0 && (
                        <span className="chip yellow" title={`${s.failed_count} 条条款标引失败`}>
                          {s.failed_count} 标引失败
                        </span>
                      )}
                      {!s.has_scope && (
                        <span
                          className="chip yellow"
                          title="无 scope_metadata，对齐时 scope 门控将跳过"
                        >
                          无 scope
                        </span>
                      )}
                      {stdRefCount(s.standard_id) > 0 && (
                        <span className="chip blue">
                          被 {stdRefCount(s.standard_id)} 个会话引用
                        </span>
                      )}
                      {s.imported_at && (
                        <span className="text-muted-foreground text-[10.5px]">
                          {fmtTime(s.imported_at)}
                        </span>
                      )}
                    </div>
                    <div className="actions">
                      {sugMap[s.standard_id] && (
                        <button
                          className="act-btn primary"
                          onClick={() => onSuggest(s.standard_id)}
                        >
                          <Sparkles size={12} /> 建议
                        </button>
                      )}
                      <button className="act-btn" onClick={() => onAssignDomain(s)}>
                        <Tag size={12} /> 领域
                      </button>
                      <button className="act-btn" onClick={() => onDetail(s)}>
                        <Eye size={12} /> 详情
                      </button>
                      <button className="act-btn" onClick={onReimport}>
                        <RefreshCw size={12} /> 重新导入
                      </button>
                      <button
                        className="act-btn danger"
                        onClick={(e) => onDelete(e, s)}
                        disabled={deleting === s.standard_id}
                      >
                        <Trash2 size={12} /> {deleting === s.standard_id ? "删除中…" : "删除"}
                      </button>
                    </div>
                  </div>
                </ContextMenuTrigger>
                <ContextMenuContent>
                  <ContextMenuItem onSelect={() => onDetail(s)}>
                    <Eye size={12} /> 查看详情
                  </ContextMenuItem>
                  <ContextMenuItem onSelect={() => onAssignDomain(s)}>
                    <Tag size={12} /> 领域标注
                  </ContextMenuItem>
                  <ContextMenuItem onSelect={onReimport}>
                    <RefreshCw size={12} /> 重新导入
                  </ContextMenuItem>
                  <ContextMenuItem destructive onSelect={(e) => onDelete(e, s)}>
                    <Trash2 size={12} /> 删除标准
                  </ContextMenuItem>
                </ContextMenuContent>
              </ContextMenu>
            ))}
          </div>
        ))
      )}
    </>
  );
}
