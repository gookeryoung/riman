//! 社区库与本机库的强类型模型（ADR 0004 D2、S0004）。
//!
//! 三条设计约束决定了下面的写法：
//!
//! 1. **未知字段不丢**（ADR 0004 I2）：每个结构体都有 `#[serde(flatten)] extra`。
//!    社区库会先于本仓新增字段，严格 `deny_unknown_fields` 会让旧版本直接崩。
//! 2. **缺省值不落盘**：Python 版用 msgspec 的 `omit_defaults=True`，等值字段不写回。
//!    这里用 `skip_serializing_if` 复刻同一行为，避免每次读写都把整份库撑大、diff 变脏。
//! 3. **`null` 与缺失不等价**：`gameVersions` / `authors` 允许 `null`，写回时保留 `null`，
//!    不擅自换成空数组或空串（S0004 §7）。
//!
//! 键序：已知字段按本文件的声明顺序输出（与 Python 版 `SteamDbEntry` 的字段顺序一致），
//! 未知字段按读入顺序追加在末尾。

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// 未知字段的容器。`preserve_order` 打开时它保持读入顺序。
pub type Extra = Map<String, Value>;

/// 有序映射：键序等于读入顺序（ADR 0004 D3）。
///
/// `serde_json::Map` 只为 `Value` 实现 serde，装不了强类型值；`IndexMap` 既能保持顺序，
/// 又能直接序列化强类型结构，正好用来表达「pfid → 条目」「packageId → 规则」。
pub type OrderedMap<V> = IndexMap<String, V>;

/// `steamDB.json` 的顶层结构。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SteamDb {
    #[serde(default)]
    pub version: i64,
    #[serde(default)]
    pub database: OrderedMap<SteamDbEntry>,
    #[serde(flatten)]
    pub extra: Extra,
}

impl SteamDb {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.database.len()
    }

    pub fn is_empty(&self) -> bool {
        self.database.is_empty()
    }

    pub fn get(&self, pfid: &str) -> Option<&SteamDbEntry> {
        self.database.get(pfid)
    }
}

/// Workshop 库的一条记录（`metadata_structure.py:702`）。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SteamDbEntry {
    /// 仅 DLC / 游戏本体条目出现：`{"appid": true, ...}`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub appid: Option<bool>,
    /// DLC 条目使用小写 `packageid`，与普通条目的 `packageId` 并存但不合并。
    #[serde(rename = "packageid", default, skip_serializing_if = "Option::is_none")]
    pub appid_package_id: Option<String>,

    #[serde(default, skip_serializing_if = "is_false")]
    pub unpublished: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub url: String,
    #[serde(
        rename = "packageId",
        default,
        skip_serializing_if = "String::is_empty"
    )]
    pub package_id: String,
    #[serde(
        rename = "gameVersions",
        default = "GameVersions::empty_list",
        skip_serializing_if = "GameVersions::is_default"
    )]
    pub game_versions: GameVersions,
    #[serde(
        rename = "steamName",
        default,
        skip_serializing_if = "String::is_empty"
    )]
    pub steam_name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(default, skip_serializing_if = "TextOrList::is_empty")]
    pub authors: TextOrList,
    #[serde(default, skip_serializing_if = "is_empty_map")]
    pub dependencies: OrderedMap<Dependency>,
    #[serde(default, skip_serializing_if = "Blacklist::is_default")]
    pub blacklist: Blacklist,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<Tag>,
    #[serde(flatten)]
    pub extra: Extra,
}

impl SteamDbEntry {
    /// 是否是 DLC / 本体条目。这类条目用 `packageid`，不参与 `packageId` 完整性检查。
    pub fn is_appid_entry(&self) -> bool {
        self.appid.is_some() || self.appid_package_id.is_some()
    }

    /// 取展示用的 packageId：普通条目读 `packageId`，DLC 条目退回小写字段。
    pub fn display_package_id(&self) -> &str {
        if self.package_id.is_empty() {
            self.appid_package_id.as_deref().unwrap_or("")
        } else {
            &self.package_id
        }
    }
}

/// `gameVersions` 的三种历史写法：数组、单字符串、`null`。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum GameVersions {
    List(Vec<Option<String>>),
    Text(String),
    Null,
}

impl Default for GameVersions {
    fn default() -> Self {
        Self::empty_list()
    }
}

impl GameVersions {
    pub fn empty_list() -> Self {
        Self::List(Vec::new())
    }

    /// 与 msgspec 的 `default_factory=list` 对齐：只有空数组算缺省。
    pub fn is_default(&self) -> bool {
        matches!(self, Self::List(items) if items.is_empty())
    }

    /// 展开成字符串列表，`null` 元素被跳过。
    pub fn versions(&self) -> Vec<&str> {
        match self {
            Self::List(items) => items.iter().flatten().map(String::as_str).collect(),
            Self::Text(text) => vec![text.as_str()],
            Self::Null => Vec::new(),
        }
    }
}

/// 「字符串 / 字符串数组 / `null`」的兼容写法：规则库的 `name` / `comment`、
/// 库条目的 `authors`（后者允许 `null`，写回时保留）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum TextOrList {
    Text(String),
    List(Vec<String>),
    Null,
}

impl Default for TextOrList {
    fn default() -> Self {
        Self::Text(String::new())
    }
}

