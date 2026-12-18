//! `/api/mods`（`ModSummary`）与 `/api/mods/{id}`（`ModDetail`）的前端契约视图
//! （`apps/desktop/src/lib/types.ts`）。
//!
//! 与 core 的 `ListedMod` 分开：core 模型只带领域字段，这里补上 HTTP 面需要的派生字段
//! ——激活状态、C# 形态、aux 库的颜色 / 标签 / 备注 / ACF 时间、目录大小与修改时间。
//! 绝对路径不出这个模块（S0001 §9）：对外只有 `id`（`path_hash`）与目录名 `folder`。

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use riman_core::db::Replacements;
use riman_core::{
    AuxStore, ListedMod, ModType, ModsConfig, PackageId, ToddsConvertedEntry, ToddsConvertedState,
};
use serde::Serialize;

use crate::error::ApiError;
use crate::mods_groups::AuxMembership;

/// 前端 `ModSummary`。
#[derive(Debug, Clone, Serialize)]
pub struct ModSummary {
    /// `ListedMod::path_hash`（前端只认它）。
    pub id: String,
    pub name: String,
    pub package_id: String,
    pub authors: Vec<String>,
    pub version: String,
    pub supported_versions: Vec<String>,
    pub source: &'static str,
    pub kind: &'static str,
    pub valid: bool,
    pub active: bool,
    pub color: Option<String>,
    pub tags: Vec<String>,
    pub warnings: Vec<String>,
    pub errors: Vec<String>,
    /// 最近一次 Workshop 更新时间（unix 秒），来自 aux 库 ACF 时间；未知为 null。
    pub updated_at: Option<i64>,
    /// TODDS 已转换且指纹仍匹配（ADR 0025）。
    pub todds_converted: bool,
    /// 已转换记录的转换时间（Unix 秒）；未转换或旧记录为 `null`。
    pub todds_converted_at: Option<i64>,
    /// 转换来源（`texture_convert` / `todds_optimize` / `launch_hook`）；未转换或旧记录为 `null`。
    pub todds_converted_source: Option<&'static str>,
    /// 当前界面语言缺少本模组 `Languages/` 翻译目录（只读判断，ADR 0030 D6）。
    pub translation_missing: bool,
    /// 所属分组 id（`aux.db` 的 `mod_group_members`，ADR 0031 D6）；未分组为 null。
    pub group_id: Option<i64>,
    /// 所属联动集 id（`aux.db` 的 `mod_links`，ADR 0031 D6）；未联动为 null。
    pub link_id: Option<i64>,
}

/// 依赖 / 被依赖条目。
#[derive(Debug, Clone, Serialize)]
pub struct DependencyRef {
    /// 本地已安装时给 `id`（`path_hash`），可直接跳转；缺失时为 null。
    pub id: Option<String>,
    pub name: String,
    pub package_id: String,
    pub present: bool,
}

/// 前端 `ModDetail` = `ModSummary` + 详情字段。
#[derive(Debug, Clone, Serialize)]
pub struct ModDetail {
    #[serde(flatten)]
    pub summary: ModSummary,
    pub description: String,
    /// 模组目录名（不是绝对路径）。
    pub folder: String,
    pub steam_url: Option<String>,
    pub published_file_id: Option<String>,
    pub folder_size: Option<u64>,
    pub last_touched: Option<i64>,
    pub filesystem_modified: Option<i64>,
    pub workshop_updated: Option<i64>,
    pub notes: String,
    /// 是否忽略该模组的警告（`aux.db` 的 `ignore_warnings`）。
    pub ignore_warnings: bool,
    pub dependencies: Vec<DependencyRef>,
    pub dependents: Vec<DependencyRef>,
    pub preview_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replacement: Option<ReplacementHint>,
}

/// 推荐替代信息（`use_this_instead` 命中时附在详情里）。
#[derive(Debug, Clone, Serialize)]
pub struct ReplacementHint {
    pub name: String,
    pub author: String,
    pub package_id: String,
    pub workshop_id: String,
    pub versions: Vec<String>,
}

/// 辅助库提示的输入：当前游戏版本来源与两个辅助库是否启用。
#[derive(Debug, Clone, Default)]
pub struct HintOptions {
    pub mods_config_path: Option<PathBuf>,
    /// `<game_folder>/Version.txt`，优先于 `ModsConfig.xml` 的 `<version>`。
    pub version_txt_path: Option<PathBuf>,
    pub no_version_warning_enabled: bool,
    pub use_this_instead_enabled: bool,
}

