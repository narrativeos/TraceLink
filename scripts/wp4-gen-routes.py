#!/usr/bin/env python3
"""WP-4 路由生成：契约 commands × trace-core impl → api-server 路由 + handler。

规则：
- 路由名 = 命令名（POST /api/<cmd>），不发明新语义；
- 请求体 = 命令参数对象（前端 call(cmd, args) 的 args 原样），键按 snake_case→camelCase；
- 有 impl 的接真身；无 impl 的留 placeholder（data: null）。
生成后插入 routes/mod.rs 的 router() 前（handler 区）与 router() 内（路由区）。
"""
import json
import os
import re

# ---------- 1. impl 收集 ----------
impl_map = {}
for root, dirs, files in os.walk('trace-core/src'):
    for f in files:
        if not f.endswith('.rs'):
            continue
        path = os.path.join(root, f)
        src = open(path).read()
        rel = os.path.relpath(path, 'trace-core/src')[:-3]
        if rel.endswith('/mod') or rel.endswith('/lib'):
            rel = rel.rsplit('/', 1)[0]
        mod = 'trace_core::' + rel.replace(os.sep, '::')
        for m in re.finditer(r'pub fn ([a-z0-9_]+)_impl\(', src):
            cmd = m.group(1)
            i = m.end()
            depth = 1
            while i < len(src) and depth > 0:
                if src[i] == '(':
                    depth += 1
                elif src[i] == ')':
                    depth -= 1
                i += 1
            sig_text = src[m.end():i - 1]
            # 顶层逗号分割
            params = []
            depth = 0
            cur = ''
            for ch in sig_text:
                if ch in '(<[{':
                    depth += 1
                elif ch in ')>]}':
                    depth -= 1
                if ch == ',' and depth == 0:
                    if cur.strip():
                        params.append(cur.strip())
                    cur = ''
                else:
                    cur += ch
            if cur.strip():
                params.append(cur.strip())
            # 返回类型（`) -> RET  {`）
            ret_m = re.search(r'\)\s*->\s*([^{]+)\{', src[i:i+200])
            ret_type = ret_m.group(1).strip() if ret_m else 'Result<(), String>'
            parsed = []
            for p in params:
                pm = re.match(r'([a-z0-9_]+):\s*(.+)', p)
                if pm:
                    parsed.append((pm.group(1), pm.group(2).strip()))
            impl_map[cmd] = (mod, parsed, ret_type)


def camel(snake):
    parts = snake.split('_')
    return parts[0] + ''.join(w.capitalize() for w in parts[1:])


