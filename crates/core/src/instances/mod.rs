//! 游戏实例模型（ADR 0008 D8、S0002 §4）。
//!
//! 字段名与 Python 版 `app/models/instance.py` 的 `Instance` 逐字一致：这些名字会原样
//! 写回 `settings.json`，改名等于让旧版本读不到。所有路径保持字符串，写入时逐字保留
//! Windows 反斜杠；需要 `PathBuf` 的地方由 [`Instance::resolved_folder`] 现算。

use std::path::{Path, PathBuf};

use serde::de::DeserializeOwned;
use serde::ser::SerializeMap as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value};

use crate::settings::Warning;

mod executable;

pub use executable::{has_rimworld_executable, rimworld_executable};

pub const DEFAULT_INSTANCE_NAME: &str = "Default";

/// 一个 RimWorld 游戏实例。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Instance {
    pub name: String,
    pub game_folder: String,
    pub config_folder: String,
    pub local_folder: String,
    pub workshop_folder: String,
    pub run_args: String,
    pub steamcmd_auto_clear_depot_cache: bool,
    pub steamcmd_install_path: String,
    pub steamcmd_ignore: bool,
    pub steam_client_integration: bool,
    pub launch_via_steam_protocol: bool,
    pub instance_folder_override: String,
    pub initial_setup: bool,
    /// 原对象里本版不认识的字段，保存时原样写回（ADR 0008 I4）。
    extra: Map<String, Value>,
}

impl Default for Instance {
    fn default() -> Self {
        Self {
            name: DEFAULT_INSTANCE_NAME.to_owned(),
            game_folder: String::new(),
            config_folder: String::new(),
            local_folder: String::new(),
            workshop_folder: String::new(),
            run_args: String::new(),
            steamcmd_auto_clear_depot_cache: true,
            steamcmd_install_path: String::new(),
            steamcmd_ignore: false,
            steam_client_integration: false,
            launch_via_steam_protocol: false,
            instance_folder_override: String::new(),
            initial_setup: true,
            extra: Map::new(),
        }
    }
}

impl Instance {
    /// 新实例的默认值：SteamCMD 内容目录落在 `<数据根>/<名字>`。
    pub fn new(name: &str, root: &Path) -> Self {
        Self {
            name: name.to_owned(),
            steamcmd_install_path: instance_dir_string(root, name),
            ..Self::default()
        }
    }

    /// 逐字段宽松解析：类型不符的字段回落到默认值并记一条告警，不因一个字段丢掉整个实例。
    pub fn from_map(name: &str, map: &Map<String, Value>, warnings: &mut Vec<Warning>) -> Self {
        let context = format!("instances.{name}");
        let mut instance = Self::default();

        if let Some(parsed) = take::<String>(map, "name", &context, warnings) {
            instance.name = if parsed.trim().is_empty() {
                name.to_owned()
            } else {
                parsed
            };
        } else {
            instance.name = name.to_owned();
        }
        instance.game_folder = take(map, "game_folder", &context, warnings).unwrap_or_default();
        instance.config_folder = take(map, "config_folder", &context, warnings).unwrap_or_default();
        instance.local_folder = take(map, "local_folder", &context, warnings).unwrap_or_default();
        instance.workshop_folder =
            take(map, "workshop_folder", &context, warnings).unwrap_or_default();
        instance.run_args = take(map, "run_args", &context, warnings).unwrap_or_default();
        instance.steamcmd_auto_clear_depot_cache =
            take(map, "steamcmd_auto_clear_depot_cache", &context, warnings).unwrap_or(true);
        instance.steamcmd_install_path =
            take(map, "steamcmd_install_path", &context, warnings).unwrap_or_default();
        instance.steamcmd_ignore =
            take(map, "steamcmd_ignore", &context, warnings).unwrap_or(false);
        instance.steam_client_integration =
            take(map, "steam_client_integration", &context, warnings).unwrap_or(false);
        instance.launch_via_steam_protocol =
            take(map, "launch_via_steam_protocol", &context, warnings).unwrap_or(false);
        instance.instance_folder_override =
            take(map, "instance_folder_override", &context, warnings).unwrap_or_default();
        instance.initial_setup = take(map, "initial_setup", &context, warnings).unwrap_or(true);

        instance.extra = map.clone();
        instance
    }

    /// 补齐依赖数据根的默认值；已有值一律不动（I3）。
    pub fn fill_defaults(&mut self, root: &Path) {
        if self.name.trim().is_empty() {
            self.name = DEFAULT_INSTANCE_NAME.to_owned();
        }
        if self.steamcmd_install_path.trim().is_empty() {
            self.steamcmd_install_path = instance_dir_string(root, &self.name);
        }
    }

