//! About.xml 映射：基础字段 → 版本分支覆盖 → 规则与依赖。
//!
//! 语义对齐 Python 版 `app/models/metadata/metadata_factory.py`：
//! `_parse_basic` / `_parse_optional` / `create_base_rules`。
//! `*ByVersion` 是**非叠加**覆盖：命中后整段替换基础值，`forceLoad*` 例外，永远追加
//! （ADR 0002 D6）。

use crate::db::dlc_by_package_id;
use crate::xml::XmlNode;

use super::model::{AboutXml, InvalidReason, ModDependency, Rules};
use super::package_id::PackageId;

/// 解析参数：目标游戏版本与「是否让 ByVersion 覆盖基础字段」。
#[derive(Debug, Clone)]
pub struct AboutOptions {
    /// 形如 `1.5` 或 `1.5.4104`；只用到前两段。
    pub target_version: String,
    pub prefer_versioned: bool,
}

impl Default for AboutOptions {
    fn default() -> Self {
        Self {
            target_version: "1.5".to_string(),
            prefer_versioned: true,
        }
    }
}

impl AboutOptions {
    pub fn new(target_version: impl Into<String>) -> Self {
        Self {
            target_version: target_version.into(),
            ..Self::default()
        }
    }
}

/// 解析结果：模型 + 无效原因（有原因时 `valid = false`）。
#[derive(Debug, Clone)]
pub struct ParsedAbout {
    pub about: AboutXml,
    pub invalid: Option<InvalidReason>,
}

/// 描述只保留前 256 KB（ADR 0002 §边界与例外）。
///
/// 个别模组的描述有数 MB，整份留在内存里换不来任何列表价值，2000 个模组时会
/// 直接顶穿内存预算。截断按字符边界做，不产生半个 UTF-8 字符。
const MAX_DESCRIPTION_BYTES: usize = 256 * 1024;

fn clamp_description(text: &str) -> String {
    if text.len() <= MAX_DESCRIPTION_BYTES {
        return text.to_string();
    }
    let mut end = MAX_DESCRIPTION_BYTES;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    tracing::warn!(
        bytes = text.len(),
        kept = end,
        "About.xml 描述超过 256 KB，已截断供 UI 展示"
    );
    text[..end].to_string()
}

/// 把 `<ModMetaData>` 根节点映射成 [`AboutXml`]。
pub fn parse(root: &XmlNode, opts: &AboutOptions) -> ParsedAbout {
    let package_id = match root.child_text("packageId") {
        Some(raw) => PackageId::new(raw),
        None => PackageId::missing(),
    };
    let invalid = package_id
        .is_missing()
        .then_some(InvalidReason::MissingPackageId);

    // 官方本体 / DLC 的 About.xml 没有 <name> / <description>：先回落到官方元数据里的
    // 显示名与描述，未知 packageId 再回落到 packageId（对齐 Python `_parse_basic`）。
    let dlc = dlc_by_package_id(package_id.as_str());
    let name = root
        .child_text("name")
        .map(str::to_string)
        .or_else(|| dlc.map(|meta| meta.name.to_string()))
        .unwrap_or_else(|| package_id.as_str().to_string());

    let mut authors: Vec<String> = Vec::new();
    if let Some(author) = root.child_text("author") {
        authors.push(author.to_string());
    }
    authors.extend(
        root.child_list_items("authors")
            .into_iter()
            .map(str::to_string),
    );

    let supported_versions: Vec<String> = root
        .child_list_items("supportedVersions")
        .into_iter()
        .map(str::to_string)
        .collect();

    let mut description = root
        .child_text("description")
        .map(clamp_description)
        .or_else(|| dlc.map(|meta| meta.description.to_string()));
    if let Some(node) = root.child("descriptionsByVersion")
        && let Some(matched) = match_version(node, &opts.target_version)
    {
        let text = matched.text.trim();
        if !text.is_empty() {
            description = Some(clamp_description(text));
        }
    }

    let rules = Rules {
        load_after: load_ids(root, "loadAfter", "forceLoadAfter", opts),
        load_before: load_ids(root, "loadBefore", "forceLoadBefore", opts),
        incompatible_with: load_ids(root, "incompatibleWith", "", opts),
        dependencies: dependencies(root, opts),
    };

    ParsedAbout {
        about: AboutXml {
            package_id,
            name,
            authors,
            mod_version: root.child_text("modVersion").map(str::to_string),
            supported_versions,
            url: root.child_text("url").map(str::to_string),
            description,
            mod_icon_path: root.child_text("modIconPath").map(str::to_string),
            rules,
        },
        invalid,
    }
}

