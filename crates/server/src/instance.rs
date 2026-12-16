//! 启动装配：从 `settings.json` 的 active instance 扫出模组与激活顺序（ADR 0001 P2）。
//!
//! 这一层只做「读设置 → 找目录 → 调 core」的接线，规则都在 core（H5）：
//! 扫描走 `scan_root`，`ModsConfig.xml` 的解析与保真走 `ModsConfig`。
//! 桌面壳与 CLI 共用同一份装配，避免两边各写一遍扫描循环。

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use rimsort_core::settings::SettingsStore;
use rimsort_core::{
    AboutOptions, Instance, ListedMod, ModType, ModsConfig, Paths, ScanOptions, Settings, scan_root,
};
use rimsort_integrations::autodetect::{DetectedPaths, detect};
use serde::Serialize;

use crate::error::ApiError;
use crate::state::InstanceRuntime;

/// `GET /api/instances` 的一项（前端 `InstanceSummary`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InstanceSummary {
    pub name: String,
    pub current: bool,
}

/// `GET /api/instances` / `POST /api/instances/switch` 的响应（前端 `InstanceList`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InstanceList {
    pub current: String,
    pub items: Vec<InstanceSummary>,
}

/// 启动装配的结果。`warnings` 只用于日志：坏了哪一块就跳过哪一块，不阻断启动。
#[derive(Debug, Default)]
pub struct InstanceBootstrap {
    pub mods: Vec<ListedMod>,
    pub active: Vec<PathBuf>,
    pub instance: Option<InstanceRuntime>,
    pub warnings: Vec<String>,
}

/// 读设置、按需自动探测 RimWorld 路径、扫实例目录、按 `ModsConfig.xml` 还原激活顺序。
///
/// 首次启动（或路径字段为空）时按平台探测 RimWorld 目录并写回（只填空，只读模式不写）。
pub fn bootstrap(paths: &Paths) -> InstanceBootstrap {
    bootstrap_with(paths, detect)
}