/// 一次请求内共享的辅助库索引；缺失 / 损坏的库按空集降级（ADR 0016 I2）。
struct HintView {
    game_major_minor: Option<String>,
    no_version_warning: BTreeSet<String>,
    replacements: Replacements,
    use_this_instead_enabled: bool,
}

impl HintView {
    fn load(dbs_dir: &Path, options: &HintOptions) -> Self {
        let version_txt = options
            .version_txt_path
            .as_deref()
            .and_then(|path| std::fs::read_to_string(path).ok());
        let mods_config_version = options
            .mods_config_path
            .as_deref()
            .and_then(|path| ModsConfig::from_file(path).ok())
            .map(|config| config.version().to_string());
        let game_major_minor = riman_core::check::resolve_game_version_major_minor(
            version_txt.as_deref(),
            mods_config_version.as_deref(),
        );
        let no_version_warning = if options.no_version_warning_enabled {
            riman_core::db::load_mod_ids_to_fix(&riman_core::db::mod_ids_to_fix_path(dbs_dir))
                .map(|ids| ids.into_iter().collect())
                .unwrap_or_default()
        } else {
            BTreeSet::new()
        };
        let replacements = if options.use_this_instead_enabled {
            riman_core::db::load_replacements(&riman_core::db::replacements_path(dbs_dir))
                .unwrap_or_default()
        } else {
            Replacements::new()
        };
        Self {
            game_major_minor,
            no_version_warning,
            replacements,
            use_this_instead_enabled: options.use_this_instead_enabled,
        }
    }

    fn warnings(&self, item: &ListedMod, aux: &AuxFacts) -> Vec<String> {
        if aux.ignore_warnings {
            return Vec::new();
        }
        let mut warnings = Vec::new();
        if self.version_mismatch(item) {
            warnings.push("version_mismatch".to_string());
        }
        if self.replacement_for(item).is_some() {
            warnings.push("use_this_instead".to_string());
        }
        warnings
    }

    fn version_mismatch(&self, item: &ListedMod) -> bool {
        riman_core::check::is_version_mismatch(
            item,
            self.game_major_minor.as_deref(),
            &self.no_version_warning,
        )
    }

    fn replacement_for(&self, item: &ListedMod) -> Option<&riman_core::db::Replacement> {
        if !self.use_this_instead_enabled {
            return None;
        }
        riman_core::check::replacement_for(item, &self.replacements)
    }
}

/// 前端 `ModListResponse`。
#[derive(Debug, Clone, Serialize)]
pub struct ModListResponse {
    pub total: usize,
    pub offset: usize,
    pub limit: usize,
    pub items: Vec<ModSummary>,
    /// 最新存档与当前激活列表的只读对比（仅 `list=active` 且开启设置时下发）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub save_comparison: Option<crate::mods_compare::SaveComparison>,
}

// ---- 查询参数（与前端 `ModQuery` 对应）----

/// 搜索字段（`query.field`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchField {
    Name,
    Notes,
    Tags,
    PackageId,
    Authors,
    PublishedFileId,
    Version,
}

impl SearchField {
    pub fn parse(value: &str) -> Result<Self, ApiError> {
        match value {
            "name" => Ok(Self::Name),
            "notes" => Ok(Self::Notes),
            "tags" => Ok(Self::Tags),
            "package_id" => Ok(Self::PackageId),
            "authors" => Ok(Self::Authors),
            "published_file_id" => Ok(Self::PublishedFileId),
            "version" => Ok(Self::Version),
            other => Err(ApiError::invalid_request(format!(
                "field 只接受 name / notes / tags / package_id / authors / published_file_id / version，收到 {other}"
            ))),
        }
    }
}

/// 形态筛选（`query.type`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KindFilter {
    All,
    Csharp,
    Xml,
}

impl KindFilter {
    pub fn parse(value: &str) -> Result<Self, ApiError> {
        match value {
            "all" => Ok(Self::All),
            "csharp" => Ok(Self::Csharp),
            "xml" => Ok(Self::Xml),
            other => Err(ApiError::invalid_request(format!(
                "type 只接受 all / csharp / xml，收到 {other}"
            ))),
        }
    }

    fn matches(self, kind: &str) -> bool {
        match self {
            Self::All => true,
            Self::Csharp => kind == "csharp",
            Self::Xml => kind == "xml",
        }
    }
}

