//! `rimsort sort`：扫描模组目录、排序并打印加载顺序（S0003 / S0005 §5）。
//!
//! 纯离线路径：不读写设置、不申请实例锁、不碰 `ModsConfig.xml`——
//! `--config` 只用来读激活列表，写回是 `sort apply` 的事，留给后续期。
//! 输出约定：stdout 每行一个 packageId（加载顺序），警告与 `--time` 走 stderr，
//! 方便 `rimsort sort ... > order.txt` 这类自动化用法。

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;

use clap::{Args, ValueEnum};
use rimsort_core::mods::scan_root;
use rimsort_core::mods::{ListedMod, ModType, ModsConfig, PackageId, ScanOptions};
use rimsort_core::sort::{SortAlgorithm, Sorter};

/// 存在环时的退出码（S0003 §6：CLI 用 4，与锁冲突的 3 区分开）。
const EXIT_CYCLE: u8 = 4;

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum AlgorithmArg {
    /// 依赖优先的分层排序（默认）
    Topological,
    /// RimPy 风格的字母序 + 强制插入
    Alphabetical,
}

impl From<AlgorithmArg> for SortAlgorithm {
    fn from(value: AlgorithmArg) -> Self {
        match value {
            AlgorithmArg::Topological => Self::Topological,
            AlgorithmArg::Alphabetical => Self::Alphabetical,
        }
    }
}

#[derive(Debug, Args)]
pub struct SortArgs {
    /// 要扫描的模组目录，可重复
    #[arg(long = "mods", value_name = "DIR", required = true)]
    mods: Vec<PathBuf>,
    /// `ModsConfig.xml`；给出时只排激活列表里的模组
    #[arg(long, value_name = "FILE")]
    config: Option<PathBuf>,
    /// 排序算法
    #[arg(long, value_enum, default_value_t = AlgorithmArg::Topological)]
    algorithm: AlgorithmArg,
    /// 把耗时打到 stderr（S0005 §5 的基准入口）
    #[arg(long)]
    time: bool,
}

pub fn run(args: SortArgs) -> anyhow::Result<ExitCode> {
    let algorithm: SortAlgorithm = args.algorithm.into();
    let listed = scan(&args.mods)?;

    let mut pid_by_path: BTreeMap<PathBuf, PackageId> = BTreeMap::new();
    let mut path_by_pid: BTreeMap<PackageId, PathBuf> = BTreeMap::new();
    for module in &listed {
        if let Some(about) = module.about.as_ref() {
            // 重复 packageId 的副本由 Sorter 判无效；这里同样只认按路径排序后的第一个。
            path_by_pid
                .entry(about.package_id.clone())
                .or_insert_with(|| module.path.clone());
            pid_by_path
                .entry(module.path.clone())
                .or_insert_with(|| about.package_id.clone());
        }
    }

    let active = match &args.config {
        Some(path) => active_paths(path, &path_by_pid)?,
        // 不传配置时全排：只取去重后的代表路径，重复副本交给 Sorter 判无效。
        None => path_by_pid.values().cloned().collect(),
    };

    let started = Instant::now();
    let result = match Sorter::new(&listed, &active)
        .with_algorithm(algorithm)
        .sort()
    {
        Ok(result) => result,
        // `SortError` 目前只有 Cycle 一种（S0003 §6），有环即整体失败。
        Err(error) => {
            eprintln!("error: {error}");
            return Ok(ExitCode::from(EXIT_CYCLE));
        }
    };
    let elapsed = started.elapsed();

    for path in &result.order {
        if let Some(package_id) = pid_by_path.get(path) {
            println!("{package_id}");
        }
    }

    print_warnings(&result.warnings);
    if args.time {
        eprintln!(
            "sort {} {:.1} ms",
            algorithm.as_str(),
            elapsed.as_secs_f64() * 1000.0
        );
    }

    Ok(ExitCode::SUCCESS)
}

fn scan(dirs: &[PathBuf]) -> anyhow::Result<Vec<ListedMod>> {
    let opts = ScanOptions::default();
    let mut listed = Vec::new();
    for dir in dirs {
        let mut scanned = scan_root(dir, ModType::Local, &opts)?;
        listed.append(&mut scanned);
    }
    Ok(listed)
}

/// 把激活 packageId 映射成扫描结果里的路径；没扫到的逐个提示（不阻断排序）。
fn active_paths(
    config: &std::path::Path,
    path_by_pid: &BTreeMap<PackageId, PathBuf>,
) -> anyhow::Result<BTreeSet<PathBuf>> {
    let config = ModsConfig::from_file(config)?;
    let mut active = BTreeSet::new();
    for entry in config.active_mods() {
        match path_by_pid.get(entry.package_id()) {
            Some(path) => {
                active.insert(path.clone());
            }
            None => eprintln!("warning: 激活列表里的模组未找到：{}", entry.package_id()),
        }
    }
    Ok(active)
}

fn print_warnings(warnings: &rimsort_core::sort::SortWarnings) {
    for dependency in &warnings.missing_dependencies {
        eprintln!(
            "warning: 缺失依赖 {} → {}",
            dependency.owner, dependency.declared
        );
    }
    for invalid in &warnings.invalid_mods {
        eprintln!(
            "warning: 跳过 {}（{:?}）",
            invalid.path.display(),
            invalid.reason
        );
    }
    for path in &warnings.unknown_active_paths {
        eprintln!(
            "warning: 激活列表里的路径不在扫描结果中：{}",
            path.display()
        );
    }
    for (left, right) in &warnings.incompatibilities {
        eprintln!("warning: 不兼容 {left} ↔ {right}");
    }
    if warnings.ignored_inferred_edges > 0 {
        eprintln!(
            "warning: 丢弃 {} 条与显式规则冲突的推断边",
            warnings.ignored_inferred_edges
        );
    }
}