/// 同 [`bootstrap`]，但探测函数由调用方给：测试注入 `|| None` 或临时目录候选，
/// 避免读到真实机器上的 Steam / RimWorld 目录（H14）。
pub fn bootstrap_with<F>(paths: &Paths, probe: F) -> InstanceBootstrap
where
    F: FnOnce() -> Option<DetectedPaths>,
{
    let mut result = InstanceBootstrap::default();

    let store = SettingsStore::new(paths.clone());
    let mut read_only = false;
    let mut settings = match store.load() {
        Ok(loaded) => {
            if let Some(reason) = &loaded.read_only {
                read_only = true;
                result
                    .warnings
                    .push(format!("设置处于只读模式：{}", reason.reason));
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
    // 只在有空字段时才探测：路径已配齐的启动不碰注册表 / Steam 目录。
    if !read_only
        && has_empty_path_field(&settings)
        && let Some(detected) = probe()
        && fill_empty_fields(&mut settings, &detected)
        && let Err(error) = store.save_with_backup(&settings)
    {
        result
            .warnings
            .push(format!("保存自动探测的路径失败：{error}"));
    }
    let Some(instance) = settings.active_instance().cloned() else {
        result.warnings.push(format!(
            "没有名为 {} 的实例，模组列表为空",
            settings.current_instance
        ));
        return result;
    };

    let scan_options = scan_options_for(&settings);
    let mut boot = bootstrap_instance(paths, &instance, &scan_options);
    boot.warnings.splice(0..0, result.warnings);
    boot
}

/// `settings.json` 的扫描开关 → core `ScanOptions`（ADR 0012 D6 / P0）。
///
/// `prefer_versioned_about_tags` 控制 `modDependenciesByVersion` / `loadAfterByVersion`
/// 等按游戏版本覆盖；`case_insensitive_about_xml_lookup` 控制 About.xml 大小写回退。
/// 其余参数（含 `target_version`）沿用 core 默认值，保证未改设置时行为不变（I2）。
pub fn scan_options_for(settings: &Settings) -> ScanOptions {
    ScanOptions {
        about: AboutOptions {
            prefer_versioned: settings.prefer_versioned_about_tags,
            ..AboutOptions::default()
        },
        case_insensitive_about: settings.case_insensitive_about_xml_lookup,
    }
}

/// 只按当前设置的扫描选项重扫当前实例（不探测路径、不写设置）。
///
/// 返回 `Ok(None)` 表示没有可用的当前实例；`PATCH /api/settings` 改动扫描开关后
/// 用它刷新内存列表。调用方负责保留既有激活顺序（重扫不改变启用成员）。
pub fn rescan_current(paths: &Paths) -> Result<Option<InstanceBootstrap>, String> {
    let store = SettingsStore::new(paths.clone());
    let loaded = store
        .load()
        .map_err(|error| format!("读取设置失败：{error}"))?;
    let mut settings = loaded.settings;
    settings.ensure_instance_defaults(paths.root());
    let Some(instance) = settings.active_instance().cloned() else {
        return Ok(None);
    };
    let scan_options = scan_options_for(&settings);
    Ok(Some(bootstrap_instance(paths, &instance, &scan_options)))
}

/// 按指定实例名装配，不自动探测路径、不写 `settings.json`（CLI `serve --instance`）。
///
/// 名字不存在或设置读取失败返回面向用户的错误；坏目录 / 缺 `ModsConfig.xml` 仍只记警告。
pub fn bootstrap_named(paths: &Paths, name: &str) -> Result<InstanceBootstrap, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("实例名不能为空".to_string());
    }
    let store = SettingsStore::new(paths.clone());
    let loaded = store
        .load()
        .map_err(|error| format!("读取设置失败：{error}"))?;
    let mut settings = loaded.settings;
    settings.ensure_instance_defaults(paths.root());
    let Some(instance) = settings.instances.get(name).cloned() else {
        return Err(format!("没有名为 {name} 的实例"));
    };
    let scan_options = scan_options_for(&settings);
    let mut result = bootstrap_instance(paths, &instance, &scan_options);
    if let Some(read_only) = loaded.read_only {
        result
            .warnings
            .push(format!("设置处于只读模式：{}", read_only.reason));
    }
    Ok(result)
}

/// 列出 `settings.json` 里的全部实例；名字保持文件里的顺序（前端下拉框按此展示）。
pub fn list(paths: &Paths) -> Result<InstanceList, ApiError> {
    let store = SettingsStore::new(paths.clone());
    let loaded = store
        .load()
        .map_err(|error| ApiError::internal(format!("读取设置失败：{error}")))?;
    Ok(list_from_settings(&loaded.settings))
}

fn list_from_settings(settings: &rimsort_core::settings::Settings) -> InstanceList {
    let current = settings.current_instance.clone();
    let items = settings
        .instances
        .keys()
        .map(|name| InstanceSummary {
            name: name.clone(),
            current: name == &current,
        })
        .collect();
    InstanceList { current, items }
}

/// 切换当前实例：写回 `current_instance` / `current_instance_path`（写前备份）后按目标实例
/// 重新扫描模组并还原 `ModsConfig.xml` 激活顺序。只改设置与内存，不写任何模组文件。
///
/// 设置处于只读模式 `409 conflict`；实例不存在 `404 not_found`。
pub fn switch(paths: &Paths, name: &str) -> Result<(InstanceList, InstanceBootstrap), ApiError> {
    let name = name.trim();
    if name.is_empty() {
        return Err(ApiError::invalid_request("实例名不能为空"));
    }
    let store = SettingsStore::new(paths.clone());
    let loaded = store
        .load()
        .map_err(|error| ApiError::internal(format!("读取设置失败：{error}")))?;
    if let Some(read_only) = loaded.read_only {
        return Err(ApiError::conflict(format!(
            "设置处于只读模式：{}",
            read_only.reason
        )));
    }
    let mut settings = loaded.settings;
    settings.ensure_instance_defaults(paths.root());
    let Some(target) = settings.instances.get(name) else {
        return Err(ApiError::not_found(format!("没有名为 {name} 的实例")));
    };
    if settings.current_instance != name {
        let folder = target.resolved_folder(paths.root());
        settings.current_instance = name.to_string();
        settings.current_instance_path = folder.display().to_string();
        store
            .save_with_backup(&settings)
            .map_err(|error| ApiError::internal(format!("保存设置失败：{error}")))?;
    }
    let scan_options = scan_options_for(&settings);
    let instance = settings
        .instances
        .get(name)
        .ok_or_else(|| ApiError::not_found(format!("没有名为 {name} 的实例")))?;
    let boot = bootstrap_instance(paths, instance, &scan_options);
    Ok((list_from_settings(&settings), boot))
}

/// 读一个实例的目录与 `ModsConfig.xml`；规则与 [`bootstrap_with`] 完全一致。
fn bootstrap_instance(
    paths: &Paths,
    instance: &Instance,
    scan_options: &ScanOptions,
) -> InstanceBootstrap {
    let mut result = InstanceBootstrap::default();
    let local = optional_dir(&instance.local_folder);
    let workshop = optional_dir(&instance.workshop_folder);
    let game = optional_dir(&instance.game_folder);
    // 内置本体 / DLC 在 `<game_folder>/Data`，来源固定为 Ludeon；目录不存在时静默跳过。
    let game_data = game
        .as_deref()
        .map(|dir| dir.join("Data"))
        .filter(|dir| dir.is_dir());
    result.mods = scan_instance_dirs(
        game_data.as_deref(),
        local.as_deref(),
        workshop.as_deref(),
        scan_options,
        &mut result.warnings,
    );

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
        game_folder: game,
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

/// 当前实例是否还有空的路径字段（空字段才值得去探测）。
fn has_empty_path_field(settings: &rimsort_core::settings::Settings) -> bool {
    settings
        .instances
        .get(&settings.current_instance)
        .is_some_and(|instance| {
            [
                &instance.game_folder,
                &instance.config_folder,
                &instance.local_folder,
                &instance.workshop_folder,
            ]
            .iter()
            .any(|value| value.trim().is_empty())
        })
}

/// 把探测结果填进当前实例的空字段，返回是否改动了设置。
fn fill_empty_fields(
    settings: &mut rimsort_core::settings::Settings,
    detected: &DetectedPaths,
) -> bool {
    let name = settings.current_instance.clone();
    let Some(instance) = settings.instances.get_mut(&name) else {
        return false;
    };
    fill_from_detected(instance, detected)
}

/// 把探测结果填进实例的空字段；只填空，不覆盖已有值。
/// 与 Python 版一致：填入创意工坊目录时顺手打开 Steam 客户端集成与 `steam://` 启动。
fn fill_from_detected(instance: &mut Instance, detected: &DetectedPaths) -> bool {
    let mut changed = false;
    let fill = |slot: &mut String, candidate: &Path| {
        if slot.trim().is_empty() && candidate.is_dir() {
            *slot = candidate.display().to_string();
            true
        } else {
            false
        }
    };
    changed |= fill(&mut instance.game_folder, &detected.game_folder);
    changed |= fill(&mut instance.config_folder, &detected.config_folder);
    changed |= fill(&mut instance.local_folder, &detected.local_folder);
    if fill(&mut instance.workshop_folder, &detected.workshop_folder) {
        changed = true;
        instance.steam_client_integration = true;
        instance.launch_via_steam_protocol = true;
    }
    changed
}

/// 扫三个根目录并按 `path_hash` 去重；坏目录记警告后跳过。
///
/// 顺序决定同一 packageId 多份副本的优先级（S0002 §5）：
/// 官方 Data（`Ludeon`）→ 本地 → 创意工坊。
fn scan_instance_dirs(
    game_data: Option<&Path>,
    local: Option<&Path>,
    workshop: Option<&Path>,
    scan_options: &ScanOptions,
    warnings: &mut Vec<String>,
) -> Vec<ListedMod> {
    let mut mods = Vec::new();
    for (dir, kind) in [
        (game_data, ModType::Ludeon),
        (local, ModType::Local),
        (workshop, ModType::SteamWorkshop),
    ] {
        let Some(dir) = dir else { continue };
        match scan_root(dir, kind, scan_options) {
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
/// packageId 按不区分大小写匹配（与游戏及 `PackageId` 口径一致）。
pub fn active_order_from_config(config: &ModsConfig, mods: &[ListedMod]) -> Vec<PathBuf> {
    let mut by_package: HashMap<&str, &Path> = HashMap::new();
    for item in mods {
        if let Some(id) = item.package_id() {
            // 同一个 packageId 装了两份时保留先扫到的那个（官方优先于本地，本地优先于创意工坊）。
            by_package.entry(id.key()).or_insert(item.path.as_path());
        }
    }

    let mut seen = BTreeSet::new();
    config
        .active_mods()
        .iter()
        .filter_map(|entry| by_package.get(entry.package_id().key()).copied())
        .filter(|path| seen.insert(path.to_path_buf()))
        .map(Path::to_path_buf)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rimsort_core::check::{DependencyIssueKind, check};
    use rimsort_core::settings::{Settings, SettingsStore};
    use rimsort_core::sort::SortOptions;
    use rimsort_core::{AboutXml, Instance, ModsConfig, PackageId, Rules};
    use std::collections::BTreeMap;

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

    #[test]
    fn active_order_matches_package_ids_case_insensitively() {
        let mods = vec![
            listed("C:/game/Data/Anomaly", "Ludeon.RimWorld.Anomaly"),
            listed("C:/mods/a", "Bob.Workbench"),
        ];
        let mut config = ModsConfig::new("1.6.0");
        config.set_active_mods(["ludeon.rimworld.anomaly", "bob.workbench"]);

        let order = active_order_from_config(&config, &mods);
        assert_eq!(
            order,
            vec![
                PathBuf::from("C:/game/Data/Anomaly"),
                PathBuf::from("C:/mods/a")
            ],
            "ModsConfig 与 About.xml 的大小写差异不应把已加载 DLC 当作未加载"
        );
    }

    #[test]
    fn bootstrap_scans_builtin_dlc_and_check_recognizes_loaded_dlc() {
        let root = scratch("dlc");
        let paths = Paths::from_root(root.clone());
        paths.ensure_layout().unwrap();

        let game = root.join("game");
        let data = game.join("Data");
        let local = game.join("Mods");
        let config_dir = root.join("config");
        for dir in [
            data.join("Core").join("About"),
            data.join("Anomaly").join("About"),
            local.join("Monolith").join("About"),
            config_dir.clone(),
            root.join("instances"),
        ] {
            std::fs::create_dir_all(&dir).unwrap();
        }
        std::fs::write(
            data.join("Core").join("About").join("About.xml"),
            "<ModMetaData><packageId>Ludeon.RimWorld</packageId></ModMetaData>",
        )
        .unwrap();
        std::fs::write(
            data.join("Anomaly").join("About").join("About.xml"),
            "<ModMetaData><packageId>Ludeon.RimWorld.Anomaly</packageId></ModMetaData>",
        )
        .unwrap();
        std::fs::write(
            local.join("Monolith").join("About").join("About.xml"),
            r#"<ModMetaData>
                 <packageId>Test.Monolith</packageId>
                 <name>Move Your Monolith</name>
                 <modDependencies>
                   <li><packageId>ludeon.rimworld.anomaly</packageId><displayName>Anomaly</displayName></li>
                 </modDependencies>
               </ModMetaData>"#,
        )
        .unwrap();
        let mut mods_config = ModsConfig::new("1.6.0");
        // 故意用小写写 ModsConfig，验证与 About.xml 的大小写差异不影响激活映射。
        mods_config.set_active_mods([
            "ludeon.rimworld",
            "ludeon.rimworld.anomaly",
            "Test.Monolith",
        ]);
        mods_config
            .write_to(&config_dir.join("ModsConfig.xml"))
            .unwrap();

        let store = SettingsStore::new(paths.clone());
        let mut settings: Settings = store.load().unwrap().settings;
        let mut instance = Instance::new("Default", &root);
        instance.game_folder = game.display().to_string();
        instance.local_folder = local.display().to_string();
        instance.config_folder = config_dir.display().to_string();
        settings.instances.insert("Default".to_owned(), instance);
        store.save(&settings).unwrap();

        let boot = bootstrap_with(&paths, || None);
        assert_eq!(boot.mods.len(), 3, "Data 下的本体与 DLC 应一并扫描");
        let anomaly = boot
            .mods
            .iter()
            .find(|item| item.path.ends_with("Anomaly"))
            .expect("应扫描到 Anomaly");
        assert_eq!(anomaly.mod_type, ModType::Ludeon);
        assert_eq!(anomaly.name(), "RimWorld - Anomaly");
        let core = boot
            .mods
            .iter()
            .find(|item| item.path.ends_with("Core"))
            .expect("应扫描到 Core");
        assert_eq!(core.mod_type, ModType::Ludeon);
        assert_eq!(core.name(), "RimWorld");
        assert_eq!(
            boot.mods[0].mod_type,
            ModType::Ludeon,
            "官方内容排在扫描结果最前"
        );
        assert_eq!(
            boot.active,
            vec![
                data.join("Core"),
                data.join("Anomaly"),
                local.join("Monolith"),
            ],
            "ModsConfig 顺序映射到路径，DLC 也进入活动列表"
        );

        let rules: BTreeMap<PackageId, rimsort_core::sort::ExternalRule> = BTreeMap::new();
        let report = check(
            &boot.mods,
            &boot.active,
            SortOptions::default(),
            &rules,
            &rules,
        );
        assert!(
            report.missing_dependencies.is_empty(),
            "DLC 已加载时不应再提示依赖缺失：{:?}",
            report.missing_dependencies
        );

        let anomaly_path = data.join("Anomaly");
        let active_without_dlc: Vec<PathBuf> = boot
            .active
            .iter()
            .filter(|path| path.as_path() != anomaly_path.as_path())
            .cloned()
            .collect();
        let report = check(
            &boot.mods,
            &active_without_dlc,
            SortOptions::default(),
            &rules,
            &rules,
        );
        assert_eq!(
            report.missing_dependencies.len(),
            1,
            "不载入 DLC 后依赖方应提示未启用：{:?}",
            report.missing_dependencies
        );
        let issue = &report.missing_dependencies[0];
        assert_eq!(issue.owner.as_str(), "Test.Monolith");
        assert_eq!(issue.declared.as_str(), "ludeon.rimworld.anomaly");
        assert_eq!(issue.kind, DependencyIssueKind::NotActive);
        assert_eq!(
            issue.resolved.as_ref().map(PackageId::as_str),
            Some("Ludeon.RimWorld.Anomaly")
        );
        assert_eq!(issue.resolved_path.as_deref(), Some(anomaly_path.as_path()));
        std::fs::remove_dir_all(&root).ok();
    }

    fn scratch(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or_default();
        std::env::temp_dir().join(format!(
            "rimsort-autodetect-{tag}-{}-{nanos}",
            std::process::id()
        ))
    }

    fn detected_under(root: &Path, game: &str) -> DetectedPaths {
        let game_folder = root.join(game);
        DetectedPaths {
            steam_root: Some(root.join("steam")),
            local_folder: game_folder.join("Mods"),
            config_folder: root.join("config"),
            workshop_folder: root.join("workshop"),
            game_folder,
        }
    }

    #[test]
    fn bootstrap_named_loads_requested_instance_without_changing_settings() {
        let root = scratch("named");
        let paths = Paths::from_root(root.clone());
        paths.ensure_layout().unwrap();
        let store = SettingsStore::new(paths.clone());
        let mut settings: Settings = store.load().unwrap().settings;

        let config = root.join("config-second");
        let local = root.join("mods-second");
        let about_dir = local.join("A.Test").join("About");
        std::fs::create_dir_all(&about_dir).unwrap();
        std::fs::create_dir_all(&config).unwrap();
        std::fs::write(
            about_dir.join("About.xml"),
            "<ModMetaData><packageId>A.Test</packageId><name>A Test</name></ModMetaData>",
        )
        .unwrap();
        let mut mods_config = ModsConfig::new("1.6.0");
        mods_config.set_active_mods(["A.Test"]);
        mods_config
            .write_to(&config.join("ModsConfig.xml"))
            .unwrap();

        let mut second = Instance::new("Second", &root);
        second.config_folder = config.display().to_string();
        second.local_folder = local.display().to_string();
        settings.instances.insert("Second".to_owned(), second);
        store.save(&settings).unwrap();

        let boot = bootstrap_named(&paths, "Second").unwrap();
        assert_eq!(
            boot.instance.as_ref().map(|item| item.name.as_str()),
            Some("Second")
        );
        assert_eq!(boot.mods.len(), 1);
        assert_eq!(
            boot.mods[0].package_id().map(|id| id.as_str()),
            Some("A.Test")
        );
        assert_eq!(boot.active, vec![boot.mods[0].path.clone()]);

        let reloaded = store.load().unwrap().settings;
        assert_eq!(
            reloaded.current_instance, "Default",
            "--instance 只影响本次运行，不改写 current_instance"
        );
        let error = bootstrap_named(&paths, "Missing").unwrap_err();
        assert!(error.contains("Missing"), "错误应带实例名：{error}");
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn fill_from_detected_only_touches_empty_fields_with_existing_dirs() {
        let root = scratch("fill");
        let detected = detected_under(&root, "game");
        std::fs::create_dir_all(&detected.game_folder).unwrap();
        std::fs::create_dir_all(&detected.workshop_folder).unwrap();
        // config 目录不存在：即使字段为空也不填。

        let mut instance = Instance::default();
        instance.game_folder = "D:/Already/Set".to_owned();
        let changed = fill_from_detected(&mut instance, &detected);
        assert!(changed);
        assert_eq!(instance.game_folder, "D:/Already/Set", "已有值不覆盖");
        assert_eq!(instance.config_folder, "", "目录不存在不填");
        assert!(instance.local_folder.is_empty(), "Mods 子目录不存在不填");
        assert_eq!(
            instance.workshop_folder,
            detected.workshop_folder.display().to_string()
        );
        assert!(instance.steam_client_integration);
        assert!(instance.launch_via_steam_protocol);

        // 第二次调用没有空字段可填，返回 false。
        assert!(!fill_from_detected(&mut instance, &detected));
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn scan_options_for_maps_settings_switches() {
        let mut settings = Settings::default();
        settings.prefer_versioned_about_tags = false;
        settings.case_insensitive_about_xml_lookup = true;
        let options = scan_options_for(&settings);
        assert!(!options.about.prefer_versioned);
        assert!(options.case_insensitive_about);
        assert_eq!(
            options.about.target_version,
            AboutOptions::default().target_version,
            "未暴露的设置沿用 core 默认值（I2）"
        );

        settings.prefer_versioned_about_tags = true;
        settings.case_insensitive_about_xml_lookup = false;
        let options = scan_options_for(&settings);
        assert!(options.about.prefer_versioned);
        assert!(!options.case_insensitive_about);
    }
}