/// 标签匹配方式（`query.tag_mode`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TagMatchMode {
    Any,
    All,
}

impl TagMatchMode {
    pub fn parse(value: &str) -> Result<Self, ApiError> {
        match value {
            "any" => Ok(Self::Any),
            "all" => Ok(Self::All),
            other => Err(ApiError::invalid_request(format!(
                "tag_mode 只接受 any / all，收到 {other}"
            ))),
        }
    }
}

/// TODDS 转换状态筛选（`query.todds`，ADR 0025 P1）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToddsFilter {
    All,
    Converted,
    Unconverted,
}

impl ToddsFilter {
    pub fn parse(value: &str) -> Result<Self, ApiError> {
        match value {
            "all" => Ok(Self::All),
            "converted" => Ok(Self::Converted),
            "unconverted" => Ok(Self::Unconverted),
            other => Err(ApiError::invalid_request(format!(
                "todds 只接受 all / converted / unconverted，收到 {other}"
            ))),
        }
    }

    fn matches(self, converted: bool) -> bool {
        match self {
            Self::All => true,
            Self::Converted => converted,
            Self::Unconverted => !converted,
        }
    }
}

/// 列表排序键（`query.sort`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortKey {
    Name,
    Author,
    ModifiedTime,
    FolderSize,
    Version,
    PackageId,
    Color,
    Tags,
    Updated,
    ToddsConverted,
    Group,
}

impl SortKey {
    pub fn parse(value: &str) -> Result<Self, ApiError> {
        match value {
            "name" => Ok(Self::Name),
            "author" => Ok(Self::Author),
            "modified_time" => Ok(Self::ModifiedTime),
            "folder_size" => Ok(Self::FolderSize),
            "version" => Ok(Self::Version),
            "package_id" => Ok(Self::PackageId),
            "color" => Ok(Self::Color),
            "tags" => Ok(Self::Tags),
            "updated" => Ok(Self::Updated),
            "todds_converted" => Ok(Self::ToddsConverted),
            "group" => Ok(Self::Group),
            other => Err(ApiError::invalid_request(format!(
                "sort 只接受 name / author / modified_time / folder_size / version / package_id / color / tags / updated / todds_converted / group，收到 {other}"
            ))),
        }
    }
}

/// `query.group` 过滤（ADR 0031 D6）：不传 = 不过滤，`ungrouped` = 未分组，正整数 = 分组 id。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GroupFilter {
    #[default]
    All,
    Ungrouped,
    Id(i64),
}

impl GroupFilter {
    pub fn parse(raw: &str) -> Result<Self, ApiError> {
        let value = raw.trim();
        if value.is_empty() {
            return Ok(Self::All);
        }
        if value == "ungrouped" {
            return Ok(Self::Ungrouped);
        }
        match value.parse::<i64>() {
            Ok(id) if id > 0 => Ok(Self::Id(id)),
            _ => Err(ApiError::invalid_request(format!(
                "group 只接受 ungrouped 或正整数，收到 {value}"
            ))),
        }
    }

    fn matches(self, group_id: Option<i64>) -> bool {
        match self {
            Self::All => true,
            Self::Ungrouped => group_id.is_none(),
            Self::Id(id) => group_id == Some(id),
        }
    }
}

/// 通过校验的列表查询。
#[derive(Debug, Clone)]
pub struct ListQuery {
    pub needle: Option<String>,
    pub field: SearchField,
    /// `None` = 不限来源；`Some(list)` 只留列出来的来源（空列表 = 一个都不选）。
    pub sources: Option<Vec<String>>,
    pub kind: KindFilter,
    pub tags: Vec<String>,
    pub tag_mode: TagMatchMode,
    pub include_no_tags: bool,
    pub todds: ToddsFilter,
    /// 按名称搜索时是否同时匹配用户备注（settings.include_mod_notes_in_mod_name_filter）。
    pub include_notes_in_name: bool,
    /// 按分组过滤（ADR 0031 D6）；默认不过滤。
    pub group: GroupFilter,
    /// `None` = 保持传入顺序（active 列表即加载顺序）。
    pub sort: Option<SortKey>,
    pub desc: bool,
}

impl Default for ListQuery {
    fn default() -> Self {
        Self {
            needle: None,
            field: SearchField::Name,
            sources: None,
            kind: KindFilter::All,
            tags: Vec::new(),
            tag_mode: TagMatchMode::Any,
            include_no_tags: false,
            todds: ToddsFilter::All,
            include_notes_in_name: false,
            group: GroupFilter::All,
            sort: None,
            desc: false,
        }
    }
}

