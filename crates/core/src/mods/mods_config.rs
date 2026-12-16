//! `Config/ModsConfig.xml` 的读取与保真写回（ADR 0002 D3 / D4，H8）。
//!
//! RimWorld 只认这份文件的 `activeMods` 顺序。读取时保留每个 `<li>` 的原文与
//! 未知字段，未编辑的「读入→写回」逐字一致；一旦通过 [`ModsConfig::set_active_mods`]
//! 改写列表，条目统一写规范小写 packageId：RimWorld 自身保存的 `activeMods` 全为小写，
//! 且游戏的 `ModsConfig.SetActive` 用大小写敏感的 `Contains` 判重，混入 `Ludeon.RimWorld`
//! 这类原文大小写会被游戏再追加一份小写本体 / DLC（模组页报重复键）。
//!
//! 写盘统一走 [`crate::fs::atomic_write`]：临时文件 + rename，失败时旧文件完整
//! （H9）。

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::error::{CoreError, CoreResult};
use crate::fs::atomic_write;
use crate::xml::{self, XmlNode};

use super::package_id::PackageId;

/// `activeMods` / `knownExpansions` 里的一条。
///
/// `raw` 是解析时读到的原文（只去掉首尾空白），未编辑写回时原样使用；
/// `set_active_mods` 产生的条目 `raw` 取规范小写 `package_id.key()`；
/// `package_id` 负责不区分大小写的比较。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModEntry {
    package_id: PackageId,
    raw: String,
}

impl ModEntry {
    pub fn new(value: impl AsRef<str>) -> Self {
        let raw = value.as_ref().trim().to_string();
        let package_id = PackageId::new(&raw);
        Self { package_id, raw }
    }

    pub fn package_id(&self) -> &PackageId {
        &self.package_id
    }

    pub fn as_str(&self) -> &str {
        &self.raw
    }
}

impl From<&str> for ModEntry {
    fn from(value: &str) -> Self {
        Self::new(value)
    }
}

impl AsRef<str> for ModEntry {
    fn as_ref(&self) -> &str {
        &self.raw
    }
}

/// `ModsConfig.xml` 的模型。
///
/// 除了三个已知字段，原始树 `root` 也一直带着：未知元素（以及它们的顺序、属性）
/// 在写回时按原位置输出（ADR 0002 D5）。
#[derive(Debug, Clone)]
pub struct ModsConfig {
    version: String,
    active_mods: Vec<ModEntry>,
    known_expansions: Vec<ModEntry>,
    root: XmlNode,
}

impl ModsConfig {
    /// 新建一份空配置，用于首次生成 `ModsConfig.xml`。
    pub fn new(version: impl Into<String>) -> Self {
        let version = version.into();
        let mut root = XmlNode::new("ModsConfigData");
        let mut version_node = XmlNode::new("version");
        version_node.text.clone_from(&version);
        root.children.push(version_node);
        root.children.push(XmlNode::new("activeMods"));
        root.children.push(XmlNode::new("knownExpansions"));

        Self {
            version,
            active_mods: Vec::new(),
            known_expansions: Vec::new(),
            root,
        }
    }

    /// 从已读入的字节解析；`path` 只用于错误信息，不会被写入。
    pub fn parse(bytes: &[u8], path: &Path) -> CoreResult<Self> {
        let root = xml::parse(bytes, path)?;
        if !root.name.eq_ignore_ascii_case("ModsConfigData") {
            return Err(CoreError::xml(
                path,
                1,
                format!("根元素应为 <ModsConfigData>，实际为 <{}>", root.name),
            ));
        }

        let version = root
            .child_text("version")
            .ok_or_else(|| CoreError::MissingField {
                path: path.to_path_buf(),
                field: "version",
            })?
            .to_string();
        let active_mods = entry_list(&root, "activeMods", path)?;
        let known_expansions = entry_list(&root, "knownExpansions", path)?;

        Ok(Self {
            version,
            active_mods,
            known_expansions,
            root,
        })
    }

    pub fn from_file(path: &Path) -> CoreResult<Self> {
        let bytes = std::fs::read(path).map_err(|e| CoreError::io(path, e))?;
        Self::parse(&bytes, path)
    }

    pub fn version(&self) -> &str {
        &self.version
    }

    pub fn set_version(&mut self, version: impl Into<String>) {
        self.version = version.into();
    }

    pub fn active_mods(&self) -> &[ModEntry] {
        &self.active_mods
    }

    pub fn known_expansions(&self) -> &[ModEntry] {
        &self.known_expansions
    }

