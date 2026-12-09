import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import { initTheme } from "./utils/theme";
import { initWindowState } from "./utils/windowState";
import "./styles.css";

// 桌面规范：启动即跟随系统深浅色；恢复上次窗口尺寸/位置
initTheme();
initWindowState();

ReactDOM.createRoot(document.getElementById("root")).render(
  <React.StrictMode>
    <App />
  </React.StrictMode>
);
