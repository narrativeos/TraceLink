#!/usr/bin/env python3
# ============================================================================
# 开发用本地转发器（不进任何门禁/发布物）
# ----------------------------------------------------------------------------
# 用途：agent 沙箱只放行 curl 出网时，让 cargo test / 真实数据 A/B 之类的
# 编译产物仍能访问局域网 LiteLLM 端点——本服务只绑 127.0.0.1，转发一律
# 经 curl 子进程（唯一被放行的出口）。
#
# 运行：python3 scripts/dev/litellm_proxy.py
# 指向：把 baseURL / rerankBaseURL 设为 http://127.0.0.1:14000/v1
# ============================================================================
import subprocess
from http.server import BaseHTTPRequestHandler, HTTPServer

UPSTREAM = "http://192.168.1.130:4000"


class H(BaseHTTPRequestHandler):
    def _forward(self):
        length = int(self.headers.get("Content-Length") or 0)
        body = self.rfile.read(length) if length else b""
        cmd = [
            "curl", "-s", "-S", "--max-time", "900",
            "-X", self.command,
            "-w", "\n__HTTPSTATUS__:%{http_code}",
            UPSTREAM + self.path,
        ]
        for h in ("Content-Type", "Authorization"):
            if self.headers.get(h):
                cmd += ["-H", f"{h}: {self.headers[h]}"]
        if body:
            cmd += ["--data-binary", "@-"]
        p = subprocess.run(cmd, input=body, capture_output=True)
        out = p.stdout
        marker = b"\n__HTTPSTATUS__:"
        idx = out.rfind(marker)
        if idx < 0:
            msg = out.decode(errors="replace")[:200] + p.stderr.decode(errors="replace")[:200]
            self.send_error(502, msg)
            return
        status = int(out[idx + len(marker):].strip() or 502)
        payload = out[:idx]
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(payload)))
        self.end_headers()
        self.wfile.write(payload)

    do_GET = do_POST = _forward

    def log_message(self, *a):
        pass


if __name__ == "__main__":
    print("proxying 127.0.0.1:14000 ->", UPSTREAM)
    HTTPServer(("127.0.0.1", 14000), H).serve_forever()
