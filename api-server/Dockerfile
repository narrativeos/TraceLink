# ============================================================================
# TraceLink api-server 镜像（多阶段）
# ----------------------------------------------------------------------------
# 构建上下文为仓库根目录：docker build -f api-server/Dockerfile .
# 配套根目录 .dockerignore 排除 target / node_modules / web-ui dist。
# 静态资源：web-ui 在 node 阶段构建，产物落到 /app/web-ui/dist ——
# 与编译期 CARGO_MANIFEST_DIR 烧进二进制的 ../web-ui/dist 路径一致。
# 数据：/data 卷（TRACELINK_HOME 指向它）。
# ============================================================================
FROM rust:1-bookworm AS builder
WORKDIR /app
# 依赖清单先行（缓存层）：只拷 workspace 清单与 crate 清单。
# desktop-app 被 .dockerignore 排除（tauri 桌面端不进 web 镜像），
# 但 workspace 成员解析需要它的清单存在 → 用 stub 凑数。
COPY Cargo.toml Cargo.lock ./
COPY trace-core/Cargo.toml trace-core/
COPY api-server/Cargo.toml api-server/
COPY desktop-app/Cargo.toml desktop-app/
RUN mkdir -p trace-core/src api-server/src desktop-app/src \
    && for d in trace-core api-server desktop-app; do \
         echo "" > $d/src/lib.rs; echo "fn main() {}" > $d/src/main.rs; \
       done \
    && cargo build --release -p api-server --quiet \
    || true
# 真源码（desktop-app 仍排除，补 stub 清单 + 空目标供 workspace 解析）
COPY trace-core/ trace-core/
COPY api-server/ api-server/
COPY desktop-app/Cargo.toml desktop-app/
# touch：COPY 保留宿主 mtime（可能早于缓存层产物），cargo 会误判新鲜而跳过重编
RUN find trace-core api-server desktop-app -name "*.rs" -exec touch {} + \
    && mkdir -p desktop-app/src \
    && echo "" > desktop-app/src/lib.rs \
    && echo "fn main() {}" > desktop-app/src/main.rs \
    && cargo build --release -p api-server

FROM node:22-bookworm-slim AS webui
WORKDIR /app/web-ui
COPY web-ui/package.json web-ui/pnpm-lock.yaml web-ui/pnpm-workspace.yaml ./
RUN corepack enable && pnpm install --frozen-lockfile
COPY web-ui/ ./
RUN pnpm build

FROM debian:bookworm-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/*
COPY --from=builder /app/target/release/api-server /usr/local/bin/api-server
COPY --from=webui /app/web-ui/dist /app/web-ui/dist
ENV TRACELINK_HOME=/data
VOLUME /data
EXPOSE 4802
CMD ["api-server"]