// ---- aux 库（颜色 / 标签 / 备注 / ACF 时间）----

/// aux 库里与列表 / 详情有关的一条事实。
#[derive(Debug, Clone, Default)]
struct AuxFacts {
    color: Option<String>,
    tags: Vec<String>,
    notes: String,
    ignore_warnings: bool,
    last_touched: Option<i64>,
    workshop_updated: Option<i64>,
}

/// 一次请求内共享的 `dbs/aux.db` 只读连接；文件不存在或打不开时整体为 `None`。
struct AuxView {
    store: AuxStore,
}

impl AuxView {
    fn open(dbs_dir: &Path) -> Option<Self> {
        let path = dbs_dir.join("aux.db");
        if !path.is_file() {
            return None;
        }
        AuxStore::open_read_only(&path)
            .ok()
            .map(|store| Self { store })
    }

    fn facts(&self, item: &ListedMod) -> AuxFacts {
        let key = item.path.to_string_lossy().into_owned();
        let entry = self.store.get(&key).ok().flatten();
        let tags = self.store.tags(&key).unwrap_or_default();
        match entry {
            Some(entry) => AuxFacts {
                color: entry.color_hex.filter(|value| !value.trim().is_empty()),
                tags,
                notes: entry.user_notes,
                ignore_warnings: entry.ignore_warnings,
                last_touched: positive_time(entry.acf_time_touched),
                workshop_updated: positive_time(entry.acf_time_updated),
            },
            None => AuxFacts {
                tags,
                ..AuxFacts::default()
            },
        }
    }
}

/// aux 库里未知时间用 `-1`（Python 默认值），0 与负数都当作未知。
fn positive_time(value: i64) -> Option<i64> {
    (value > 0).then_some(value)
}

// ---- 摘要 / 详情构造 ----

fn source_of(mod_type: ModType) -> &'static str {
    match mod_type {
        ModType::SteamWorkshop => "workshop",
        ModType::Local => "local",
        ModType::Ludeon => "expansion",
        ModType::SteamCmd => "steamcmd",
        ModType::Git => "git",
        ModType::Unknown => "unknown",
    }
}

fn kind_of(item: &ListedMod) -> &'static str {
    if riman_core::is_csharp_mod(&item.path) {
        "csharp"
    } else {
        "xml"
    }
}

fn package_id_string(item: &ListedMod) -> String {
    item.about
        .as_ref()
        .map(|about| about.package_id.as_str().to_string())
        .unwrap_or_default()
}

fn filesystem_modified(item: &ListedMod) -> Option<i64> {
    let modified = std::fs::metadata(&item.path).ok()?.modified().ok()?;
    modified
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| i64::try_from(elapsed.as_secs()).ok())
}

/// 当前语言是否缺少模组自带翻译目录。中文检查 `Languages/ChineseSimplified*`；
/// 英文是游戏默认语言，不提示缺失；官方内容（Ludeon）视为内置多语言。
fn translation_missing(item: &ListedMod, locale: &str) -> bool {
    if locale != "zh" || item.mod_type == ModType::Ludeon {
        return false;
    }
    let languages = item.path.join("Languages");
    let Ok(entries) = std::fs::read_dir(&languages) else {
        return true;
    };
    let found = entries.flatten().any(|entry| {
        if !entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false) {
            return false;
        }
        let name = entry.file_name().to_string_lossy().to_lowercase();
        name.starts_with("chinesesimplified")
            || name.starts_with("chinese (simplified")
            || name == "chinese"
    });
    !found
}

/// `summarize` 的附加视图上下文：当前语言与 aux 归属映射（避免参数继续膨胀）。
struct SummaryExtras<'a> {
    translation_locale: &'a str,
    membership: &'a AuxMembership,
}

