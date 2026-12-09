// 启动 Vite 前清理被占用的端口（tauri dev 的 beforeDevCommand 前置步骤）
// 背景：tauri dev 被强杀/终端直接关闭后，残留的 Vite 进程会占住 1420，
// 导致下次 `pnpm tauri dev` 的 beforeDevCommand 因 strictPort 直接失败。
// 用法：node scripts/free-port.mjs [port]（默认 1420）
import { execSync } from "node:child_process";

const port = process.argv[2] || "1420";

try {
  // lsof 无监听进程时退出码非 0 → 视为端口空闲
  const out = execSync(`lsof -nP -tiTCP:${port} -sTCP:LISTEN`, {
    stdio: ["ignore", "pipe", "ignore"],
  })
    .toString()
    .trim();
  const pids = [...new Set(out.split(/\s+/).filter(Boolean))];
  if (pids.length > 0) {
    console.log(`[free-port] 端口 ${port} 被占用（PID: ${pids.join(", ")}），清理残留进程`);
    for (const pid of pids) {
      try {
        process.kill(Number(pid), "SIGTERM");
      } catch {
        // 进程可能刚好已退出
      }
    }
    // 给 SIGTERM 一点时间优雅退出，仍存活则 SIGKILL
    await new Promise((r) => setTimeout(r, 500));
    for (const pid of pids) {
      try {
        process.kill(Number(pid), 0); // 探活
        process.kill(Number(pid), "SIGKILL");
      } catch {
        // 已退出
      }
    }
    console.log(`[free-port] 端口 ${port} 已释放`);
  }
} catch {
  // 端口空闲（或 lsof 不可用），无需处理
}
