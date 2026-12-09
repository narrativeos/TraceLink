// vite-node 配置：把 @tauri-apps/api/core 别名到 mock（读真实 DB），
// 并允许解析 src/ 下的目录导入（../persistence → ../persistence/index.js）。
import { defineConfig } from "vite";
import path from "path";
import { fileURLToPath } from "url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));

export default defineConfig({
  resolve: {
    alias: {
      "@tauri-apps/api/core": path.resolve(__dirname, "tauri-invoke-mock.js")
    }
  },
  server: {
    fs: { allow: [path.resolve(__dirname, "../..")] }
  }
});