    /// 实例工作区：`instance_folder_override` 优先，否则 `<数据根>/instances/<名字>`。
    pub fn resolved_folder(&self, root: &Path) -> PathBuf {
        if self.instance_folder_override.trim().is_empty() {
            root.join("instances").join(&self.name)
        } else {
            PathBuf::from(&self.instance_folder_override)
        }
    }

    /// 序列化为 JSON 对象；未知字段与键序保持原样。
    pub fn to_value(&self) -> Value {
        let mut map = self.extra.clone();
        map.insert("name".to_owned(), Value::from(self.name.clone()));
        map.insert(
            "game_folder".to_owned(),
            Value::from(self.game_folder.clone()),
        );
        map.insert(
            "config_folder".to_owned(),
            Value::from(self.config_folder.clone()),
        );
        map.insert(
            "local_folder".to_owned(),
            Value::from(self.local_folder.clone()),
        );
        map.insert(
            "workshop_folder".to_owned(),
            Value::from(self.workshop_folder.clone()),
        );
        map.insert("run_args".to_owned(), Value::from(self.run_args.clone()));
        map.insert(
            "steamcmd_auto_clear_depot_cache".to_owned(),
            Value::from(self.steamcmd_auto_clear_depot_cache),
        );
        map.insert(
            "steamcmd_install_path".to_owned(),
            Value::from(self.steamcmd_install_path.clone()),
        );
        map.insert(
            "steamcmd_ignore".to_owned(),
            Value::from(self.steamcmd_ignore),
        );
        map.insert(
            "steam_client_integration".to_owned(),
            Value::from(self.steam_client_integration),
        );
        map.insert(
            "launch_via_steam_protocol".to_owned(),
            Value::from(self.launch_via_steam_protocol),
        );
        map.insert(
            "instance_folder_override".to_owned(),
            Value::from(self.instance_folder_override.clone()),
        );
        map.insert("initial_setup".to_owned(), Value::from(self.initial_setup));
        Value::Object(map)
    }
}

/// `settings.json` 里的 `instances` 字典。
///
/// 用 [`IndexMap`] 保留原始顺序；键是实例名，值按 [`Instance`] 解析。解析过程不返回
/// `Err`：单个实例损坏时保留其余实例，并把问题记进告警（D3「一次版本错位不能启动」）。
#[derive(Debug, Clone, Default)]
pub struct Instances {
    map: indexmap::IndexMap<String, Instance>,
    warnings: Vec<Warning>,
}

impl Instances {
    pub fn new() -> Self {
        Self::default()
    }

    /// 取走解析阶段攒下的告警。
    pub fn take_warnings(&mut self) -> Vec<Warning> {
        std::mem::take(&mut self.warnings)
    }
}

impl PartialEq for Instances {
    fn eq(&self, other: &Self) -> bool {
        self.map == other.map
    }
}

impl std::ops::Deref for Instances {
    type Target = indexmap::IndexMap<String, Instance>;

    fn deref(&self) -> &Self::Target {
        &self.map
    }
}

impl std::ops::DerefMut for Instances {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.map
    }
}

impl Serialize for Instances {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(self.map.len()))?;
        for (name, instance) in &self.map {
            map.serialize_entry(name, &instance.to_value())?;
        }
        map.end()
    }
}

impl<'de> Deserialize<'de> for Instances {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = indexmap::IndexMap::<String, Value>::deserialize(deserializer)?;
        let mut instances = Self::default();
        for (name, value) in raw {
            match value {
                Value::Object(map) => {
                    let instance = Instance::from_map(&name, &map, &mut instances.warnings);
                    instances.map.insert(name, instance);
                }
                _ => instances
                    .warnings
                    .push(Warning::wrong_type(format!("instances.{name}"))),
            }
        }
        Ok(instances)
    }
}

fn instance_dir_string(root: &Path, name: &str) -> String {
    root.join("instances").join(name).display().to_string()
}

fn take<T: DeserializeOwned>(
    map: &Map<String, Value>,
    key: &str,
    context: &str,
    warnings: &mut Vec<Warning>,
) -> Option<T> {
    let value = map.get(key)?;
    match serde_json::from_value::<T>(value.clone()) {
        Ok(parsed) => Some(parsed),
        Err(_) => {
            warnings.push(Warning::wrong_type(format!("{context}.{key}")));
            None
        }
    }
}