impl TextOrList {
    pub fn is_empty(&self) -> bool {
        match self {
            Self::Text(text) => text.is_empty(),
            Self::List(items) => items.is_empty(),
            Self::Null => false,
        }
    }

    pub fn texts(&self) -> Vec<&str> {
        match self {
            Self::Text(text) => vec![text.as_str()],
            Self::List(items) => items.iter().map(String::as_str).collect(),
            Self::Null => Vec::new(),
        }
    }

    /// 统一成数组：读入两种写法，写回时按调用方要求选择写法。
    pub fn to_vec(&self) -> Vec<String> {
        match self {
            Self::Text(text) => vec![text.clone()],
            Self::List(items) => items.clone(),
            Self::Null => Vec::new(),
        }
    }
}

/// `dependencies` 的值：packageId 数组，或 `{name, url}`。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Dependency {
    Ids(Vec<String>),
    Detail(DependencyDetail),
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DependencyDetail {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub url: String,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Blacklist {
    #[serde(default, skip_serializing_if = "is_false")]
    pub value: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub comment: String,
    #[serde(flatten)]
    pub extra: Extra,
}

impl Blacklist {
    pub fn is_default(&self) -> bool {
        !self.value && self.comment.is_empty() && self.extra.is_empty()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Tag {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub tag: String,
    #[serde(flatten)]
    pub extra: Extra,
}

/// `communityRules.json` / `userRules.json` 的顶层结构。
///
/// 与 `SteamDb` 不同，这两个字段**总是写出**：首启创建的 `userRules.json`
/// 必须是 `{"timestamp": 0, "rules": {}}`（S0004 §2），省略键会让「文件存在但为空」
/// 与「文件不存在」无法区分。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ExternalRules {
    #[serde(default)]
    pub timestamp: i64,
    #[serde(default)]
    pub rules: OrderedMap<ExternalRule>,
    #[serde(flatten)]
    pub extra: Extra,
}

impl ExternalRules {
    pub fn len(&self) -> usize {
        self.rules.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ExternalRule {
    #[serde(rename = "loadAfter", default, skip_serializing_if = "is_empty_map")]
    pub load_after: OrderedMap<SubExternalRule>,
    #[serde(rename = "loadBefore", default, skip_serializing_if = "is_empty_map")]
    pub load_before: OrderedMap<SubExternalRule>,
    #[serde(
        rename = "loadTop",
        default,
        skip_serializing_if = "SubExternalBoolRule::is_default"
    )]
    pub load_top: SubExternalBoolRule,
    #[serde(
        rename = "loadBottom",
        default,
        skip_serializing_if = "SubExternalBoolRule::is_default"
    )]
    pub load_bottom: SubExternalBoolRule,
    /// 仅存储与编辑，不参与排序（ADR 0016 D2，对齐 Python 外部规则解析）。
    #[serde(
        rename = "incompatibleWith",
        default,
        skip_serializing_if = "is_empty_map"
    )]
    pub incompatible_with: OrderedMap<SubExternalRule>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SubExternalRule {
    #[serde(default, skip_serializing_if = "TextOrList::is_empty")]
    pub name: TextOrList,
    #[serde(default, skip_serializing_if = "TextOrList::is_empty")]
    pub comment: TextOrList,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SubExternalBoolRule {
    #[serde(default, skip_serializing_if = "is_false")]
    pub value: bool,
    #[serde(default, skip_serializing_if = "TextOrList::is_empty")]
    pub comment: TextOrList,
    #[serde(flatten)]
    pub extra: Extra,
}

impl SubExternalBoolRule {
    pub fn is_default(&self) -> bool {
        !self.value && self.comment.is_empty() && self.extra.is_empty()
    }
}

/// `UseThisInstead/replacements.json.gz` 的条目（S0004 §4）。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Replacement {
    #[serde(rename = "newName", default)]
    pub new_name: String,
    #[serde(rename = "newAuthor", default)]
    pub new_author: String,
    #[serde(rename = "newPackageId", default)]
    pub new_package_id: String,
    #[serde(rename = "newWorkshopId", default)]
    pub new_workshop_id: String,
    #[serde(rename = "newVersions", default)]
    pub new_versions: Vec<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// pfid → 替换建议。保持插入顺序，写回时不按字母重排。
pub type Replacements = OrderedMap<Replacement>;

/// `ignore.json` 的两种历史写法：裸数组，或带 `ignored_mods` 键的对象。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct IgnoreFile {
    #[serde(default)]
    pub ignored_mods: Vec<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum IgnoreList {
    Bare(Vec<String>),
    Wrapped(IgnoreFile),
}

impl Default for IgnoreList {
    fn default() -> Self {
        Self::Wrapped(IgnoreFile::default())
    }
}

impl IgnoreList {
    pub fn into_mods(self) -> Vec<String> {
        match self {
            Self::Bare(items) => items,
            Self::Wrapped(file) => file.ignored_mods,
        }
    }

    pub fn mods(&self) -> &[String] {
        match self {
            Self::Bare(items) => items,
            Self::Wrapped(file) => &file.ignored_mods,
        }
    }
}

fn is_false(value: &bool) -> bool {
    !*value
}

fn is_empty_map<V>(map: &OrderedMap<V>) -> bool {
    map.is_empty()
}
