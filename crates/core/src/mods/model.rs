//! 模组模型：列表项、About 元数据、规则与无效原因（ADR 0002 §数据模型）。

use std::path::PathBuf;

use serde::Serialize;

use super::package_id::PackageId;

/// 模组来源，与 Python 版 `ModType` 同名同义。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum ModType {
    Local,
    SteamWorkshop,
    SteamCmd,
    Ludeon,
    Git,
    Unknown,
}

impl ModType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Local => "Local",
            Self::SteamWorkshop => "SteamWorkshop",
            Self::SteamCmd => "SteamCmd",
            Self::Ludeon => "Ludeon",
            Self::Git => "Git",
            Self::Unknown => "Unknown",
        }
    }
}

/// 模组被判无效的原因。无效模组仍留在列表里（ADR 0002 D7 / I3）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "code", rename_all = "snake_case")]
pub enum InvalidReason {
    /// 目录里找不到 `About/About.xml`。
    MissingAbout,
    /// About.xml 存在但解析失败（含 IO 失败）。
    BrokenXml { message: String },
    /// About.xml 里没有可用的 `packageId`，已回落到哨兵值。
    MissingPackageId,
    /// 没有可用的名称。
    ///
    /// About 模组缺 `<name>` 时不走这一支：Python 版回落到 packageId，官方 DLC 的
    /// About.xml 本身就没有 `<name>`，判无效会把 DLC 全标红。这条留给场景（`.rsc`）
    /// 解析——那里缺名称就是真的读不出东西。
    MissingName,
}

impl InvalidReason {
    /// 稳定错误码，供 UI 分支与错误体使用。
    pub fn code(&self) -> &'static str {
        match self {
            Self::MissingAbout => "missing.about",
            Self::BrokenXml { .. } => "broken.xml",
            Self::MissingPackageId => "missing.packageid",
            Self::MissingName => "missing.name",
        }
    }
}

/// `modDependencies` 里的一条依赖。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ModDependency {
    pub package_id: PackageId,
    pub display_name: Option<String>,
    pub workshop_url: Option<String>,
    /// `alternativePackageIds`：任一命中即视为满足依赖。
    pub alternative_package_ids: Vec<PackageId>,
}

/// About.xml 里声明的加载顺序规则。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Rules {
    pub load_after: Vec<PackageId>,
    pub load_before: Vec<PackageId>,
    pub incompatible_with: Vec<PackageId>,
    pub dependencies: Vec<ModDependency>,
}

impl Rules {
    pub fn is_empty(&self) -> bool {
        self.load_after.is_empty()
            && self.load_before.is_empty()
            && self.incompatible_with.is_empty()
            && self.dependencies.is_empty()
    }
}

/// 一份 About.xml 的解析结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AboutXml {
    pub package_id: PackageId,
    pub name: String,
    pub authors: Vec<String>,
    pub mod_version: Option<String>,
    pub supported_versions: Vec<String>,
    pub url: Option<String>,
    pub description: Option<String>,
    pub mod_icon_path: Option<String>,
    pub rules: Rules,
}

/// 列表里的一项：目录 + About 解析结果 + 有效性。
#[derive(Debug, Clone, Serialize)]
pub struct ListedMod {
    /// 绝对路径只在本进程内用：HTTP 面靠 `path_hash` 指代模组（S0001 §9）。
    #[serde(skip_serializing)]
    pub path: PathBuf,
    /// 前端用的稳定标识（S0001 §9），不下发绝对路径。
    pub path_hash: String,
    pub mod_type: ModType,
    pub published_file_id: Option<String>,
    pub about: Option<AboutXml>,
    pub valid: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub invalid_reason: Option<InvalidReason>,
}

impl ListedMod {
    pub fn package_id(&self) -> Option<&PackageId> {
        self.about.as_ref().map(|about| &about.package_id)
    }

    pub fn name(&self) -> &str {
        self.about
            .as_ref()
            .map(|about| about.name.as_str())
            .unwrap_or_else(|| self.path.file_name().and_then(|n| n.to_str()).unwrap_or(""))
    }

    /// HTTP 列表用的摘要；详情端点仍可读完整 [`ListedMod`]。
    pub fn summary(&self) -> ModSummary {
        ModSummary {
            path_hash: self.path_hash.clone(),
            name: self.name().to_string(),
            package_id: self.package_id().cloned(),
            mod_type: self.mod_type,
            valid: self.valid,
            invalid_reason: self.invalid_reason.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ModSummary {
    pub path_hash: String,
    pub name: String,
    pub package_id: Option<PackageId>,
    pub mod_type: ModType,
    pub valid: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub invalid_reason: Option<InvalidReason>,
}
