#!/usr/bin/env node
// 桌面壳首屏 / RSS / 筛选长任务的本地重复测量脚本（0.2 P2）。
//
// 口径：
// - 首屏：spawn 桌面壳 → 活动列表面板出现可见行与计数且无连接错误；每轮使用新的
//   WebView2 用户目录，模拟冷启动；取多轮中位数；
// - RSS：主进程 + 全部 WebView2 子进程的 WorkingSet 之和（Windows 用 CIM，其他平台用 ps）；
// - 筛选：向 [data-global-search] 派发 input 事件，等待列表标题 / 首行 / 行数变化并
//   完成两帧渲染；主线程任务时间取 CDP Performance.getMetrics 的 TaskDuration 差值
//   （不含等待防抖与网络的空闲时间），同时用 PerformanceObserver('longtask') 记录
//   ≥ 50 ms 的长任务。
//
// 依赖已生成的隔离夹具（scripts/perf-fixture.mjs）与可启动的桌面壳；
// 不触碰真实数据根，结束时会结束自己拉起的进程树。
import { spawn, spawnSync } from "node:child_process";
import { existsSync, mkdirSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:net";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "..");

function usage(message) {
  if (message) console.error(message);
  console.error(
    "用法：node scripts/perf-ui.mjs --app <桌面壳路径> --home <夹具 home> "
      + "[--count 2000] [--launches 1] [--samples 20] [--out <json>]",
  );
  process.exit(2);
}

function parseArgs(argv) {
  const options = {
    app: null,
    home: null,
    count: 2000,
    launches: 1,
    samples: 20,
    out: null,
    timeoutMs: 60_000,
  };
  for (let index = 0; index < argv.length; index += 1) {
    const arg = argv[index];
    const value = argv[index + 1];
    switch (arg) {
      case "--app":
        options.app = value;
        index += 1;
        break;
      case "--home":
        options.home = value;
        index += 1;
        break;
      case "--count":
        options.count = Number(value);
        index += 1;
        break;
      case "--launches":
        options.launches = Number(value);
        index += 1;
        break;
      case "--samples":
        options.samples = Number(value);
        index += 1;
        break;
      case "--out":
        options.out = value;
        index += 1;
        break;
      case "--timeout-ms":
        options.timeoutMs = Number(value);
        index += 1;
        break;
      case "-h":
      case "--help":
        usage();
        break;
      default:
        usage(`未知参数：${arg}`);
    }
  }
  if (!options.app) usage("缺少 --app");
  if (!options.home) usage("缺少 --home");
  if (!Number.isInteger(options.count) || options.count < 1) usage("--count 需要正整数");
  if (!Number.isInteger(options.launches) || options.launches < 1) {
    usage("--launches 需要正整数");
  }
  if (!Number.isInteger(options.samples) || options.samples < 1) {
    usage("--samples 需要正整数");
  }
  if (options.out === null) {
    options.out = join(ROOT, "target", "perf-ui", `${options.count}.json`);
  }
  return options;
}

function sleep(ms) {
  return new Promise((resolvePromise) => {
    setTimeout(resolvePromise, ms);
  });
}

function round(value, digits = 2) {
  if (value === null || value === undefined || !Number.isFinite(value)) return null;
  const factor = 10 ** digits;
  return Math.round(value * factor) / factor;
}

function median(values) {
  const sorted = values.filter((value) => Number.isFinite(value)).sort((a, b) => a - b);
  if (sorted.length === 0) return null;
  const mid = Math.floor(sorted.length / 2);
  return sorted.length % 2 === 0 ? (sorted[mid - 1] + sorted[mid]) / 2 : sorted[mid];
}

function p95(values) {
  const sorted = values.filter((value) => Number.isFinite(value)).sort((a, b) => a - b);
  if (sorted.length === 0) return null;
  const index = Math.min(sorted.length - 1, Math.ceil(sorted.length * 0.95) - 1);
  return sorted[index];
}

function freePort() {
  return new Promise((resolvePromise, reject) => {
    const server = createServer();
    server.unref();
    server.on("error", reject);
    server.listen(0, "127.0.0.1", () => {
      const { port } = server.address();
      server.close(() => resolvePromise(port));
    });
  });
}

async function waitForPageTarget(port, deadline, child, getStderr) {
  const endpoint = `http://127.0.0.1:${port}/json`;
  while (Date.now() < deadline) {
    if (child.exitCode !== null) {
      throw new Error(
        `桌面壳在调试端口就绪前退出（code=${child.exitCode}）：${getStderr()}`,
      );
    }
    try {
      const response = await fetch(endpoint, { signal: AbortSignal.timeout(1000) });
      if (response.ok) {
        const targets = await response.json();
        const page = targets.find(
          (item) => item.type === "page" && typeof item.webSocketDebuggerUrl === "string",
        );
        if (page) return page;
      }
    } catch {
      // WebView2 还没起调试端口，继续等。
    }
    await sleep(50);
  }
  throw new Error(`等待 WebView2 调试端口 ${port} 超时：${getStderr()}`);
}

function connectCdp(webSocketUrl) {
  return new Promise((resolvePromise, reject) => {
    const socket = new WebSocket(webSocketUrl);
    const pending = new Map();
    let nextId = 1;

    socket.addEventListener("open", () => {
      const send = (method, params = {}) =>
        new Promise((resolveSend, rejectSend) => {
          const id = nextId;
          nextId += 1;
          pending.set(id, { resolve: resolveSend, reject: rejectSend });
          socket.send(JSON.stringify({ id, method, params }));
        });
      const evaluate = async (expression, awaitPromise = true) => {
        const response = await send("Runtime.evaluate", {
          expression,
          awaitPromise,
          returnByValue: true,
        });
        if (response.exceptionDetails) {
          const detail =
            response.exceptionDetails.exception?.description
            ?? response.exceptionDetails.text
            ?? "页面脚本异常";
          throw new Error(detail);
        }
        return response.result?.value;
      };
      resolvePromise({
        send,
        evaluate,
        close: () => socket.close(),
      });
    });

    socket.addEventListener("message", (event) => {
      let message;
      try {
        message = JSON.parse(String(event.data));
      } catch {
        return;
      }
      if (typeof message.id !== "number") return;
      const handler = pending.get(message.id);
      if (!handler) return;
      pending.delete(message.id);
      if (message.error) {
        handler.reject(new Error(`CDP ${message.error.code}: ${message.error.message}`));
      } else {
        handler.resolve(message.result);
      }
    });

    socket.addEventListener("error", () => {
      reject(new Error(`WebView2 调试连接失败：${webSocketUrl}`));
    });
    socket.addEventListener("close", () => {
      for (const handler of pending.values()) {
        handler.reject(new Error("WebView2 调试连接已关闭"));
      }
      pending.clear();
    });
  });
}

const READY_EXPRESSION = `(() => {
  const pane = document.querySelector('.pane[data-list="active"]');
  const rows = pane ? pane.querySelectorAll('.mod-row').length : 0;
  const title = pane?.querySelector('.pane-title')?.textContent?.trim() ?? "";
  const offline = Boolean(document.querySelector(".connection-title"));
  return {
    ready: rows > 0 && title.length > 0 && !offline,
    rows,
    title,
    offline,
    href: location.href,
    perf_now_ms: performance.now(),
  };
})()`;

async function waitForReady(client, deadline, child, getStderr) {
  let lastState = null;
  while (Date.now() < deadline) {
    if (child.exitCode !== null) {
      throw new Error(`桌面壳在首屏就绪前退出（code=${child.exitCode}）：${getStderr()}`);
    }
    try {
      const state = await client.evaluate(READY_EXPRESSION, false);
      lastState = state;
      if (state?.ready) return state;
      if (state?.offline) {
        let bodyText = "";
        try {
          bodyText = await client.evaluate("document.body?.innerText?.slice(0, 400) ?? ''", false);
        } catch {
          // 页面可能正在切换。
        }
        throw new Error(
          `首屏显示连接错误：${state.href}；stderr=${getStderr()}；正文=${JSON.stringify(bodyText)}`,
        );
      }
    } catch (error) {
      if (String(error.message).includes("首屏显示连接错误")) throw error;
      // 页面还没加载完，继续等。
    }
    await sleep(25);
  }
  let bodyText = "";
  try {
    bodyText = await client.evaluate("document.body?.innerText?.slice(0, 400) ?? ''", false);
  } catch {
    // 页面可能已关闭。
  }
  throw new Error(
    `等待首屏列表就绪超时：${getStderr()}；DOM=${JSON.stringify(lastState)}；正文=${JSON.stringify(bodyText)}`,
  );
}

function readProcessTable() {
  if (process.platform === "win32") {
    const script =
      "$ErrorActionPreference='SilentlyContinue';"
      + " Get-CimInstance Win32_Process"
      + " | Select-Object ProcessId,ParentProcessId,WorkingSetSize"
      + " | ConvertTo-Json -Compress";
    const result = spawnSync("powershell.exe", ["-NoProfile", "-Command", script], {
      encoding: "utf8",
      timeout: 10_000,
      windowsHide: true,
    });
    if (result.status !== 0 || !result.stdout.trim()) return null;
    let parsed;
    try {
      parsed = JSON.parse(result.stdout);
    } catch {
      return null;
    }
    const rows = Array.isArray(parsed) ? parsed : [parsed];
    return rows.map((row) => ({
      pid: Number(row.ProcessId),
      ppid: Number(row.ParentProcessId),
      rss: Number(row.WorkingSetSize) || 0,
    }));
  }
  const result = spawnSync("ps", ["-eo", "pid=,ppid=,rss="], {
    encoding: "utf8",
    timeout: 10_000,
  });
  if (result.status !== 0) return null;
  return result.stdout
    .split("\n")
    .map((line) => line.trim().split(/\s+/))
    .filter((parts) => parts.length >= 3)
    .map((parts) => ({
      pid: Number(parts[0]),
      ppid: Number(parts[1]),
      rss: Number(parts[2]) * 1024,
    }));
}

function processTreeRssBytes(rootPid) {
  const table = readProcessTable();
  if (!table) return null;
  const byParent = new Map();
  for (const row of table) {
    const list = byParent.get(row.ppid) ?? [];
    list.push(row);
    byParent.set(row.ppid, list);
  }
  const rootRow = table.find((row) => row.pid === rootPid);
  if (!rootRow) return null;
  let total = 0;
  const queue = [rootRow];
  const seen = new Set();
  while (queue.length > 0) {
    const row = queue.shift();
    if (seen.has(row.pid)) continue;
    seen.add(row.pid);
    total += row.rss;
    for (const child of byParent.get(row.pid) ?? []) queue.push(child);
  }
  return total;
}

function filterQueries(count, samples) {
  const maxGroup = count >= 5000 ? 49 : 19;
  const groups = [];
  for (let group = 0; group <= maxGroup; group += 1) groups.push(group);
  const queries = [];
  for (let index = 0; index < samples; index += 1) {
    const group = groups[Math.floor((index * groups.length) / samples) % groups.length];
    queries.push(`Synth Mod ${String(group).padStart(2, "0")}`);
  }
  return queries;
}

const INSTALL_OBSERVER_EXPRESSION = `(() => {
  window.__rimanLongTasks = [];
  try {
    const observer = new PerformanceObserver((list) => {
      for (const entry of list.getEntries()) {
        window.__rimanLongTasks.push({ start: entry.startTime, duration: entry.duration });
      }
    });
    observer.observe({ type: "longtask" });
    window.__rimanLongTaskObserver = observer;
  } catch {}
  return true;
})()`;

function filterStepExpression(query) {
  return `(async () => {
    const input = document.querySelector("[data-global-search]");
    if (!(input instanceof HTMLInputElement)) throw new Error("找不到全局搜索输入框");
    const pane = document.querySelector('.pane[data-list="active"]');
    const snapshot = () => {
      const title = pane?.querySelector(".pane-title")?.textContent?.trim() ?? "";
      const rows = pane ? [...pane.querySelectorAll(".mod-row")] : [];
      return { title, firstId: rows[0]?.dataset.id ?? null, rows: rows.length };
    };
    const before = snapshot();
    window.__rimanLongTasks = [];
    const started = performance.now();
    input.focus();
    input.value = ${JSON.stringify(query)};
    input.dispatchEvent(new Event("input", { bubbles: true }));
    const deadline = performance.now() + 1500;
    let changed = false;
    while (performance.now() < deadline) {
      await new Promise((resolve) => setTimeout(resolve, 25));
      const now = snapshot();
      if (now.title !== before.title || now.firstId !== before.firstId || now.rows !== before.rows) {
        changed = true;
        break;
      }
    }
    await new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)));
    await new Promise((resolve) => setTimeout(resolve, 0));
    const after = snapshot();
    return {
      changed,
      wall_ms: performance.now() - started,
      title: after.title,
      visible_rows: after.rows,
      long_tasks: window.__rimanLongTasks.slice(),
    };
  })()`;
}

function taskDurationSeconds(metrics) {
  const metric = metrics.find((item) => item.name === "TaskDuration");
  return metric ? Number(metric.value) : null;
}

async function measureFilter(client, count, samples) {
  await client.evaluate(INSTALL_OBSERVER_EXPRESSION);
  const queries = filterQueries(count, samples);
  const rows = [];
  const allLongTasks = [];

  for (const query of queries) {
    const beforeMetrics = await client.send("Performance.getMetrics");
    const beforeTask = taskDurationSeconds(beforeMetrics.metrics);
    const beforeWall = performance.now();
    const result = await client.evaluate(filterStepExpression(query));
    const wallMs = performance.now() - beforeWall;
    const afterMetrics = await client.send("Performance.getMetrics");
    const afterTask = taskDurationSeconds(afterMetrics.metrics);
    const taskMs =
      beforeTask !== null && afterTask !== null ? (afterTask - beforeTask) * 1000 : null;
    const longTasks = Array.isArray(result.long_tasks) ? result.long_tasks : [];
    allLongTasks.push(...longTasks);
    rows.push({
      query,
      task_ms: round(taskMs),
      wall_ms: round(wallMs),
      settle_ms: round(result.wall_ms),
      changed: Boolean(result.changed),
      visible_rows: result.visible_rows,
      long_tasks: longTasks.map((task) => ({
        start_ms: round(task.start, 1),
        duration_ms: round(task.duration),
      })),
    });
  }

  const taskValues = rows.map((row) => row.task_ms).filter((value) => value !== null);
  const settleValues = rows.map((row) => row.settle_ms);
  const maxLongTask = allLongTasks.reduce(
    (maximum, task) => Math.max(maximum, task.duration),
    0,
  );
  return {
    samples: rows.length,
    p95_task_ms: round(p95(taskValues)),
    max_task_ms: round(Math.max(...taskValues)),
    p95_settle_ms: round(p95(settleValues)),
    long_task_count: allLongTasks.length,
    max_long_task_ms: round(maxLongTask),
    long_tasks_over_100ms: allLongTasks.filter((task) => task.duration > 100).length,
    rows,
  };
}

async function stopProcess(child) {
  if (!child || child.exitCode !== null) return;
  if (process.platform === "win32") {
    spawnSync("taskkill", ["/PID", String(child.pid), "/T", "/F"], {
      stdio: "ignore",
      windowsHide: true,
    });
  } else {
    try {
      process.kill(-child.pid, "SIGTERM");
    } catch {
      try {
        child.kill("SIGTERM");
      } catch {
        // 已退出。
      }
    }
  }
  const deadline = Date.now() + 5000;
  while (child.exitCode === null && Date.now() < deadline) await sleep(50);
  if (child.exitCode === null) {
    try {
      child.kill("SIGKILL");
    } catch {
      // 已退出。
    }
    await sleep(100);
  }
}

async function runLaunch(options, launchIndex) {
  const port = await freePort();
  const webviewDir = join(options.home, "..", "webview2", `launch-${launchIndex}-${Date.now()}`);
  mkdirSync(webviewDir, { recursive: true });
  const env = {
    ...process.env,
    RIMAN_HOME: options.home,
    WEBVIEW2_USER_DATA_FOLDER: webviewDir,
    WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${port}`,
  };
  const started = performance.now();
  const child = spawn(options.app, [], {
    cwd: dirname(options.app),
    env,
    stdio: ["ignore", "ignore", "pipe"],
    windowsHide: false,
    detached: process.platform !== "win32",
  });
  let stderrText = "";
  child.stderr?.on("data", (chunk) => {
    stderrText = `${stderrText}${chunk}`.slice(-4000);
  });
  const getStderr = () => stderrText.trim() || "(无 stderr 输出)";
  let client = null;
  try {
    const deadline = Date.now() + options.timeoutMs;
    const target = await waitForPageTarget(port, deadline, child, getStderr);
    client = await connectCdp(target.webSocketDebuggerUrl);
    await client.send("Runtime.enable");
    await client.send("Performance.enable");
    const ready = await waitForReady(client, deadline, child, getStderr);
    const firstScreenMs = performance.now() - started;
    const rssAfterReady = processTreeRssBytes(child.pid);
    const steps = await measureFilter(client, options.count, options.samples);
    const rssAfterFilter = processTreeRssBytes(child.pid);
    return {
      first_screen_ms: round(firstScreenMs),
      page_ready_ms: round(ready.perf_now_ms),
      pane_title: ready.title,
      visible_rows: ready.rows,
      rss_after_ready_mb: rssAfterReady === null ? null : round(rssAfterReady / 1024 / 1024),
      rss_after_filter_mb: rssAfterFilter === null ? null : round(rssAfterFilter / 1024 / 1024),
      filter: steps,
    };
  } finally {
    client?.close();
    await stopProcess(child);
    rmSync(webviewDir, { recursive: true, force: true });
  }
}

async function main() {
  const options = parseArgs(process.argv.slice(2));
  const app = resolve(options.app);
  const home = resolve(options.home);
  if (!existsSync(app)) {
    console.error(`找不到桌面壳：${app}`);
    process.exit(2);
  }
  if (!existsSync(join(home, "settings.json"))) {
    console.error(
      `找不到夹具设置：${join(home, "settings.json")}（先运行 node scripts/perf-fixture.mjs）`,
    );
    process.exit(2);
  }
  const normalized = { ...options, app, home };

  const runs = [];
  for (let launch = 0; launch < normalized.launches; launch += 1) {
    const run = await runLaunch(normalized, launch);
    runs.push(run);
    console.error(
      `第 ${launch + 1}/${normalized.launches} 轮：首屏 ${run.first_screen_ms} ms，`
        + `RSS ${run.rss_after_ready_mb ?? "—"} MB，`
        + `筛选 p95 主线程任务 ${run.filter.p95_task_ms} ms，`
        + `长任务 ${run.filter.long_task_count} 个（>100 ms ${run.filter.long_tasks_over_100ms} 个）`,
    );
  }

  const firstScreenValues = runs.map((run) => run.first_screen_ms);
  const rssValues = runs
    .map((run) => run.rss_after_ready_mb)
    .filter((value) => value !== null);
  const p95TaskValues = runs.map((run) => run.filter.p95_task_ms);
  const over100Values = runs.map((run) => run.filter.long_tasks_over_100ms);
  const firstScreenBudget = normalized.count >= 5000 ? 1500 : 1000;
  const summary = {
    first_screen_ms_median: round(median(firstScreenValues)),
    first_screen_budget_ms: firstScreenBudget,
    first_screen_pass: (median(firstScreenValues) ?? Number.POSITIVE_INFINITY) <= firstScreenBudget,
    rss_mb_median: round(median(rssValues)),
    filter_p95_task_ms_max: round(Math.max(...p95TaskValues)),
    filter_p95_budget_ms: 50,
    filter_p95_pass: Math.max(...p95TaskValues) <= 50,
    filter_long_tasks_over_100ms: Math.max(...over100Values),
    filter_long_task_pass: Math.max(...over100Values) === 0,
  };
  const report = {
    schema: 1,
    kind: "perf-ui",
    recorded_at: new Date().toISOString().slice(0, 10),
    platform: `${process.platform}-${process.arch}`,
    count: normalized.count,
    launches: normalized.launches,
    filter_samples: normalized.samples,
    app: normalized.app,
    home: normalized.home,
    runs,
    summary,
  };
  const outPath = resolve(normalized.out);
  mkdirSync(dirname(outPath), { recursive: true });
  writeFileSync(outPath, `${JSON.stringify(report, null, 2)}\n`, "utf8");

  console.log("UI 性能测量");
  console.log(`  模组数       ${normalized.count}（${normalized.launches} 轮）`);
  console.log(`  首屏中位数   ${summary.first_screen_ms_median} ms（预算 ${firstScreenBudget} ms）`);
  console.log(`  RSS 中位数   ${summary.rss_mb_median ?? "未采集"} MB`);
  console.log(
    `  筛选 p95     ${summary.filter_p95_task_ms_max} ms（预算 50 ms），`
      + `>100 ms 长任务 ${summary.filter_long_tasks_over_100ms} 个`,
  );
  console.log(`  结果         ${outPath}`);
  const passed =
    summary.first_screen_pass && summary.filter_p95_pass && summary.filter_long_task_pass;
  if (!passed) {
    console.log("  判定         有指标未达目标（看上面三项与 runs 明细）");
  } else {
    console.log("  判定         通过");
  }
  process.exit(passed ? 0 : 1);
}

main().catch((error) => {
  console.error(`UI 性能测量失败：${error.message}`);
  process.exit(1);
});