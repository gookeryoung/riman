//! 启动装配：从 `settings.json` 的 active instance 扫出模组与激活顺序（ADR 0001 P2）。
//!
//! 这一层只做「读设置 → 找目录 → 调 core」的接线，规则都在 core（H5）：
//! 扫描走 `scan_root`，`ModsConfig.xml` 的解析与保真走 `ModsConfig`。
//! 桌面壳与 CLI 共用同一份装配，避免两边各写一遍扫描循环。

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use rimsort_core::settings::SettingsStore;
use rimsort_core::{ListedMod, ModType, ModsConfig, Paths, ScanOptions, scan_root};

use crate::state::InstanceRuntime;

/// 启动装配的结果。`warnings` 只用于日志：坏了哪一块就跳过哪一块，不阻断启动。
#[derive(Debug, Default)]
pub struct InstanceBootstrap {
    pub mods: Vec<ListedMod>,
    pub active: Vec<PathBuf>,
    pub instance: Option<InstanceRuntime>,
    pub warnings: Vec<String>,
}

/// 读设置、扫实例目录、按 `ModsConfig.xml` 还原激活顺序。
pub fn bootstrap(paths: &Paths) -> InstanceBootstrap {
    let mut result = InstanceBootstrap::default();

    let store = SettingsStore::new(paths.clone());
    let mut settings = match store.load() {
        Ok(loaded) => {
            if let Some(read_only) = &loaded.read_only {
                result
                    .warnings
                    .push(format!("设置处于只读模式：{}", read_only.reason));
            }
            loaded.settings
        }
        Err(error) => {
            result
                .warnings
                .push(format!("读取设置失败，按空实例启动：{error}"));
            return result;
        }
    };

    // 老配置里实例的空字段要先用数据根补齐，否则找不到 `config_folder`（I3：只填空）。
    settings.ensure_instance_defaults(paths.root());
    let Some(instance) = settings.active_instance() else {
        result.warnings.push(format!(
            "没有名为 {} 的实例，模组列表为空",
            settings.current_instance
        ));
        return result;
    };

    let local = optional_dir(&instance.local_folder);
    let workshop = optional_dir(&instance.workshop_folder);
    result.mods = scan_instance_dirs(local.as_deref(), workshop.as_deref(), &mut result.warnings);

    let config_folder = if instance.config_folder.trim().is_empty() {
        instance.resolved_folder(paths.root())
    } else {
        PathBuf::from(instance.config_folder.trim())
    };
    let mods_config = config_folder.join("ModsConfig.xml");

    result.active = match ModsConfig::from_file(&mods_config) {
        Ok(config) => active_order_from_config(&config, &result.mods),
        Err(error) => {
            result.warnings.push(format!(
                "读取 {} 失败，激活列表按全部有效模组：{error}",
                mods_config.display()
            ));
            Vec::new()
        }
    };

    result.instance = Some(InstanceRuntime {
        name: instance.name.clone(),
        config_folder,
        mods_config,
        local_folder: local,
        workshop_folder: workshop,
    });
    result
}

fn optional_dir(value: &str) -> Option<PathBuf> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return None;
    }
    let path = PathBuf::from(trimmed);
    path.is_dir().then_some(path)
}

/// 扫两个根目录并按 `path_hash` 去重；坏目录记警告后跳过。
fn scan_instance_dirs(
    local: Option<&Path>,
    workshop: Option<&Path>,
    warnings: &mut Vec<String>,
) -> Vec<ListedMod> {
    let mut mods = Vec::new();
    for (dir, kind) in [(local, ModType::Local), (workshop, ModType::SteamWorkshop)] {
        let Some(dir) = dir else { continue };
        match scan_root(dir, kind, &ScanOptions::default()) {
            Ok(mut scanned) => mods.append(&mut scanned),
            Err(error) => warnings.push(format!("扫描 {} 失败：{error}", dir.display())),
        }
    }
    let mut seen = BTreeSet::new();
    mods.retain(|item| seen.insert(item.path_hash.clone()));
    mods
}

/// 把 `ModsConfig.xml` 的启用顺序映射回本地路径。
///
/// 配置里常见「装了但已删除」的 packageId：直接跳过，不报错——它本来就不在扫描结果里。
pub fn active_order_from_config(config: &ModsConfig, mods: &[ListedMod]) -> Vec<PathBuf> {
    let mut by_package: HashMap<&str, &Path> = HashMap::new();
    for item in mods {
        if let Some(id) = item.package_id() {
            // 同一个 packageId 装了两份时保留先扫到的那个（本地优先于创意工坊）。
            by_package.entry(id.as_str()).or_insert(item.path.as_path());
        }
    }

    let mut seen = BTreeSet::new();
    config
        .active_mods()
        .iter()
        .filter_map(|entry| by_package.get(entry.package_id().as_str()).copied())
        .filter(|path| seen.insert(path.to_path_buf()))
        .map(Path::to_path_buf)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rimsort_core::{AboutXml, PackageId, Rules};

    fn listed(dir: &str, package_id: &str) -> ListedMod {
        let about = AboutXml {
            package_id: PackageId::new(package_id),
            name: package_id.to_string(),
            authors: Vec::new(),
            mod_version: None,
            supported_versions: Vec::new(),
            url: None,
            description: None,
            mod_icon_path: None,
            rules: Rules::default(),
        };
        ListedMod {
            path: PathBuf::from(dir),
            path_hash: dir.to_string(),
            mod_type: ModType::Local,
            published_file_id: None,
            about: Some(about),
            valid: true,
            invalid_reason: None,
        }
    }

    #[test]
    fn active_order_follows_mods_config_and_skips_missing() {
        let mods = vec![
            listed("C:/mods/a", "Bob.Workbench"),
            listed("C:/mods/b", "Carol.Versioned"),
        ];
        let mut config = ModsConfig::new("1.6.0");
        config.set_active_mods(["Carol.Versioned", "Bob.Workbench", "Gone.Missing"]);

        let order = active_order_from_config(&config, &mods);
        assert_eq!(
            order,
            vec![PathBuf::from("C:/mods/b"), PathBuf::from("C:/mods/a")]
        );
    }

    #[test]
    fn active_order_keeps_first_duplicate_package_id() {
        let mods = vec![
            listed("C:/mods/first", "Bob.Workbench"),
            listed("C:/mods/second", "Bob.Workbench"),
        ];
        let mut config = ModsConfig::new("1.6.0");
        config.set_active_mods(["Bob.Workbench", "Bob.Workbench"]);

        let order = active_order_from_config(&config, &mods);
        assert_eq!(order.len(), 1);
        assert_eq!(order[0], PathBuf::from("C:/mods/first"));
    }
}
