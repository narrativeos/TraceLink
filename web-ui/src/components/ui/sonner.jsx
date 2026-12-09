import {
  CircleCheckIcon,
  InfoIcon,
  Loader2Icon,
  OctagonXIcon,
  TriangleAlertIcon,
} from "lucide-react";
import { Toaster as Sonner } from "sonner";

// 非 Next.js 环境（Tauri 桌面应用），固定 light 主题；
// 样式沿用原 #toast 视觉：深色底 #0f1219（配色方案深色主题）、底部居中
const Toaster = ({ ...props }) => {
  return (
    <Sonner
      theme="light"
      position="bottom-center"
      className="toaster group"
      icons={{
        success: <CircleCheckIcon className="size-4" />,
        info: <InfoIcon className="size-4" />,
        warning: <TriangleAlertIcon className="size-4" />,
        error: <OctagonXIcon className="size-4" />,
        loading: <Loader2Icon className="size-4 animate-spin" />,
      }}
      style={{
        "--normal-bg": "#0f1219",
        "--normal-text": "#e4e7ee",
        "--normal-border": "#2e3648",
        "--border-radius": "8px",
      }}
      {...props}
    />
  );
};

export { Toaster };
