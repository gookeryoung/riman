#!/usr/bin/env bash
# RimSort 本地任务入口：Makefile 只做目标映射，实际逻辑都在这里。
# 兼容 Windows（Git Bash）与 Linux；CI 直接调用同名目标。
#
# 约定：
# - 每个门禁步骤单独打一行结果，成功只留一行、失败才展开输出；
#   否则真正的失败会被几十行正常输出挤出屏幕。
# - 工作区尚未建立（没有 Cargo.toml）时跳过 Rust 步骤并打印 skip，
#   这样「只有文档与配置」的阶段也能跑完整门禁。
set -uo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

# ---------------------------------------------------------------- 运行时探测

# 部分客户端（豆包等 agent 沙箱）会把自己内嵌的 Node 注入 PATH 首位，
# 直接跑 `node` 会命中那份副本，版本与文档声明的不同。优先挑系统安装的 node。
pick_node() {
  local IFS=':'
  local d
  for d in $PATH; do
    case "$d" in
      *sandbox_runtime*|*Doubao*|*doubao*) continue ;;
    esac
    if [ -x "$d/node" ]; then printf '%s\n' "$d/node"; return 0; fi
    if [ -x "$d/node.exe" ]; then printf '%s\n' "$d/node.exe"; return 0; fi
  done
  command -v node 2>/dev/null || true
}

NODE="${RIMSORT_NODE:-$(pick_node)}"

have() { command -v "$1" >/dev/null 2>&1; }

CARGO_READY=0
if [ -f Cargo.toml ] && have cargo; then CARGO_READY=1; fi

UI_READY=0
if [ -f apps/desktop/package.json ]; then UI_READY=1; fi

# ---------------------------------------------------------------- 输出

RC=0

section() { printf '\n%s\n' "$1"; }

# 跑一个门禁步骤：成功一行，失败展开输出。
run_step() {
  local name="$1"; shift
  local log start
  log="$(mktemp)"
  start=$SECONDS
  if "$@" >"$log" 2>&1; then
    printf '  ok   %-16s %ss\n' "$name" "$((SECONDS - start))"
  else
    printf '  FAIL %-16s %ss\n' "$name" "$((SECONDS - start))"
    sed 's/^/       /' "$log"
    RC=1
  fi
  rm -f "$log"
}

skip_step() { printf '  skip %-16s %s\n' "$1" "$2"; }

require_node() {
  if [ -z "$NODE" ] || [ ! -x "$NODE" ]; then
    printf '  FAIL %-16s %s\n' "node" "找不到可用的 node（可用 RIMSORT_NODE 指定）"
    RC=1
    return 1
  fi
  return 0
}

# ---------------------------------------------------------------- 目标实现