fn summarize(
    item: &ListedMod,
    active: bool,
    kind: &'static str,
    aux: &AuxFacts,
    hints: &HintView,
    todds: Option<&ToddsConvertedEntry>,
    extras: &SummaryExtras<'_>,
) -> ModSummary {
    let about = item.about.as_ref();
    let path_key = item.path.to_string_lossy();
    let translation_locale = extras.translation_locale;
    let membership = extras.membership;
    ModSummary {
        id: item.path_hash.clone(),
        name: item.name().to_string(),
        package_id: package_id_string(item),
        authors: about.map(|a| a.authors.clone()).unwrap_or_default(),
        version: about
            .and_then(|a| a.mod_version.clone())
            .unwrap_or_default(),
        supported_versions: about
            .map(|a| a.supported_versions.clone())
            .unwrap_or_default(),
        source: source_of(item.mod_type),
        kind,
        valid: item.valid,
        active,
        color: aux.color.clone(),
        tags: aux.tags.clone(),
        warnings: hints.warnings(item, aux),
        errors: item
            .invalid_reason
            .iter()
            .map(|reason| reason.code().to_string())
            .collect(),
        updated_at: aux.workshop_updated,
        todds_converted: todds.is_some(),
        todds_converted_at: todds.map(|entry| entry.converted_at),
        todds_converted_source: todds.and_then(|entry| entry.source.map(|source| source.as_str())),
        translation_missing: translation_missing(item, translation_locale),
        group_id: membership.group_by_path.get(path_key.as_ref()).copied(),
        link_id: membership.link_by_path.get(path_key.as_ref()).copied(),
    }
}

pub struct ListContext<'a> {
    pub dbs_dir: &'a Path,
    pub hint_options: &'a HintOptions,
    pub todds_converted: &'a ToddsConvertedState,
    /// 当前界面语言（`zh` / `en`），用于只读翻译缺失标记。
    pub translation_locale: &'a str,
}