/// 按 `v<major>.<minor>` → `<major>.<minor>` → 前缀匹配的顺序找版本分支。
///
/// 与 Python 版 `_match_byversion_raw` 一致：前缀匹配只认 `v` 开头的键，
/// 所以 `v1.5.4104` 会命中，而 `1.5.3` 不会。
fn match_version<'a>(container: &'a XmlNode, target_version: &str) -> Option<&'a XmlNode> {
    let mut parts = target_version.split('.');
    let major = parts.next()?.trim();
    let minor = parts.next()?.trim();
    if major.is_empty() || minor.is_empty() {
        return None;
    }

    let prefixed = format!("v{major}.{minor}");
    let bare = format!("{major}.{minor}");

    if let Some(node) = container.child(&prefixed) {
        return Some(node);
    }
    if let Some(node) = container.child(&bare) {
        return Some(node);
    }
    container
        .children
        .iter()
        .find(|child| child.name.starts_with(&prefixed))
}

/// `loadAfter` / `loadBefore` / `incompatibleWith` 的合并口径。
///
/// `force_key` 为空时表示该字段没有 force 变体（`incompatibleWith`）。
fn load_ids(
    container: &XmlNode,
    key: &str,
    force_key: &str,
    opts: &AboutOptions,
) -> Vec<PackageId> {
    let mut ids: Vec<PackageId> = container
        .child_list_items(key)
        .into_iter()
        .map(PackageId::new)
        .collect();

    if opts.prefer_versioned
        && let Some(node) = container.child(&format!("{key}ByVersion"))
        && let Some(matched) = match_version(node, &opts.target_version)
    {
        ids = matched
            .list_items()
            .into_iter()
            .map(PackageId::new)
            .collect();
    }

    // forceLoad* 不受 prefer_versioned 影响，永远追加。
    if !force_key.is_empty() {
        ids.extend(
            container
                .child_list_items(force_key)
                .into_iter()
                .map(PackageId::new),
        );
    }

    dedupe(ids)
}

fn dependencies(container: &XmlNode, opts: &AboutOptions) -> Vec<ModDependency> {
    let Some(node) = container.child("modDependencies") else {
        return Vec::new();
    };
    let mut items: Vec<&XmlNode> = node.children.iter().filter(|c| c.name == "li").collect();

    if opts.prefer_versioned
        && let Some(by_version) = container.child("modDependenciesByVersion")
        && let Some(matched) = match_version(by_version, &opts.target_version)
    {
        items = matched.children.iter().filter(|c| c.name == "li").collect();
    }

    let mut deps: Vec<ModDependency> = Vec::new();
    for item in items {
        // `<li IsNull="True" />` 是作者留的空位，跳过而不是当成缺 packageId 的依赖。
        if item
            .attrs
            .iter()
            .any(|(k, v)| k.eq_ignore_ascii_case("isNull") && v.eq_ignore_ascii_case("true"))
        {
            continue;
        }
        let Some(package_id) = item.child_text("packageId") else {
            continue;
        };
        let package_id = PackageId::new(package_id);
        if deps.iter().any(|d| d.package_id == package_id) {
            continue;
        }
        deps.push(ModDependency {
            display_name: item.child_text("displayName").map(str::to_string),
            workshop_url: item.child_text("workshopUrl").map(str::to_string),
            alternative_package_ids: item
                .child_list_items("alternativePackageIds")
                .into_iter()
                .map(PackageId::new)
                .filter(|id| !id.as_str().is_empty())
                .collect(),
            package_id,
        });
    }
    deps
}

