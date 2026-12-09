// ============================================================================
// 快捷键总览
// ----------------------------------------------------------------------------
// 菜单「帮助 → 快捷键总览」与 ⌘⇧/ 共用。做成常驻弹窗而不是 toast：
// 参考类内容必须停在原地让用户按自己的节奏读（HIG），toast 会自己消失。
// ============================================================================
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Keyboard } from "lucide-react";
import { SHORTCUT_HELP } from "../utils/desktopCommands";

export default function ShortcutHelpDialog({ open, onOpenChange }) {
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent>
        <DialogHeader>
          <span className="icon-tile blue">
            <Keyboard size={15} />
          </span>
          <div className="min-w-0 flex-1">
            <DialogTitle>快捷键总览</DialogTitle>
            <DialogDescription>
              在输入框里打字时这些命令不会抢占按键（设置与快捷键总览除外）。
            </DialogDescription>
          </div>
        </DialogHeader>
        <table className="w-full border-collapse text-[12px]">
          <tbody>
            {SHORTCUT_HELP.map(([keys, desc]) => (
              <tr key={keys}>
                <th
                  scope="row"
                  className="w-28 py-1 pr-3 text-left font-normal"
                  style={{ borderBlockEnd: "1px solid var(--border)" }}
                >
                  <kbd
                    className="inline-block rounded px-1.5 py-0.5 font-sans text-[11.5px]"
                    style={{ background: "var(--surface2)", border: "1px solid var(--border)" }}
                  >
                    {keys}
                  </kbd>
                </th>
                <td
                  className="py-1"
                  style={{ borderBlockEnd: "1px solid var(--border)", color: "var(--muted)" }}
                >
                  {desc}
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </DialogContent>
    </Dialog>
  );
}