/// 过滤、排序并分页。`mods` 的传入顺序就是 `sort = None` 时的输出顺序。
pub fn list(
    mods: Vec<ListedMod>,
    active_paths: &BTreeSet<PathBuf>,
    context: &ListContext<'_>,
    query: &ListQuery,
    offset: usize,
    limit: usize,
) -> ModListResponse {
    let dbs_dir = context.dbs_dir;
    let hint_options = context.hint_options;
    let todds_converted = context.todds_converted;
    let translation_locale = context.translation_locale;
    let aux = AuxView::open(dbs_dir);
    let membership = aux
        .as_ref()
        .map(|view| AuxMembership::from_store(&view.store))
        .unwrap_or_default();
    let hints = HintView::load(dbs_dir, hint_options);
    let needle = query.needle.as_deref().map(str::to_lowercase);
    let aux_of = |item: &ListedMod| -> AuxFacts {
        aux.as_ref()
            .map(|view| view.facts(item))
            .unwrap_or_default()
    };

    let mut entries: Vec<(ModSummary, i64, Option<u64>)> = Vec::new();
    let need_modified = query.sort == Some(SortKey::ModifiedTime);
    for item in &mods {
        // 先在原始字段上做与 matches_needle 等价的轻量预筛，避免为未命中的模组构造
        // ModSummary、读 aux / 翻译目录。Notes / Tags 仍等 facts 后由 matches_needle 判定。
        if let Some(needle) = &needle
            && !prefilter_needle(item, query, needle)
        {
            continue;
        }
        let kind = kind_of(item);
        if !query.kind.matches(kind) {
            continue;
        }
        if let Some(sources) = &query.sources
            && !sources
                .iter()
                .any(|source| source == source_of(item.mod_type))
        {
            continue;
        }
        let converted = todds_converted.converted_entry(item);
        if !query.todds.matches(converted.is_some()) {
            continue;
        }
        let facts = aux_of(item);
        if !matches_tags(
            &facts.tags,
            &query.tags,
            query.tag_mode,
            query.include_no_tags,
        ) {
            continue;
        }
        let extras = SummaryExtras {
            translation_locale,
            membership: &membership,
        };
        let summary = summarize(
            item,
            active_paths.contains(&item.path),
            kind,
            &facts,
            &hints,
            converted,
            &extras,
        );
        if !query.group.matches(summary.group_id) {
            continue;
        }
        if let Some(needle) = &needle
            && !matches_needle(
                item,
                &summary,
                &facts,
                query.field,
                needle,
                query.include_notes_in_name,
            )
        {
            continue;
        }
        let modified = if need_modified {
            filesystem_modified(item).unwrap_or(0)
        } else {
            0
        };
        entries.push((summary, modified, None));
    }

    if let Some(key) = query.sort {
        // `folder_size` 要递归统计目录，只有按它排序时才计算；其余键用已有字段。
        if key == SortKey::FolderSize {
            let sizes: HashMap<&str, u64> = mods
                .iter()
                .map(|item| (item.path_hash.as_str(), dir_size(&item.path).unwrap_or(0)))
                .collect();
            for (summary, _, size) in &mut entries {
                *size = sizes.get(summary.id.as_str()).copied();
            }
        }
        let key_of = |summary: &ModSummary, modified: i64, size: Option<u64>| -> SortValue {
            match key {
                SortKey::Name => SortValue::Text(summary.name.to_lowercase()),
                SortKey::Author => SortValue::Text(
                    summary
                        .authors
                        .first()
                        .map(|author| author.to_lowercase())
                        .unwrap_or_default(),
                ),
                SortKey::ModifiedTime => SortValue::Number(modified),
                SortKey::FolderSize => {
                    SortValue::Number(i64::try_from(size.unwrap_or(0)).unwrap_or(i64::MAX))
                }
                SortKey::Version => SortValue::Text(summary.version.to_lowercase()),
                SortKey::PackageId => SortValue::Text(summary.package_id.to_lowercase()),
                SortKey::Color => SortValue::Text(summary.color.clone().unwrap_or_default()),
                SortKey::Tags => SortValue::Text(summary.tags.join(",")),
                SortKey::Updated => SortValue::Number(summary.updated_at.unwrap_or(0)),
                SortKey::ToddsConverted => SortValue::Number(if summary.todds_converted {
                    summary.todds_converted_at.unwrap_or(1)
                } else {
                    0
                }),
                // 按分组 sort_order 升序；未分组（或已删除的组）排最后（ADR 0031 D6）。
                SortKey::Group => SortValue::Number(
                    summary
                        .group_id
                        .and_then(|id| membership.group_order.get(&id).copied())
                        .unwrap_or(i64::MAX),
                ),
            }
        };
        if query.desc {
            entries.sort_by(|a, b| {
                key_of(&b.0, b.1, b.2)
                    .cmp(&key_of(&a.0, a.1, a.2))
                    .then_with(|| a.0.name.cmp(&b.0.name))
            });
        } else {
            entries.sort_by(|a, b| {
                key_of(&a.0, a.1, a.2)
                    .cmp(&key_of(&b.0, b.1, b.2))
                    .then_with(|| a.0.name.cmp(&b.0.name))
            });
        }
    }

    let total = entries.len();
    let items = entries
        .into_iter()
        .skip(offset)
        .take(limit)
        .map(|(summary, _, _)| summary)
        .collect();
    ModListResponse {
        total,
        offset,
        limit,
        items,
        save_comparison: None,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum SortValue {
    Text(String),
    Number(i64),
}

impl PartialOrd for SortValue {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for SortValue {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        match (self, other) {
            (Self::Text(a), Self::Text(b)) => a.cmp(b),
            (Self::Number(a), Self::Number(b)) => a.cmp(b),
            (Self::Text(_), Self::Number(_)) => std::cmp::Ordering::Less,
            (Self::Number(_), Self::Text(_)) => std::cmp::Ordering::Greater,
        }
    }
}

fn prefilter_needle(item: &ListedMod, query: &ListQuery, needle: &str) -> bool {
    match query.field {
        SearchField::Name if !query.include_notes_in_name => {
            item.name().to_lowercase().contains(needle)
        }
        SearchField::PackageId => package_id_string(item).to_lowercase().contains(needle),
        SearchField::Authors => item
            .about
            .as_ref()
            .map(|about| about.authors.join(" ").to_lowercase().contains(needle))
            .unwrap_or(false),
        SearchField::Version => item
            .about
            .as_ref()
            .and_then(|about| about.mod_version.as_deref())
            .unwrap_or_default()
            .to_lowercase()
            .contains(needle),
        SearchField::PublishedFileId => item
            .published_file_id
            .as_deref()
            .unwrap_or_default()
            .to_lowercase()
            .contains(needle),
        SearchField::Name | SearchField::Notes | SearchField::Tags => true,
    }
}

fn matches_needle(
    item: &ListedMod,
    summary: &ModSummary,
    facts: &AuxFacts,
    field: SearchField,
    needle: &str,
    include_notes_in_name: bool,
) -> bool {
    if field == SearchField::Name && include_notes_in_name {
        return summary.name.to_lowercase().contains(needle)
            || facts.notes.to_lowercase().contains(needle);
    }
    let haystack = match field {
        SearchField::Name => summary.name.to_lowercase(),
        SearchField::Notes => facts.notes.to_lowercase(),
        SearchField::Tags => summary.tags.join(" ").to_lowercase(),
        SearchField::PackageId => summary.package_id.to_lowercase(),
        SearchField::Authors => summary.authors.join(" ").to_lowercase(),
        SearchField::PublishedFileId => item
            .published_file_id
            .as_deref()
            .unwrap_or_default()
            .to_lowercase(),
        SearchField::Version => summary.version.to_lowercase(),
    };
    haystack.contains(needle)
}

fn matches_tags(
    tags: &[String],
    wanted: &[String],
    mode: TagMatchMode,
    include_no_tags: bool,
) -> bool {
    if wanted.is_empty() {
        return !include_no_tags || tags.is_empty();
    }
    let hit = match mode {
        TagMatchMode::Any => wanted.iter().any(|want| tags.iter().any(|tag| tag == want)),
        TagMatchMode::All => wanted.iter().all(|want| tags.iter().any(|tag| tag == want)),
    };
    hit || (include_no_tags && tags.is_empty())
}

/// 目录占用字节（递归；不跟随符号链接）。目录不存在返回 `None`。
fn dir_size(path: &Path) -> Option<u64> {
    let metadata = std::fs::symlink_metadata(path).ok()?;
    if !metadata.is_dir() {
        return Some(metadata.len());
    }
    let mut total: u64 = 0;
    let entries = std::fs::read_dir(path).ok()?;
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_dir() {
            total = total.saturating_add(dir_size(&entry.path()).unwrap_or(0));
        } else if file_type.is_file() {
            total = total.saturating_add(entry.metadata().map(|m| m.len()).unwrap_or(0));
        }
    }
    Some(total)
}

/// 详情：`ModSummary` + 描述 / 目录 / 依赖 / 被依赖等。`all` 用来解析依赖关系。
pub fn detail(
    item: &ListedMod,
    all: &[ListedMod],
    active: bool,
    dbs_dir: &Path,
    hint_options: &HintOptions,
    todds_converted: Option<ToddsConvertedEntry>,
    translation_locale: &str,
) -> ModDetail {
    let aux = AuxView::open(dbs_dir);
    let membership = aux
        .as_ref()
        .map(|view| AuxMembership::from_store(&view.store))
        .unwrap_or_default();
    let hints = HintView::load(dbs_dir, hint_options);
    let facts = aux
        .as_ref()
        .map(|view| view.facts(item))
        .unwrap_or_default();
    let extras = SummaryExtras {
        translation_locale,
        membership: &membership,
    };
    let summary = summarize(
        item,
        active,
        kind_of(item),
        &facts,
        &hints,
        todds_converted.as_ref(),
        &extras,
    );
    let replacement = if summary
        .warnings
        .iter()
        .any(|code| code == "use_this_instead")
    {
        hints
            .replacement_for(item)
            .map(|replacement| ReplacementHint {
                name: replacement.new_name.clone(),
                author: replacement.new_author.clone(),
                package_id: replacement.new_package_id.clone(),
                workshop_id: replacement.new_workshop_id.clone(),
                versions: replacement.new_versions.clone(),
            })
    } else {
        None
    };
    let about = item.about.as_ref();

    let published_file_id = item
        .published_file_id
        .clone()
        .filter(|value| !value.trim().is_empty());
    let steam_url = match &published_file_id {
        Some(pfid) => Some(format!(
            "https://steamcommunity.com/sharedfiles/filedetails/?id={pfid}"
        )),
        None => about
            .and_then(|a| a.url.clone())
            .filter(|url| !url.trim().is_empty()),
    };

    ModDetail {
        description: about
            .and_then(|a| a.description.clone())
            .unwrap_or_default(),
        folder: item
            .path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default(),
        steam_url,
        published_file_id,
        folder_size: dir_size(&item.path),
        last_touched: facts.last_touched,
        filesystem_modified: filesystem_modified(item),
        workshop_updated: facts.workshop_updated,
        notes: facts.notes.clone(),
        ignore_warnings: facts.ignore_warnings,
        dependencies: dependencies(item, all),
        dependents: dependents(item, all),
        preview_url: preview_data_url(&item.path),
        replacement,
        summary,
    }
}

/// 预览图内嵌上限：超过 4 MiB 的 `Preview.png` 不塞进详情 JSON，前端回落到占位图。
pub const MAX_PREVIEW_BYTES: usize = 4 * 1024 * 1024;

/// `About/Preview.png` → `data:<mime>;base64,...`；不存在 / 不可读 / 过大时返回 `None`。
///
/// 内嵌为 data URL 而不是新增媒体端点：详情 JSON 本来就是单模组按需拉取，
/// 且 `<img>` 没法带 `X-Riman-Token`，这样不削弱现有 token 鉴权面（H11 / H12）。
fn preview_data_url(dir: &Path) -> Option<String> {
    let path = riman_core::find_preview(dir, true)?;
    let metadata = std::fs::metadata(&path).ok()?;
    if metadata.len() == 0 || metadata.len() > MAX_PREVIEW_BYTES as u64 {
        return None;
    }
    let bytes = std::fs::read(&path).ok()?;
    if bytes.is_empty() || bytes.len() > MAX_PREVIEW_BYTES {
        return None;
    }
    Some(format!(
        "data:{};base64,{}",
        image_mime(&bytes),
        base64_encode(&bytes)
    ))
}

fn image_mime(bytes: &[u8]) -> &'static str {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]) {
        "image/png"
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        "image/jpeg"
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        "image/gif"
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        "image/webp"
    } else {
        "image/png"
    }
}

