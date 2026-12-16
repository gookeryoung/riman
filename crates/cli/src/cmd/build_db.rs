//! `rimsort build-db`：从 Steam WebAPI 构建 Workshop 元数据库（ADR 0001 P3 / ADR 0004 / ADR 0005）。
//!
//! 流程对齐 Python 版 `app/cli/build_db.py`：`QueryFiles` 分页发现 → 骨架 →
//! `GetDetails` 分批 → 缺失子项补拉与重放 → 可选 Steamworks DLC 依赖 → 写库。
//! 默认整份覆盖输出文件；`--update` 走 `update_steam_db` 的流式合并，保留旧库的本地字段。

use std::env;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::Args;
use rimsort_core::Paths;
use rimsort_core::db::{DbKind, MergeOptions, db_path, save_steam_db, update_steam_db};
use rimsort_core::settings::SettingsStore;
use rimsort_server::db_build::{SteamBuildConfig, build_steam_db};

#[derive(Debug, Args)]
pub struct BuildDbArgs {
    /// Steam WebAPI key（32 位）；缺省依次回退 RIMSORT_STEAM_API_KEY、settings.json 的 steam_apikey
    #[arg(long = "api-key", value_name = "KEY")]
    api_key: Option<String>,
    /// 输出文件路径；缺省为 <数据根>/dbs/steamDB.json
    #[arg(long, value_name = "FILE")]
    output: Option<PathBuf>,
    /// 数据根目录；不传时按 RIMSORT_HOME > RIMSORT_DEV > 平台目录解析
    #[arg(long, value_name = "DIR")]
    data_dir: Option<PathBuf>,
    /// 只构建发现列表里的前 N 个条目
    #[arg(long, value_name = "N")]
    limit: Option<usize>,
    /// 合并更新已有数据库（保留本地补充字段）；默认整份覆盖
    #[arg(long, conflicts_with = "overwrite")]
    update: bool,
    /// 整份覆盖输出文件（默认）
    #[arg(long, conflicts_with = "update")]
    overwrite: bool,
    /// 查询 DLC 依赖（默认开启）
    #[arg(long = "dlc-data", conflicts_with = "no_dlc_data")]
    dlc_data: bool,
    /// 不查询 DLC 依赖
    #[arg(long = "no-dlc-data", conflicts_with = "dlc_data")]
    no_dlc_data: bool,
    /// Steam WebAPI 根地址（测试 / 代理用；默认官方地址）
    #[arg(long = "api-base", value_name = "URL")]
    api_base: Option<String>,
    /// 不打印进度，只显示最终结果与错误
    #[arg(long)]
    quiet: bool,
}

impl BuildDbArgs {
    /// 显式 `--data-dir` 时不做默认根的迁移门禁（ADR 0014 状态表 `explicit`）。
    pub(crate) fn explicit_data_dir(&self) -> bool {
        self.data_dir.is_some()
    }
}

pub async fn run(args: BuildDbArgs) -> anyhow::Result<ExitCode> {
    let paths = match args.data_dir.clone() {
        Some(dir) => Paths::from_root(dir),
        None => Paths::resolve()?,
    };
    let output = match args.output.clone() {
        Some(path) => path,
        None => {
            paths.ensure_layout()?;
            db_path(&paths.dbs_dir(), DbKind::Steam)
        }
    };
    if let Some(parent) = output.parent()
        && !parent.as_os_str().is_empty()
        && !parent.is_dir()
    {
        anyhow::bail!("输出目录不存在：{}", parent.display());
    }
    if args.update && !output.is_file() {
        anyhow::bail!(
            "无法更新不存在的数据库：{}（去掉 --update 或改用 --overwrite 新建）",
            output.display()
        );
    }
    if args.limit == Some(0) {
        anyhow::bail!("--limit 必须大于 0");
    }

    let api_key = resolve_api_key(args.api_key.clone(), &paths)?;
    let include_dlc_deps = args.dlc_data || !args.no_dlc_data;
    let mut config = SteamBuildConfig::new(api_key);
    if let Some(base) = args.api_base.clone() {
        config.base_url = base;
    }
    config.limit = args.limit;
    config.include_dlc_deps = include_dlc_deps;

    let quiet = args.quiet;
    let report = build_steam_db(config, move |progress| {
        if !quiet {
            eprintln!("[{:>3}%] {}", progress.percent, progress.message);
        }
    })
    .await
    .map_err(|message| anyhow::anyhow!(message))?;

    if !quiet {
        for warning in &report.warnings {
            eprintln!("警告：{warning}");
        }
    }

    let discovered = report.discovered;
    let selected = report.selected;
    let detail_count = report.detail_count;
    let db = report.db;
    let target = output.clone();
    let update = args.update;
    let summary = tokio::task::spawn_blocking(move || -> anyhow::Result<String> {
        if update {
            let outcome = update_steam_db(&target, &db, &MergeOptions::default())?;
            Ok(format!(
                "Steam 库已更新：{} 条（新增 {}，更新 {}）",
                outcome.entries, outcome.added, outcome.updated
            ))
        } else {
            let entries = db.len();
            save_steam_db(&target, &db)?;
            Ok(format!("Steam 库已写入：{entries} 条"))
        }
    })
    .await??;

    println!(
        "{summary}（发现 {discovered} 条，选取 {selected} 条，详情 {detail_count} 条）→ {}",
        output.display()
    );
    Ok(ExitCode::SUCCESS)
}

/// API key 优先级：`--api-key` > `RIMSORT_STEAM_API_KEY` > `settings.json` 的 `steam_apikey`。
///
/// 只在 settings.json 已存在时读取，避免一个纯命令行构建在干净目录里顺手创建设置文件。
fn resolve_api_key(cli_key: Option<String>, paths: &Paths) -> anyhow::Result<String> {
    if let Some(key) = cli_key {
        let key = key.trim().to_string();
        if !key.is_empty() {
            return Ok(key);
        }
    }
    if let Ok(key) = env::var("RIMSORT_STEAM_API_KEY") {
        let key = key.trim().to_string();
        if !key.is_empty() {
            return Ok(key);
        }
    }
    if paths.settings_file().is_file() {
        let loaded = SettingsStore::new(paths.clone())
            .load()
            .map_err(|error| anyhow::anyhow!("读取设置失败（无法回退 steam_apikey）：{error}"))?;
        let key = loaded.settings.steam_apikey.trim().to_string();
        if !key.is_empty() {
            return Ok(key);
        }
    }
    anyhow::bail!(
        "缺少 Steam WebAPI key。请用以下任一方式提供：\n  1. --api-key <KEY>\n  2. 环境变量 RIMSORT_STEAM_API_KEY\n  3. 在 settings.json 里配置 steam_apikey"
    )
}