cmd_help() {
  cat <<'EOF'
RimSort 开发任务入口（make <target>）

开工 / 内环
  help              显示本帮助
  doctor            检查工具链（rustc / cargo / node / git）
  preflight         开工体检：环境 + 脏工作区 + check-fast
  check-fast        秒级静态门禁：文档 + 治理脚本 + 依赖方向 + fmt + clippy
  check             完整门禁：check-fast + cargo test
  ui                前端门禁：svelte-check + 构建
  dev               桌面开发模式（tauri dev），无工作区时提示

文档
  doc-lint          文档门禁（链接 / 锚点 / 表格 / 引用 / 体积）
  constraint-check  硬约束台账校验
  adr-check         ADR 落地状态校验
  adr               列出 ADR 及其期状态（只读视图）
  scripts-test      治理脚本单测（node --test）

交付
  version           打印版本并校验各落点一致（来源 VERSION）
  bump              升版并同步落点：make bump V=X.Y.Z
  dist              按 ADR 0009 交付矩阵打包到 dist/（DRY=1 只打印计划）
  b | build         构建桌面安装包（tauri build，单平台调试用）

性能
  bench             跑全部基准，结果写 target/bench/*.json（BENCH_RUNS 可调次数）
  bench-check       跑基准 + 和 docs/benchmarks/baseline.json 比（ADR 0009 D7）

其他
  hooks             安装 git 钩子（core.hooksPath = scripts/hooks）
  clean             清理构建产物
EOF
}

cmd_doctor() {
  section "工具链"
  local ok=0
  for tool in git node rustc cargo; do
    if have "$tool"; then
      printf '  ok   %-8s %s\n' "$tool" "$("$tool" --version 2>/dev/null | head -n 1)"
    else
      printf '  warn %-8s 未安装\n' "$tool"
      ok=1
    fi
  done
  [ -n "$NODE" ] && printf '  node   %s\n' "$NODE"
  [ "$CARGO_READY" -eq 0 ] && printf '  note   Cargo.toml 不存在或 cargo 不可用：Rust 门禁将跳过\n'
  return $ok
}

# 版本号唯一真源是 VERSION（ADR 0009 P0）；这里只取纯值给 preflight 之类的行内输出用。
version_string() {
  if [ -n "$NODE" ] && [ -x "$NODE" ] && [ -f scripts/version.mjs ]; then
    "$NODE" scripts/version.mjs --print
  elif [ -f VERSION ]; then
    tr -d '[:space:]' < VERSION
  else
    printf '0.0.0-planning\n'
  fi
}

cmd_version() {
  require_node || return 1
  "$NODE" scripts/version.mjs
}

cmd_bump() {
  require_node || return 1
  local next="${V:-${1:-}}"
  if [ -z "$next" ]; then
    printf '用法：make bump V=X.Y.Z（当前 %s）\n' "$(version_string)" >&2
    return 2
  fi
  "$NODE" scripts/version.mjs bump "$next"
}

cmd_scripts_test() {
  require_node || return 1
  "$NODE" --test "scripts/tests/*.test.mjs"
}

cmd_dist() {
  require_node || return 1
  if [ "${DRY:-}" = "1" ]; then
    "$NODE" scripts/package.mjs --dry-run
  else
    "$NODE" scripts/package.mjs
  fi
}

# 基准：--out 必须是绝对路径。cargo 把 bench 的工作目录设在 crate 目录，
# 相对路径会悄悄写到 crates/core/target/bench/（见 docs/benchmarks/README.md §3）。
BENCH_RUNS="${BENCH_RUNS:-3}"
BENCH_OUT="$ROOT/target/bench"

cmd_bench() {
  if [ "$CARGO_READY" -eq 0 ]; then
    echo "没有 Cargo.toml 或 cargo 不可用：基准跳过。"
    return 0
  fi
  local bench rc=0
  mkdir -p "$BENCH_OUT"
  for bench in sort scan save import check mods_config db logs; do
    printf '\n基准 %s\n' "$bench"
    cargo bench -p rimsort-core --bench "$bench" -- \
      "$@" --out "$BENCH_OUT/$bench.json" --runs "$BENCH_RUNS" || rc=1
  done
  return $rc
}

cmd_bench_check() {
  require_node || return 1
  local rc=0
  cmd_bench --enforce-budget || rc=1
  # 超预算时基准已经失败，但仍然跑一次比对，把「哪一项、差多少」打全。
  "$NODE" scripts/check-bench.mjs || rc=1
  if [ "$rc" -eq 0 ]; then
    printf '\nbench-check 通过\n'
  else
    printf '\nbench-check 失败：修回归或按 ADR 0009 D7 更新基线，别调容差\n'
  fi
  return $rc
}

cmd_doc_lint() {
  require_node || return 1
  "$NODE" scripts/check-docs.mjs
}

cmd_constraint_check() {
  require_node || return 1
  "$NODE" scripts/check-constraints.mjs
}

cmd_adr_check() {
  require_node || return 1
  "$NODE" scripts/check-adr.mjs
}

cmd_adr() {
  local dir="docs/adr"
  [ -d "$dir" ] || { echo "没有 $dir"; return 0; }
  printf '%-42s %-12s %s\n' "ADR" "Status" "未落地期"
  local f status pending
  for f in "$dir"/[0-9][0-9][0-9][0-9]-*.md; do
    [ -e "$f" ] || continue
    status="$(sed -n 's/^Status: *//p' "$f" | head -n 1)"
    pending="$(grep -c '| 未开始 |' "$f" 2>/dev/null || true)"
    printf '%-42s %-12s %s\n' "$(basename "$f")" "${status:-?}" "${pending:-0}"
  done
}

cmd_check_fast() {
  section "check-fast"
  RC=0

  section "  文档"
  run_step "doc-lint" "$NODE" scripts/check-docs.mjs
  run_step "constraints" "$NODE" scripts/check-constraints.mjs
  run_step "adr" "$NODE" scripts/check-adr.mjs

  section "  治理脚本"
  run_step "version" "$NODE" scripts/version.mjs --check
  run_step "scripts" "$NODE" --test "scripts/tests/*.test.mjs"

  section "  Rust"
  if [ "$CARGO_READY" -eq 1 ]; then
    run_step "deps" "$NODE" scripts/check-deps.mjs
    run_step "fmt" cargo fmt --all --check
    run_step "clippy" cargo clippy --workspace --all-targets -- -D warnings
  else
    skip_step "deps" "无 Cargo.toml"
    skip_step "fmt" "无 Cargo.toml"
    skip_step "clippy" "无 Cargo.toml"
  fi

  section "  前端"
  if [ "$UI_READY" -eq 1 ]; then
    run_step "ui-check" bash -c 'cd apps/desktop && npm run check --silent'
  else
    skip_step "ui-check" "无 apps/desktop/package.json"
  fi

  if [ "$RC" -eq 0 ]; then
    printf '\ncheck-fast 通过\n'
    return 0
  fi
  printf '\ncheck-fast 失败：只修根因，不绕过（AGENTS.md §3.2）\n'
  return 1
}