fn base64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = chunk.get(1).copied().map(u32::from);
        let b2 = chunk.get(2).copied().map(u32::from);
        let triple = (b0 << 16) | (b1.unwrap_or(0) << 8) | b2.unwrap_or(0);
        out.push(TABLE[((triple >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3f) as usize] as char);
        if b1.is_some() {
            out.push(TABLE[((triple >> 6) & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
        if b2.is_some() {
            out.push(TABLE[(triple & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

fn find_installed<'a>(all: &'a [ListedMod], package_id: &PackageId) -> Option<&'a ListedMod> {
    all.iter()
        .find(|candidate| candidate.package_id().is_some_and(|id| id == package_id))
}

fn dependencies(item: &ListedMod, all: &[ListedMod]) -> Vec<DependencyRef> {
    let Some(about) = &item.about else {
        return Vec::new();
    };
    about
        .rules
        .dependencies
        .iter()
        .map(|dependency| {
            let installed = find_installed(all, &dependency.package_id);
            let name = dependency
                .display_name
                .clone()
                .filter(|name| !name.trim().is_empty())
                .unwrap_or_else(|| dependency.package_id.as_str().to_string());
            DependencyRef {
                id: installed.map(|candidate| candidate.path_hash.clone()),
                name,
                package_id: dependency.package_id.as_str().to_string(),
                present: installed.is_some(),
            }
        })
        .collect()
}

fn dependents(item: &ListedMod, all: &[ListedMod]) -> Vec<DependencyRef> {
    let Some(target) = item.package_id() else {
        return Vec::new();
    };
    all.iter()
        .filter(|other| other.path_hash != item.path_hash)
        .filter(|other| {
            other.about.as_ref().is_some_and(|about| {
                about.rules.dependencies.iter().any(|dependency| {
                    &dependency.package_id == target
                        || dependency
                            .alternative_package_ids
                            .iter()
                            .any(|alternative| alternative == target)
                })
            })
        })
        .map(|other| DependencyRef {
            id: Some(other.path_hash.clone()),
            name: other.name().to_string(),
            package_id: package_id_string(other),
            present: true,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_encode_matches_rfc4648_vectors() {
        assert_eq!(base64_encode(b""), "");
        assert_eq!(base64_encode(b"f"), "Zg==");
        assert_eq!(base64_encode(b"fo"), "Zm8=");
        assert_eq!(base64_encode(b"foo"), "Zm9v");
        assert_eq!(base64_encode(b"foob"), "Zm9vYg==");
        assert_eq!(base64_encode(b"fooba"), "Zm9vYmE=");
        assert_eq!(base64_encode(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn preview_data_url_embeds_png_with_mime() {
        let root = std::env::temp_dir().join(format!(
            "riman-preview-url-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let about = root.join("About");
        std::fs::create_dir_all(&about).expect("建 About 目录");
        let png = [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 1, 2, 3];
        std::fs::write(about.join("Preview.png"), png).expect("写预览图");

        assert_eq!(
            preview_data_url(&root).as_deref(),
            Some("data:image/png;base64,iVBORw0KGgoBAgM=")
        );

        std::fs::remove_dir_all(&root).ok();
        assert!(preview_data_url(&root).is_none());
    }
}