def param_expr(name, typ):
    """业务参数 → 从 body 反序列化的表达式。"""
    k = camel(name)
    t = typ
    # Option<Vec<...>> / Vec<...>
    def inner_expr(inner, x):
        inner = inner.strip()
        if inner == 'String':
            return f'{x}.as_str().map(|s| s.to_string())'
        if inner == '&str':
            return f'{x}.as_str().map(|s| s.to_string())'
        if inner in ('f32', 'f64'):
            return f'{x}.as_f64().map(|v| v as {inner})'
        if inner in ('i32', 'i64'):
            return f'{x}.as_i64().map(|v| v as {inner})'
        if inner in ('u32', 'usize'):
            return f'{x}.as_u64().map(|v| v as {inner})'
        if inner == 'bool':
            return f'{x}.as_bool()'
        if inner in ('Value', 'serde_json::Value'):
            return f'Some({x}.clone())'
        return f'serde_json::from_value({x}.clone()).ok()'
    if re.match(r'Option<Vec<', t):
        inner = t[10:-1].strip()
        return (f'body.get("{k}").and_then(|v| v.as_array()).map(|a| '
                f'a.iter().filter_map(|x| {inner_expr(inner, "x")}).collect())')
    if t.startswith('Vec<'):
        inner = t[4:-1].strip()
        return (f'body.get("{k}").and_then(|v| v.as_array()).map(|a| '
                f'a.iter().filter_map(|x| {inner_expr(inner, "x")}).collect())'
                f'.unwrap_or_default()')
    if t.startswith('&['):
        inner = t[2:-1].strip()
        return f'&{{ let v: Vec<{inner}> = {param_expr(name, "Vec<" + inner + ">")}; v }}'
    if t.startswith('Option<'):
        inner = t[7:-1].strip()
        return {
            'String': f'body.get("{k}").and_then(|v| v.as_str()).map(|s| s.to_string())',
            'bool': f'body.get("{k}").and_then(|v| v.as_bool())',
            'i32': f'body.get("{k}").and_then(|v| v.as_i64()).map(|v| v as i32)',
            'i64': f'body.get("{k}").and_then(|v| v.as_i64())',
            'u32': f'body.get("{k}").and_then(|v| v.as_u64()).map(|v| v as u32)',
            'usize': f'body.get("{k}").and_then(|v| v.as_u64()).map(|v| v as usize)',
            'f64': f'body.get("{k}").and_then(|v| v.as_f64())',
            'serde_json::Value': f'body.get("{k}").cloned()',
            'Value': f'body.get("{k}").cloned()',
            '&str': f'body.get("{k}").and_then(|v| v.as_str())',
            'PathBuf': f'body.get("{k}").and_then(|v| v.as_str()).map(std::path::PathBuf::from)',
            '&std::path::Path': f'body.get("{k}").and_then(|v| v.as_str()).map(std::path::PathBuf::from)',
            'String, std::string::String': f'body.get("{k}").and_then(|v| v.as_str()).map(|s| s.to_string())',
        }.get(inner, f'serde_json::from_value::<{inner}>(body.get("{k}").cloned().unwrap_or(Value::Null)).ok()')
    # 非 Option
    if t in ('PathBuf', 'std::path::PathBuf'):
        return f'body.get("{k}").and_then(|v| v.as_str()).map(std::path::PathBuf::from).unwrap_or_default()'
    if t in ('&Path', '&std::path::Path'):
        return f'&body.get("{k}").and_then(|v| v.as_str()).map(std::path::PathBuf::from).unwrap_or_default()'
    if t == 'String':
        return f'body.get("{k}").and_then(|v| v.as_str()).ok_or_else(|| ApiError::msg("缺 {k}"))?.to_string()'
    if t == '&str':
        return f'body.get("{k}").and_then(|v| v.as_str()).ok_or_else(|| ApiError::msg("缺 {k}"))?'
    if t == 'serde_json::Value':
        return f'body.get("{k}").cloned().unwrap_or(Value::Null)'
    if t == '&serde_json::Value':
        return f'&body.get("{k}").cloned().unwrap_or(Value::Null)'
    if t == 'Value':
        return f'body.get("{k}").cloned().unwrap_or(Value::Null)'
    if t == 'bool':
        return f'body.get("{k}").and_then(|v| v.as_bool()).unwrap_or(false)'
    if t in ('i32', 'i64'):
        return f'body.get("{k}").and_then(|v| v.as_i64()).unwrap_or(0) as {t}'
    if t in ('u32', 'usize'):
        return f'body.get("{k}").and_then(|v| v.as_u64()).unwrap_or(0) as {t}'
    if t == 'f64':
        return f'body.get("{k}").and_then(|v| v.as_f64()).unwrap_or(0.0)'
    # 自定义类型 → from_value
    return (f'serde_json::from_value::<{t}>(body.get("{k}").cloned()'
            f'.ok_or_else(|| ApiError::msg("缺 {k}"))?)'
            f'.map_err(|e| ApiError::msg(format!("参数 {k} 反序列化失败: {{e}}")))??')


STATE_PATTERNS = [
    (r'^&?crate::db::DbState$', 'db'),
    (r'^&?(mut )?rusqlite::Connection$', 'conn'),
]


def is_state(name, typ):
    for pat, kind in STATE_PATTERNS:
        if re.match(pat, typ):
            return kind
    if 'OptimizeTask' in typ:
        return 'task'
    if 'WorkerContext' in typ:
        return 'worker'
    if 'EventSink' in typ:
        return 'sink'
    return None


# ---------- 2. 生成 handler ----------
fixture = json.load(open('web-ui/tests/fixtures/command_contract.json'))
commands = sorted(fixture['commands'])
routes_src = open('api-server/src/routes/mod.rs').read()
existing = set(re.findall(r'\.route\(\s*"/api/([a-z0-9_]+)"', routes_src))