cmd_check() {
  cmd_check_fast || return 1
  section "check"
  RC=0
  if [ "$CARGO_READY" -eq 1 ]; then
    run_step "test" cargo test --workspace
  else
    skip_step "test" "无 Cargo.toml"
  fi
  if [ "$RC" -eq 0 ]; then
    printf '\ncheck 通过\n'
    return 0
  fi
  printf '\ncheck 失败\n'
  return 1
}

cmd_ui() {
  if [ "$UI_READY" -eq 0 ]; then
    echo "apps/desktop/package.json 不存在：前端尚未建立，跳过 make ui。"
    return 0
  fi
  section "ui"
  RC=0
  run_step "npm-ci" bash -c 'cd apps/desktop && ([ -f node_modules/.bin/svelte-check ] || npm ci --silent)'
  run_step "ui-check" bash -c 'cd apps/desktop && npm run check --silent'
  run_step "ui-build" bash -c 'cd apps/desktop && npm run build --silent'
  if [ "$RC" -eq 0 ]; then printf '\nui 通过\n'; else printf '\nui 失败\n'; return 1; fi
}

cmd_dev() {
  if [ "$UI_READY" -eq 0 ]; then
    echo "apps/desktop 尚未建立：按 docs/specs/0005-migration-roadmap.md 的 P2 先落桌面壳。"
    return 0
  fi
  (cd apps/desktop && npm run tauri dev)
}

cmd_b() {
  if [ "$UI_READY" -eq 0 ]; then
    echo "apps/desktop 尚未建立，无法打包。"
    return 1
  fi
  (cd apps/desktop && npm run tauri build)
}

cmd_hooks() {
  if [ ! -d .git ]; then
    echo "当前目录不是 git 仓库：先 git init -b main。"
    return 1
  fi
  git config core.hooksPath scripts/hooks
  echo "已设置 core.hooksPath = scripts/hooks"
}

cmd_preflight() {
  printf 'RimSort preflight\n'
  printf '  目录   %s\n' "$ROOT"
  printf '  版本   %s\n' "$(version_string)"
  printf '  分支   %s\n' "$(git rev-parse --abbrev-ref HEAD 2>/dev/null || echo '(未初始化 git)')"

  local dirty=""
  if [ -d .git ]; then
    dirty="$(git status --porcelain 2>/dev/null | wc -l | tr -d ' ')"
  fi
  if [ -n "$dirty" ] && [ "$dirty" != "0" ]; then
    printf '  工作区 %s 个未提交改动（若不是本次任务的，先确认再动手）\n' "$dirty"
  fi

  cmd_check_fast
  local rc=$?
  if [ $rc -eq 0 ]; then
    printf '\nPREFLIGHT OK\n'
  else
    printf '\nPREFLIGHT FAIL：先修基线，不把红带进新改动\n'
  fi
  return $rc
}

cmd_clean() {
  if [ "$CARGO_READY" -eq 1 ]; then cargo clean; fi
  [ -d apps/desktop/dist ] && rm -rf apps/desktop/dist
  echo "清理完成"
}

# ---------------------------------------------------------------- 分发

case "${1:-help}" in
  help|-h|--help) cmd_help ;;
  doctor) cmd_doctor ;;
  version) cmd_version; RC=$? ;;
  bump) cmd_bump "${2:-}"; RC=$? ;;
  dist) cmd_dist; RC=$? ;;
  bench) cmd_bench; RC=$? ;;
  bench-check|bench_check) cmd_bench_check; RC=$? ;;
  scripts-test|scripts_test) cmd_scripts_test; RC=$? ;;
  doc-lint|doc_lint) cmd_doc_lint ;;
  constraint-check|constraint_check) cmd_constraint_check ;;
  adr-check|adr_check) cmd_adr_check ;;
  adr) cmd_adr ;;
  check-fast|check_fast) cmd_check_fast ;;
  check) cmd_check ;;
  ui) cmd_ui ;;
  dev) cmd_dev ;;
  b|build) cmd_b ;;
  hooks) cmd_hooks ;;
  preflight) cmd_preflight ;;
  clean) cmd_clean ;;
  *)
    echo "未知目标：$1（make help 看全部）" >&2
    exit 2
    ;;
esac

exit $RC