    /// 替换启用列表。空字符串会被忽略：写一个空的 `<li>` 只会让游戏读到坏条目。
    ///
    /// 条目统一存规范小写 packageId（`PackageId::key()`），与游戏及 Python 版一致；
    /// 解析进来但未调用本方法的原文仍按 `render()` 逐字保留。
    pub fn set_active_mods<I, S>(&mut self, mods: I)
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        self.active_mods = collect_entries(mods);
    }

    pub fn set_known_expansions<I, S>(&mut self, mods: I)
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        self.known_expansions = collect_entries(mods);
    }

    /// 未识别的顶层子元素（未知字段），按文档顺序返回。
    pub fn extra(&self) -> impl Iterator<Item = &XmlNode> {
        self.root
            .children
            .iter()
            .filter(|child| !is_known_field(&child.name))
    }

    /// 生成要写回文件的文本：显式声明、LF、两空格缩进（ADR 0002 D3）。
    ///
    /// 未编辑的配置与未知字段保持原文（读入→不改→写回与输入只差在缩进与声明
    /// 形式，ADR 0002 I1）；调用过 `set_active_mods` 后 `activeMods` 条目写规范小写。
    pub fn render(&self) -> String {
        let mut root = self.root.clone();

        if let Some(node) = child_mut(&mut root, "version")
            && node.text.trim() != self.version
        {
            node.text.clone_from(&self.version);
        }
        if let Some(node) = child_mut(&mut root, "activeMods") {
            sync_list(node, &self.active_mods);
        }
        if let Some(node) = child_mut(&mut root, "knownExpansions") {
            sync_list(node, &self.known_expansions);
        }

        xml::write::document(&root)
    }

    /// 原子写回目标文件（H9）。
    pub fn write_to(&self, path: &Path) -> CoreResult<()> {
        atomic_write(path, self.render().as_bytes())
    }

    /// 首次改写前先备份原文件，再原子写回（ADR 0002 §兼容与迁移）。
    ///
    /// 备份目录由调用方决定（数据目录下的 `backups/`）；原文件不存在时不产生备份。
    pub fn write_to_with_backup(&self, path: &Path, backup_dir: &Path) -> CoreResult<()> {
        if path.is_file() {
            let original = std::fs::read(path).map_err(|e| CoreError::io(path, e))?;
            let backup = unique_backup_path(backup_dir);
            atomic_write(&backup, &original)?;
        }
        self.write_to(path)
    }
}

fn entry_list(root: &XmlNode, field: &'static str, path: &Path) -> CoreResult<Vec<ModEntry>> {
    let node = root.child(field).ok_or_else(|| CoreError::MissingField {
        path: path.to_path_buf(),
        field,
    })?;
    Ok(node.list_items().into_iter().map(ModEntry::new).collect())
}

fn collect_entries<I, S>(mods: I) -> Vec<ModEntry>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    mods.into_iter()
        .map(|value| ModEntry::new(value))
        .filter(|entry| !entry.as_str().is_empty())
        .map(|entry| ModEntry::new(entry.package_id().key()))
        .collect()
}

fn is_known_field(name: &str) -> bool {
    name.eq_ignore_ascii_case("version")
        || name.eq_ignore_ascii_case("activeMods")
        || name.eq_ignore_ascii_case("knownExpansions")
}

fn child_mut<'a>(root: &'a mut XmlNode, name: &str) -> Option<&'a mut XmlNode> {
    root.children
        .iter_mut()
        .find(|child| child.name.eq_ignore_ascii_case(name))
}

/// 条目集合没变就整段不动；变了才重建 `<li>`，并把新条目放回原 `<li>` 的位置，
/// 避免把夹在中间的注释或未知元素挤到别处。
fn sync_list(node: &mut XmlNode, entries: &[ModEntry]) {
    let unchanged = {
        let current = node.list_items();
        current.len() == entries.len()
            && current
                .iter()
                .zip(entries)
                .all(|(left, right)| *left == right.as_str())
    };
    if unchanged {
        return;
    }

    let mut fresh: Vec<XmlNode> = entries
        .iter()
        .map(|entry| {
            let mut item = XmlNode::new("li");
            item.text.push_str(entry.as_str());
            item
        })
        .collect();

    match node.children.iter().position(|child| child.name == "li") {
        Some(index) => {
            node.children.retain(|child| child.name != "li");
            node.children.splice(index..index, fresh);
        }
        None => node.children.append(&mut fresh),
    }
}

