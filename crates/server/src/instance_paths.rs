//! 当前实例的路径字段：`GET /api/instance`、`PATCH /api/instance`、`POST /api/instance/autodetect`。
//!
//! 与 `PATCH /api/settings` 分开（ADR 0008 交接）：实例路径有独立的校验规则
//! （游戏目录要含 RimWorld 可执行文件、配置目录要含 `ModsConfig.xml`、本地模组目录
//! 必须是 `<game_folder>/Mods`），保存后还要重新扫描模组。校验口径对照 Python 版
//! `app/controllers/settings_controller.py::_validate_*_location` 与
//! `app/utils/generic.py::get_executable_path`。

use std::path::Path;

use rimsort_core::settings::Settings;
use rimsort_core::{Instance, Paths, SettingsStore, has_rimworld_executable};
use serde::Serialize;
use serde_json::Value;

use crate::error::ApiError;

/// 前端 `InstancePaths`（`apps/desktop/src/lib/types.ts`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InstancePaths {
    pub name: String,
    pub game_folder: String,
    pub config_folder: String,
    pub local_folder: String,
    pub workshop_folder: String,
}

impl InstancePaths {
    pub fn from_instance(instance: &Instance) -> Self {
        Self {
            name: instance.name.clone(),
            game_folder: instance.game_folder.clone(),
            config_folder: instance.config_folder.clone(),
            local_folder: instance.local_folder.clone(),
            workshop_folder: instance.workshop_folder.clone(),
        }
    }
}

/// 自动探测候选：只给出真实存在的目录，`None` 表示没探测到（或该目录不存在）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct DetectedSuggestions {
    pub game_folder: Option<String>,
    pub config_folder: Option<String>,
    pub local_folder: Option<String>,
    pub workshop_folder: Option<String>,
}

/// 通过校验的 `PATCH /api/instance` 请求；只含 4 个路径字段，值已去首尾空白。
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct InstancePathsPatch {
    pub game_folder: Option<String>,
    pub config_folder: Option<String>,
    pub local_folder: Option<String>,
    pub workshop_folder: Option<String>,
}

impl InstancePathsPatch {
    /// 逐键校验：未知键、非字符串都报 `Err(面向用户的原因)`。
    pub fn parse(value: &Value) -> Result<Self, String> {
        let Some(map) = value.as_object() else {
            return Err("请求体必须是 JSON 对象".to_string());
        };
        let mut patch = Self::default();
        for (key, value) in map {
            let Some(raw) = value.as_str() else {
                return Err(format!("{key} 必须是字符串"));
            };
            let slot = match key.as_str() {
                "game_folder" => &mut patch.game_folder,
                "config_folder" => &mut patch.config_folder,
                "local_folder" => &mut patch.local_folder,
                "workshop_folder" => &mut patch.workshop_folder,
                other => return Err(format!("未知的实例字段：{other}")),
            };
            *slot = Some(raw.trim().to_string());
        }
        Ok(patch)
    }

    /// 把补丁叠到实例上，返回是否有字段真的变了。
    pub fn apply_to(&self, instance: &mut Instance) -> bool {
        let mut changed = false;
        let fields: [(&Option<String>, &mut String); 4] = [
            (&self.game_folder, &mut instance.game_folder),
            (&self.config_folder, &mut instance.config_folder),
            (&self.local_folder, &mut instance.local_folder),
            (&self.workshop_folder, &mut instance.workshop_folder),
        ];
        for (next, slot) in fields {
            if let Some(next) = next
                && slot.as_str() != next.as_str()
            {
                *slot = next.clone();
                changed = true;
            }
        }
        changed
    }
}

fn trimmed(value: &str) -> &str {
    value.trim()
}

/// 校验实例的 4 个路径字段（对照 Python 版设置页「确定」时的校验）。
///
/// - 非空路径必须是绝对路径；
/// - `game_folder` 必须含当前平台的 RimWorld 可执行文件；
/// - `config_folder` 必须含 `ModsConfig.xml`；
/// - `local_folder` 必须是已存在的 `<game_folder>/Mods`；
/// - `workshop_folder` 与 Python 版一致不做存在性校验（创意工坊可能还没下载过东西）。
pub fn validate(instance: &Instance) -> Result<(), String> {
    let game = trimmed(&instance.game_folder);
    let config = trimmed(&instance.config_folder);
    let local = trimmed(&instance.local_folder);
    let workshop = trimmed(&instance.workshop_folder);

    for (label, raw) in [
        ("游戏目录", game),
        ("配置目录", config),
        ("本地模组目录", local),
        ("创意工坊目录", workshop),
    ] {
        if !raw.is_empty() && !Path::new(raw).is_absolute() {
            return Err(format!("{label}必须是绝对路径：{raw}"));
        }
    }

    if !game.is_empty() && !has_rimworld_executable(Path::new(game)) {
        return Err(
            "游戏目录里没有找到 RimWorld 可执行文件（Windows：RimWorldWin64.exe / RimWorldWin.exe）"
                .to_string(),
        );
    }

    if !config.is_empty() && !Path::new(config).join("ModsConfig.xml").is_file() {
        return Err(format!(
            "配置目录里没有找到 ModsConfig.xml：{config}（先启动一次游戏生成配置）"
        ));
    }

    if !local.is_empty() {
        let local_path = Path::new(local);
        let expected = (!game.is_empty()).then(|| Path::new(game).join("Mods"));
        let matches = expected
            .as_deref()
            .is_some_and(|expected| same_path(local_path, expected));
        if !local_path.is_dir() || !matches {
            return Err("本地模组目录必须是游戏目录下的 Mods 子目录，且目录存在".to_string());
        }
    }
    Ok(())
}