handlers = []
routes = []
n_real = n_ph = 0
for cmd in commands:
    if cmd in existing:
        continue
    if cmd in impl_map:
        mod, params, ret_type = impl_map[cmd]
        needs_conn = any(is_state(n, t) == 'conn' for n, t in params)
        needs_db = any(is_state(n, t) == 'db' for n, t in params)
        needs_task = any(is_state(n, t) == 'task' for n, t in params)
        needs_worker = any(is_state(n, t) == 'worker' for n, t in params)
        needs_sink = any(is_state(n, t) == 'sink' for n, t in params)
        has_body_param = any(is_state(n, t) is None for n, t in params)

        pre = []
        if needs_conn:
            conn_mut = any(is_state(n, tt) == 'conn' and tt.startswith('&mut') for n, tt in params)
            pre.append('    let mut conn = state.db.lock();' if conn_mut else '    let conn = state.db.lock();')
        if needs_sink:
            pre.append('    let sink = SseSink::new(state.events.clone());')
        args = []
        for n, t in params:
            kind = is_state(n, t)
            if kind == 'conn':
                args.append('&conn' if not t.startswith('&mut') else '&mut conn')
            elif kind == 'db':
                args.append('&state.db')
            elif kind == 'task':
                args.append('state.optimize_task.clone()' if t.startswith('std::sync::Arc') or t.startswith('Arc') else '&state.optimize_task')
            elif kind == 'worker':
                args.append('state.worker.clone()')
            elif kind == 'sink':
                if 'Arc' in t:
                    args.append('Arc::new(sink) as Arc<dyn EventSink>')
                else:
                    args.append('&sink')
            else:
                args.append(param_expr(n, t))

        body = []
        body.extend(pre)
        call = f'{mod}::{cmd}_impl'
        if args:
            call += f'({", ".join(args)})'
        if needs_worker or needs_task or needs_sink or has_body_param:
            sig_extra = ', Json(body): Json<Value>' if has_body_param else ''
        else:
            sig_extra = ''
        if ret_type.startswith('Result<'):
            body.append(f'    let out = {call}?;')
            body.append('    Ok(Json(json!({ "data": out })))')
        else:
            # 非 Result 返回：直接序列化
            body.append(f'    let out = {call};')
            body.append('    Ok(Json(json!({ "data": serde_json::to_value(out).unwrap_or(Value::Null) })))')

        # 签名
        sigs = ['State(state): State<Arc<AppState>>']
        if has_body_param:
            sigs.append('Json(body): Json<Value>')
        handlers.append(
            f'async fn {cmd}({", ".join(sigs)}) -> ApiResult {{\n'
            + '\n'.join(body) + '\n}'
        )
        routes.append(f'        .route("/api/{cmd}", post({cmd}))')
        n_real += 1
    else:
        handlers.append(
            f'async fn {cmd}(State(_state): State<Arc<AppState>>) -> ApiResult {{\n'
            f'    // TODO: core impl 未就绪（占位）\n'
            f'    Ok(Json(json!({{ "data": null }})))\n}}'
        )
        routes.append(f'        .route("/api/{cmd}", post({cmd}))')
        n_ph += 1

# ---------- 3. 插入 mod.rs ----------
marker_handler = 'pub fn router('
idx = routes_src.index(marker_handler)
insert_handler = '\n// ---- WP-4 生成（契约 commands × trace-core impl）----\n' + '\n\n'.join(handlers) + '\n\n'
t = routes_src[:idx] + insert_handler + routes_src[idx:]

# 路由行插到 `let api = Router::new()` 块内：找 router() 里最后的 .route( 行后
m = list(re.finditer(r'\.route\(', t))
last = m[-1]
# 找到该行末尾
eol = t.index('\n', last.end())
routes_block = '\n        // ---- WP-4 生成 ----' + '\n' + '\n'.join(routes)
t = t[:eol] + routes_block + t[eol:]

open('api-server/src/routes/mod.rs', 'w').write(t)
print(f'真实 handler {n_real}，占位 {n_ph}，合计新增路由 {n_real + n_ph}')