fn unique_backup_path(dir: &Path) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let candidate = dir.join(format!("ModsConfig-{stamp}.xml"));
    if !candidate.exists() {
        return candidate;
    }
    for suffix in 1..1000 {
        let candidate = dir.join(format!("ModsConfig-{stamp}-{suffix}.xml"));
        if !candidate.exists() {
            return candidate;
        }
    }
    dir.join(format!("ModsConfig-{stamp}-overflow.xml"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n\
<ModsConfigData>\n\
\x20\x20<version>1.5.4104 rev435</version>\n\
\x20\x20<activeMods>\n\
\x20\x20\x20\x20<li>Ludeon.RimWorld</li>\n\
\x20\x20\x20\x20<li>brrainz.harmony</li>\n\
\x20\x20</activeMods>\n\
\x20\x20<knownExpansions>\n\
\x20\x20\x20\x20<li>ludeon.rimworld.royalty</li>\n\
\x20\x20</knownExpansions>\n\
\x20\x20<modListVersion>7</modListVersion>\n\
</ModsConfigData>\n";

    fn sample() -> ModsConfig {
        ModsConfig::parse(SAMPLE.as_bytes(), Path::new("ModsConfig.xml")).expect("解析应成功")
    }

    #[test]
    fn parses_fields_and_keeps_original_case() {
        let config = sample();
        assert_eq!(config.version(), "1.5.4104 rev435");
        assert_eq!(config.active_mods().len(), 2);
        assert_eq!(config.active_mods()[0].as_str(), "Ludeon.RimWorld");
        assert_eq!(
            config.active_mods()[0].package_id(),
            &PackageId::new("ludeon.rimworld")
        );
        assert_eq!(config.known_expansions().len(), 1);
        assert_eq!(config.extra().count(), 1, "未知字段应可见");
    }

    #[test]
    fn render_without_changes_reproduces_input() {
        assert_eq!(sample().render(), SAMPLE);
    }

    #[test]
    fn padded_entries_survive_roundtrip() {
        let xml = "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n\
<ModsConfigData>\n\
\x20\x20<version>1.5</version>\n\
\x20\x20<activeMods>\n\
\x20\x20\x20\x20<li>  Foo.Bar  </li>\n\
\x20\x20</activeMods>\n\
\x20\x20<knownExpansions/>\n\
</ModsConfigData>\n";
        let config = ModsConfig::parse(xml.as_bytes(), Path::new("padded.xml")).expect("解析");
        assert_eq!(config.render(), xml, "未编辑条目的空白与空元素形式都不该变");
    }

    #[test]
    fn reordering_writes_canonical_lowercase() {
        let mut config = sample();
        config.set_active_mods(["brrainz.harmony", "Ludeon.RimWorld"]);
        let rendered = config.render();
        assert!(
            rendered.contains("<li>ludeon.rimworld</li>"),
            "改写列表时条目应写成规范小写：{rendered}"
        );
        assert!(
            !rendered.contains("Ludeon.RimWorld"),
            "不得写回混合大小写，否则游戏会追加重复的本体 / DLC：{rendered}"
        );
        let harmony = rendered.find("brrainz.harmony").expect("harmony 存在");
        let ludeon = rendered.find("ludeon.rimworld").expect("ludeon 存在");
        assert!(harmony < ludeon, "顺序应已调换：{rendered}");
        assert!(rendered.contains("<modListVersion>7</modListVersion>"));
    }

    #[test]
    fn added_entries_are_written_trimmed_and_lowercase() {
        let mut config = sample();
        config.set_active_mods(["  New.Mod  "]);
        assert_eq!(config.active_mods()[0].as_str(), "new.mod");
        assert!(config.render().contains("<li>new.mod</li>"));
        assert!(!config.render().contains("Ludeon.RimWorld"));
    }

    #[test]
    fn missing_sections_are_reported() {
        let err = ModsConfig::parse(
            b"<ModsConfigData><version>1.5</version></ModsConfigData>",
            Path::new("x.xml"),
        )
        .expect_err("缺 activeMods 应报错");
        assert!(matches!(
            err,
            CoreError::MissingField {
                field: "activeMods",
                ..
            }
        ));
    }

    #[test]
    fn wrong_root_is_a_parse_error() {
        let err = ModsConfig::parse(
            b"<Settings><version>1.5</version></Settings>",
            Path::new("x.xml"),
        )
        .expect_err("根元素不对应报错");
        assert!(matches!(err, CoreError::Xml { line: 1, .. }));
    }
}