/// 路径等价比较：去掉结尾分隔符，Windows 下不区分大小写。
pub(crate) fn same_path(left: &Path, right: &Path) -> bool {
    let normalize = |path: &Path| {
        path.to_string_lossy()
            .trim_end_matches(['\\', '/'])
            .to_string()
    };
    let left = normalize(left);
    let right = normalize(right);
    if cfg!(windows) {
        left.eq_ignore_ascii_case(&right)
    } else {
        left == right
    }
}

pub(crate) fn current_instance(settings: &Settings) -> Result<&Instance, ApiError> {
    settings
        .instances
        .get(&settings.current_instance)
        .ok_or_else(|| {
            ApiError::not_found(format!("没有名为 {} 的实例", settings.current_instance))
        })
}

/// 读当前实例的路径（`GET /api/instance`）。
pub fn read(paths: &Paths) -> Result<InstancePaths, ApiError> {
    let store = SettingsStore::new(paths.clone());
    let loaded = store
        .load()
        .map_err(|err| ApiError::internal(format!("读取设置失败：{err}")))?;
    Ok(InstancePaths::from_instance(current_instance(
        &loaded.settings,
    )?))
}

/// 校验并落盘（写前备份）。返回落盘后的实例路径；没有任何字段变化时不写盘。
pub fn persist(paths: &Paths, patch: &InstancePathsPatch) -> Result<InstancePaths, ApiError> {
    let store = SettingsStore::new(paths.clone());
    let loaded = store
        .load()
        .map_err(|err| ApiError::internal(format!("读取设置失败：{err}")))?;
    if let Some(read_only) = loaded.read_only {
        return Err(ApiError::conflict(format!(
            "设置处于只读模式：{}",
            read_only.reason
        )));
    }
    let mut settings = loaded.settings;
    settings.ensure_instance_defaults(paths.root());
    let name = settings.current_instance.clone();
    let Some(instance) = settings.instances.get_mut(&name) else {
        return Err(ApiError::not_found(format!("没有名为 {name} 的实例")));
    };
    let changed = patch.apply_to(instance);
    validate(instance).map_err(ApiError::invalid_request)?;
    let snapshot = InstancePaths::from_instance(instance);
    if changed {
        store
            .save_with_backup(&settings)
            .map_err(|err| ApiError::internal(format!("保存设置失败：{err}")))?;
    }
    Ok(snapshot)
}

/// 按当前平台探测候选路径；只保留真实存在的目录。
pub fn detect_suggestions() -> DetectedSuggestions {
    let Some(detected) = rimsort_integrations::autodetect::detect() else {
        return DetectedSuggestions::default();
    };
    let existing = |path: &Path| {
        path.is_dir()
            .then(|| path.display().to_string())
            .filter(|text| !text.is_empty())
    };
    DetectedSuggestions {
        game_folder: existing(&detected.game_folder),
        config_folder: existing(&detected.config_folder),
        local_folder: existing(&detected.local_folder),
        workshop_folder: existing(&detected.workshop_folder),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parse_rejects_unknown_keys_and_non_strings() {
        assert!(InstancePathsPatch::parse(&json!({ "nope": "x" })).is_err());
        assert!(InstancePathsPatch::parse(&json!({ "name": "Other" })).is_err());
        assert!(InstancePathsPatch::parse(&json!({ "game_folder": 42 })).is_err());
        assert!(InstancePathsPatch::parse(&json!(["game_folder"])).is_err());
        let patch = InstancePathsPatch::parse(&json!({ "game_folder": "  C:/Game  " })).unwrap();
        assert_eq!(patch.game_folder.as_deref(), Some("C:/Game"));
        assert_eq!(patch.config_folder, None);
    }

    #[test]
    fn apply_to_only_reports_real_changes() {
        let mut instance = Instance::default();
        let patch = InstancePathsPatch::parse(&json!({ "game_folder": "C:/Game" })).unwrap();
        assert!(patch.apply_to(&mut instance));
        assert!(!patch.apply_to(&mut instance));
        assert_eq!(instance.game_folder, "C:/Game");
    }

    #[test]
    fn validate_rejects_relative_paths() {
        let mut instance = Instance::default();
        instance.game_folder = "relative/game".to_string();
        let error = validate(&instance).unwrap_err();
        assert!(error.contains("绝对路径"), "{error}");
    }

    #[test]
    fn validate_accepts_empty_and_rejects_missing_dirs() {
        let empty = Instance::default();
        assert!(validate(&empty).is_ok());

        let root = std::env::temp_dir().join(format!(
            "rimsort-instance-paths-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|elapsed| elapsed.as_nanos())
                .unwrap_or_default()
        ));
        std::fs::create_dir_all(&root).unwrap();

        let mut missing_game = Instance::default();
        missing_game.game_folder = root.join("no-game").display().to_string();
        assert!(validate(&missing_game).unwrap_err().contains("游戏目录"));

        let mut missing_config = Instance::default();
        missing_config.config_folder = root.join("no-config").display().to_string();
        assert!(
            validate(&missing_config)
                .unwrap_err()
                .contains("ModsConfig.xml")
        );

        let mut stray_local = Instance::default();
        stray_local.local_folder = root.join("Mods").display().to_string();
        std::fs::create_dir_all(root.join("Mods")).unwrap();
        assert!(validate(&stray_local).unwrap_err().contains("Mods 子目录"));

        std::fs::remove_dir_all(&root).ok();
    }
}
