//! 基准的共用外壳：计时、取中位数、输出 JSON。
//!
//! 为什么不用 criterion：本仓对性能的判定口径是「三次取中位数」（S0005 §5），
//! 一个自带 `main()` 的 `harness = false` 基准就够；引 criterion 会为基准长出
//! 一棵独立依赖树，与 H1（体积）和「不新增第三方依赖」的偏好都不划算。
//!
//! 输出约定：
//! - 人看的结论走 stderr，机器读的 JSON 走 stdout 或 `--out` 指定的文件；
//! - JSON 结构见 `docs/benchmarks/README.md`，`scripts/check-bench.mjs` 按它比对。

use std::fs;
use std::path::Path;
use std::time::Instant;

/// 一个指标的多次采样（毫秒）。
pub struct Metric {
    pub name: String,
    pub budget_ms: Option<f64>,
    pub samples_ms: Vec<f64>,
}

impl Metric {
    /// 中位数：样本数为偶数时取中间两个的均值，避免样本数影响口径。
    pub fn median(&self) -> f64 {
        let mut values = self.samples_ms.clone();
        values.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let mid = values.len() / 2;
        if values.len().is_multiple_of(2) && mid > 0 {
            (values[mid - 1] + values[mid]) / 2.0
        } else {
            values[mid]
        }
    }

    pub fn over_budget(&self) -> bool {
        self.budget_ms.is_some_and(|budget| self.median() > budget)
    }
}

/// 跑 `runs` 次采样；第一次不计入（预热，避免首轮缺页把中位数抬高）。
#[allow(dead_code)] // 各 bench 只调用 measure / measure_batched 之一
pub fn measure(
    name: impl Into<String>,
    budget_ms: Option<f64>,
    runs: usize,
    mut body: impl FnMut(),
) -> Metric {
    body();
    let mut samples_ms = Vec::with_capacity(runs);
    for _ in 0..runs.max(1) {
        let start = Instant::now();
        body();
        samples_ms.push(start.elapsed().as_secs_f64() * 1000.0);
    }
    Metric {
        name: name.into(),
        budget_ms,
        samples_ms,
    }
}

/// 亚毫秒级路径的采样：每次采样重复 `repeats` 次，输出仍折算为单次操作毫秒数。
///
/// 单次不到 1 ms 的调用会被时钟粒度与调度噪声淹没；批量平均后同一口径下
/// 的 20% 退化门禁才不会被噪声误触发。
#[allow(dead_code)] // 各 bench 只调用 measure / measure_batched 之一
pub fn measure_batched(
    name: impl Into<String>,
    budget_ms: Option<f64>,
    runs: usize,
    repeats: usize,
    mut body: impl FnMut(),
) -> Metric {
    let repeats = repeats.max(1);
    body();
    let mut samples_ms = Vec::with_capacity(runs);
    for _ in 0..runs.max(1) {
        let start = Instant::now();
        for _ in 0..repeats {
            body();
        }
        samples_ms.push(start.elapsed().as_secs_f64() * 1000.0 / repeats as f64);
    }
    Metric {
        name: name.into(),
        budget_ms,
        samples_ms,
    }
}

/// 打印人类可读的结论，并返回是否超预算。
pub fn report(kind: &str, metrics: &[Metric]) -> bool {
    let mut any_over = false;
    eprintln!("基准 {kind}");
    for metric in metrics {
        let med = metric.median();
        let verdict = match metric.budget_ms {
            Some(budget) if metric.over_budget() => {
                any_over = true;
                format!("OVER（预算 {budget:.0} ms）")
            }
            Some(budget) => format!("ok（预算 {budget:.0} ms）"),
            None => "仅记录".to_string(),
        };
        eprintln!(
            "  {:<32} {:>9.2} ms  {verdict}  样本 {}",
            metric.name,
            med,
            metric
                .samples_ms
                .iter()
                .map(|ms| format!("{ms:.2}"))
                .collect::<Vec<_>>()
                .join(" / ")
        );
    }
    any_over
}

/// 输出 JSON；`out` 为空时写到 stdout。
pub fn emit(kind: &str, metrics: &[Metric], out: Option<&Path>) -> std::io::Result<()> {
    let platform = format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH);
    let body = format!(
        "{{\n  \"schema\": 1,\n  \"kind\": \"{}\",\n  \"version\": \"{}\",\n  \"platform\": \"{}\",\n  \"metrics\": [\n{}\n  ]\n}}\n",
        escape(kind),
        env!("CARGO_PKG_VERSION"),
        escape(&platform),
        metrics
            .iter()
            .map(|metric| format!(
                "    {{ \"name\": \"{}\", \"median_ms\": {:.3}, \"budget_ms\": {}, \"samples_ms\": [{}] }}",
                escape(&metric.name),
                metric.median(),
                metric
                    .budget_ms
                    .map(|budget| format!("{budget:.1}"))
                    .unwrap_or_else(|| "null".to_string()),
                metric
                    .samples_ms
                    .iter()
                    .map(|ms| format!("{ms:.3}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ))
            .collect::<Vec<_>>()
            .join(",\n")
    );

    match out {
        Some(path) => {
            if let Some(parent) = path.parent()
                && !parent.as_os_str().is_empty()
            {
                fs::create_dir_all(parent)?;
            }
            fs::write(path, body)
        }
        None => {
            print!("{body}");
            Ok(())
        }
    }
}

fn escape(text: &str) -> String {
    text.replace('\\', "\\\\").replace('"', "\\\"")
}

/// 解析 `--out` / `--runs` / `--enforce-budget`，其余参数忽略。
pub struct Args {
    pub out: Option<String>,
    pub runs: usize,
    pub enforce_budget: bool,
}

pub fn parse_args() -> Args {
    let mut args = Args {
        out: None,
        runs: 3,
        enforce_budget: false,
    };
    let mut iter = std::env::args().skip(1);
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--out" => args.out = iter.next(),
            "--runs" => {
                if let Some(value) = iter.next().and_then(|v| v.parse().ok()) {
                    args.runs = value;
                }
            }
            "--enforce-budget" => args.enforce_budget = true,
            _ => {}
        }
    }
    args
}

/// 统一的收尾：写 JSON，超预算且要求强制时返回非零退出码。
pub fn finish(kind: &str, metrics: &[Metric], args: &Args) -> i32 {
    let over = report(kind, metrics);
    let out = args.out.as_deref().map(Path::new);
    if let Err(error) = emit(kind, metrics, out) {
        eprintln!("写入基准结果失败：{error}");
        return 1;
    }
    if over && args.enforce_budget {
        eprintln!("有指标超过 H3 预算：这次构建不能发版。");
        return 1;
    }
    0
}
