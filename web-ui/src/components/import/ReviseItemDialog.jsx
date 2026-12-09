// ============================================================================
// 检测项修订弹框（UI 重设计 §3.3 增强 2：识别错误修订 + 留痕）
// ----------------------------------------------------------------------------
// 用户「标记错误」后弹出：改正检测项字段（名称/试验方法/实测值/结论）+ 备注。
// 保存 → revise_report_item（改 report_items + 审计留痕 from/to，同事务）。
// 字段白名单与后端一致：name / test_method / measured_values / item_conclusion。
// ============================================================================
import { useState } from "react";
import { toast } from "sonner";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
  DialogFooter,
} from "@/components/ui/dialog";
import { Button } from "@/components/ui/button";
import { db } from "../../persistence";

const FIELD_LABEL = {
  name: "检测项名称",
  test_method: "试验方法",
  measured_values: "实测值",
  item_conclusion: "单项结论",
};

// measured_values 在 DB 是 JSON 数组字符串；编辑时转成逗号分隔文本，保存时还原
function mvToText(v) {
  if (v == null) return "";
  if (Array.isArray(v)) return v.join(", ");
  try {
    const p = JSON.parse(v);
    return Array.isArray(p) ? p.join(", ") : String(v);
  } catch {
    return String(v);
  }
}
function textToMv(t) {
  const arr = t
    .split(/[,，]/)
    .map((s) => s.trim())
    .filter(Boolean);
  return JSON.stringify(arr);
}

export default function ReviseItemDialog({ open, item, reportId, onOpenChange, onRevised }) {
  const [field, setField] = useState("name");
  const [value, setValue] = useState("");
  const [note, setNote] = useState("");
  const [saving, setSaving] = useState(false);

  // 打开时按 item 初始化（默认改名称；实测值转文本）
  const [lastItem, setLastItem] = useState(null);
  if (open && item && item !== lastItem) {
    setLastItem(item);
    setField("name");
    setValue(field === "measured_values" ? mvToText(item.measured_values) : item.name || "");
    setNote("");
  }

  const switchField = (f) => {
    setField(f);
    if (!item) return;
    setValue(f === "measured_values" ? mvToText(item.measured_values) : item[f] || "");
  };

  const doSave = async () => {
    setSaving(true);
    try {
      const newValue = field === "measured_values" ? textToMv(value) : value;
      await db.reviseReportItem(reportId, item.item_id, field, newValue, note || null, "当前用户");
      toast.success("已修订并留痕");
      onRevised?.(item.item_id, field);
      onOpenChange(false);
    } catch (e) {
      console.error(e);
      toast.error("修订失败：" + (e.message || e));
    } finally {
      setSaving(false);
    }
  };

  if (!open || !item) return null;

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="w-md">
        <DialogHeader>
          <DialogTitle>修订检测项</DialogTitle>
          <DialogDescription>
            {item.item_id} · {item.name}（修订将留痕：原值 → 新值）
          </DialogDescription>
        </DialogHeader>
        <div className="grid gap-3">
          <div className="grid gap-1.5">
            <div className="field-label">修订字段</div>
            <div className="flex flex-wrap gap-1.5">
              {Object.keys(FIELD_LABEL).map((f) => (
                <button
                  key={f}
                  className={"chip " + (field === f ? "blue" : "gray")}
                  onClick={() => switchField(f)}
                >
                  {FIELD_LABEL[f]}
                </button>
              ))}
            </div>
          </div>
          <div className="grid gap-1.5">
            <div className="field-label">{FIELD_LABEL[field]}</div>
            {field === "measured_values" ? (
              <textarea
                className="field-input min-h-16"
                value={value}
                onChange={(e) => setValue(e.target.value)}
                placeholder="实测值，多个用逗号分隔"
              />
            ) : (
              <input
                className="field-input"
                value={value}
                onChange={(e) => setValue(e.target.value)}
                placeholder={FIELD_LABEL[field]}
              />
            )}
          </div>
          <div className="grid gap-1.5">
            <div className="field-label">备注（可选）</div>
            <input
              className="field-input"
              value={note}
              onChange={(e) => setNote(e.target.value)}
              placeholder="如：原识别错误，按报告 P12 更正"
            />
          </div>
        </div>
        <DialogFooter>
          <Button variant="ghost" onClick={() => onOpenChange(false)} disabled={saving}>
            取消
          </Button>
          <Button onClick={doSave} disabled={saving}>
            {saving ? "保存中…" : "保存修订"}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