fn dedupe(ids: Vec<PackageId>) -> Vec<PackageId> {
    let mut out: Vec<PackageId> = Vec::with_capacity(ids.len());
    for id in ids {
        if !id.as_str().is_empty() && !out.contains(&id) {
            out.push(id);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xml;

    fn about(xml_text: &str, opts: &AboutOptions) -> ParsedAbout {
        let root =
            xml::parse(xml_text.as_bytes(), std::path::Path::new("About.xml")).expect("解析");
        parse(&root, opts)
    }

    #[test]
    fn parses_basic_fields_and_authors() {
        let parsed = about(
            r#"<ModMetaData>
                 <packageId>Bob.Tools</packageId>
                 <name>工具</name>
                 <author>Bob</author>
                 <authors><li>Alice</li><li>Carol</li></authors>
                 <modVersion>1.2.3</modVersion>
                 <supportedVersions><li>1.4</li><li>1.5</li></supportedVersions>
                 <url>https://example.invalid/mod</url>
                 <description>说明</description>
               </ModMetaData>"#,
            &AboutOptions::default(),
        );
        let about = parsed.about;
        assert!(parsed.invalid.is_none());
        assert_eq!(about.package_id.as_str(), "Bob.Tools");
        assert_eq!(about.name, "工具");
        assert_eq!(about.authors, vec!["Bob", "Alice", "Carol"]);
        assert_eq!(about.mod_version.as_deref(), Some("1.2.3"));
        assert_eq!(about.supported_versions, vec!["1.4", "1.5"]);
        assert_eq!(about.description.as_deref(), Some("说明"));
    }

    #[test]
    fn missing_package_id_is_invalid_but_keeps_entry() {
        let parsed = about(
            "<ModMetaData><name>无 id</name></ModMetaData>",
            &AboutOptions::default(),
        );
        assert_eq!(parsed.invalid, Some(InvalidReason::MissingPackageId));
        assert!(parsed.about.package_id.is_missing());
        assert_eq!(parsed.about.name, "无 id");
    }

    #[test]
    fn name_and_description_fall_back_to_official_dlc_metadata() {
        let parsed = about(
            "<ModMetaData><packageId>Ludeon.RimWorld.Anomaly</packageId></ModMetaData>",
            &AboutOptions::default(),
        );
        assert_eq!(parsed.about.name, "RimWorld - Anomaly");
        assert_eq!(parsed.about.description.as_deref(), Some("DLC #4"));
        assert!(parsed.invalid.is_none());

        let lower = about(
            "<ModMetaData><packageId>ludeon.rimworld</packageId></ModMetaData>",
            &AboutOptions::default(),
        );
        assert_eq!(lower.about.name, "RimWorld");
        assert_eq!(lower.about.description.as_deref(), Some("Base game"));
    }

    #[test]
    fn name_falls_back_to_package_id_for_unknown_mods() {
        let parsed = about(
            "<ModMetaData><packageId>someone.unknown.mod</packageId></ModMetaData>",
            &AboutOptions::default(),
        );
        assert_eq!(parsed.about.name, "someone.unknown.mod");
        assert_eq!(parsed.about.description, None);
        assert!(parsed.invalid.is_none());
    }

    #[test]
    fn by_version_replaces_base_list() {
        let xml_text = r#"<ModMetaData>
            <packageId>a.b</packageId>
            <loadAfter><li>base.one</li></loadAfter>
            <loadAfterByVersion>
              <v1.5><li>v15.one</li><li>v15.two</li></v1.5>
            </loadAfterByVersion>
        </ModMetaData>"#;
        let parsed = about(xml_text, &AboutOptions::new("1.5.4104"));
        let ids: Vec<_> = parsed
            .about
            .rules
            .load_after
            .iter()
            .map(PackageId::as_str)
            .collect();
        assert_eq!(ids, vec!["v15.one", "v15.two"], "命中版本分支后应整段替换");
    }

    #[test]
    fn by_version_ignored_when_disabled() {
        let xml_text = r#"<ModMetaData>
            <packageId>a.b</packageId>
            <loadAfter><li>base.one</li></loadAfter>
            <loadAfterByVersion><v1.5><li>v15.one</li></v1.5></loadAfterByVersion>
        </ModMetaData>"#;
        let mut opts = AboutOptions::new("1.5");
        opts.prefer_versioned = false;
        let parsed = about(xml_text, &opts);
        let ids: Vec<_> = parsed
            .about
            .rules
            .load_after
            .iter()
            .map(PackageId::as_str)
            .collect();
        assert_eq!(ids, vec!["base.one"]);
    }

    #[test]
    fn force_load_after_is_always_appended() {
        let xml_text = r#"<ModMetaData>
            <packageId>a.b</packageId>
            <loadAfter><li>base.one</li></loadAfter>
            <loadAfterByVersion><v1.5><li>v15.one</li></v1.5></loadAfterByVersion>
            <forceLoadAfter><li>forced</li></forceLoadAfter>
        </ModMetaData>"#;
        let parsed = about(xml_text, &AboutOptions::new("1.5"));
        let ids: Vec<_> = parsed
            .about
            .rules
            .load_after
            .iter()
            .map(PackageId::as_str)
            .collect();
        assert_eq!(ids, vec!["v15.one", "forced"]);
    }

    #[test]
    fn by_version_prefix_matches_patch_version_key() {
        let xml_text = r#"<ModMetaData>
            <packageId>a.b</packageId>
            <loadBeforeByVersion><v1.5.4104><li>x.y</li></v1.5.4104></loadBeforeByVersion>
        </ModMetaData>"#;
        let parsed = about(xml_text, &AboutOptions::new("1.5.4104"));
        assert_eq!(parsed.about.rules.load_before.len(), 1);
    }

    #[test]
    fn dependencies_include_alternatives_and_skip_null_entries() {
        let xml_text = r#"<ModMetaData>
            <packageId>a.b</packageId>
            <modDependencies>
              <li>
                <packageId>req.one</packageId>
                <displayName>One</displayName>
                <workshopUrl>https://example.invalid/1</workshopUrl>
                <alternativePackageIds><li>req.alt</li></alternativePackageIds>
              </li>
              <li IsNull="True" />
            </modDependencies>
        </ModMetaData>"#;
        let parsed = about(xml_text, &AboutOptions::default());
        let deps = parsed.about.rules.dependencies;
        assert_eq!(deps.len(), 1);
        assert_eq!(deps[0].package_id.as_str(), "req.one");
        assert_eq!(deps[0].display_name.as_deref(), Some("One"));
        assert_eq!(
            deps[0]
                .alternative_package_ids
                .iter()
                .map(PackageId::as_str)
                .collect::<Vec<_>>(),
            vec!["req.alt"]
        );
    }

    #[test]
    fn incompatible_with_by_version_overrides_base() {
        let xml_text = r#"<ModMetaData>
            <packageId>a.b</packageId>
            <incompatibleWith><li>old.enemy</li></incompatibleWith>
            <incompatibleWithByVersion><v1.5><li>new.enemy</li></v1.5></incompatibleWithByVersion>
        </ModMetaData>"#;
        let parsed = about(xml_text, &AboutOptions::new("1.5"));
        let ids: Vec<_> = parsed
            .about
            .rules
            .incompatible_with
            .iter()
            .map(PackageId::as_str)
            .collect();
        assert_eq!(ids, vec!["new.enemy"]);
    }

    #[test]
    fn descriptions_by_version_override_description() {
        let xml_text = r#"<ModMetaData>
            <packageId>a.b</packageId>
            <description>基础</description>
            <descriptionsByVersion><v1.5>新版本说明</v1.5></descriptionsByVersion>
        </ModMetaData>"#;
        let parsed = about(xml_text, &AboutOptions::new("1.5"));
        assert_eq!(parsed.about.description.as_deref(), Some("新版本说明"));
    }

    #[test]
    fn load_after_dedupes_case_insensitively() {
        let xml_text = r#"<ModMetaData>
            <packageId>a.b</packageId>
            <loadAfter><li>dup.mod</li><li>DUP.Mod</li></loadAfter>
        </ModMetaData>"#;
        let parsed = about(xml_text, &AboutOptions::default());
        assert_eq!(parsed.about.rules.load_after.len(), 1);
    }

    #[test]
    fn description_is_truncated_to_the_ui_budget() {
        let long = "x".repeat(MAX_DESCRIPTION_BYTES + 1024);
        let xml_text = format!(
            "<ModMetaData><packageId>a.b</packageId><description>{long}</description></ModMetaData>"
        );
        let parsed = about(&xml_text, &AboutOptions::default());
        assert_eq!(
            parsed.about.description.expect("应有描述").len(),
            MAX_DESCRIPTION_BYTES
        );
    }

    #[test]
    fn truncation_keeps_utf8_boundaries() {
        let long = "字".repeat(MAX_DESCRIPTION_BYTES / 3 + 10);
        let xml_text = format!(
            "<ModMetaData><packageId>a.b</packageId><description>{long}</description></ModMetaData>"
        );
        let parsed = about(&xml_text, &AboutOptions::default());
        let description = parsed.about.description.expect("应有描述");
        assert!(description.len() <= MAX_DESCRIPTION_BYTES);
        assert!(
            description.chars().all(|ch| ch == '字'),
            "截断不得产生半个字符"
        );
    }
}
