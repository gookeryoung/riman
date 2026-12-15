//! golden 语料回归（ADR 0003 P1 / H7）。
//!
//! 语料由 `scripts/export-sort-golden.py` 调用 Python 原版生成，字段说明见 S0003 §7。
//! 这里只负责重放与比对：逐条一致，或（存在 `tie_groups` 时）组内可换序但必须满足规则。

mod common;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use rimsort_core::mods::{AboutXml, ListedMod, ModDependency, ModType, PackageId, Rules};
use rimsort_core::sort::{ExternalRule, SortAlgorithm, SortError, SortOptions, Sorter};

#[derive(serde::Deserialize)]
struct GoldenCase {
    name: String,
    algorithm: String,
    #[serde(default)]
    options: GoldenOptions,
    mods: Vec<GoldenMod>,
    active: Vec<String>,
    expected: Vec<String>,
    #[serde(default)]
    tie_groups: Vec<Vec<String>>,
    #[serde(default)]
    expect_error: Option<String>,
    python_version: String,
    #[serde(default)]
    generated_by: String,
    #[serde(default)]
    baseline_commit: String,
}

#[derive(serde::Deserialize)]
struct GoldenOptions {
    #[serde(default)]
    use_moddependencies_as_load_these_before: bool,
    #[serde(default = "default_true")]
    use_alternative_package_ids: bool,
}

impl Default for GoldenOptions {
    fn default() -> Self {
        Self {
            use_moddependencies_as_load_these_before: false,
            use_alternative_package_ids: true,
        }
    }
}

fn default_true() -> bool {
    true
}

#[derive(serde::Deserialize)]
struct GoldenMod {
    path: String,
    package_id: String,
    name: String,
    #[serde(default)]
    rules: GoldenRuleSets,
}

#[derive(serde::Deserialize, Default)]
struct GoldenRuleSets {
    #[serde(default)]
    about: GoldenAbout,
    #[serde(default)]
    community: GoldenExternal,
    #[serde(default)]
    user: GoldenExternal,
}

#[derive(serde::Deserialize, Default)]
struct GoldenAbout {
    #[serde(default)]
    load_after: Vec<String>,
    #[serde(default)]
    load_before: Vec<String>,
    #[serde(default)]
    incompatible_with: Vec<String>,
    #[serde(default)]
    dependencies: Vec<GoldenDependency>,
}

#[derive(serde::Deserialize, Default)]
struct GoldenExternal {
    #[serde(default)]
    load_after: Vec<String>,
    #[serde(default)]
    load_before: Vec<String>,
    #[serde(default)]
    load_top: bool,
    #[serde(default)]
    load_bottom: bool,
}

#[derive(serde::Deserialize)]
struct GoldenDependency {
    package_id: String,
    #[serde(default)]
    alternative_ids: Vec<String>,
}

#[test]
fn golden_corpus_matches_python_baseline() {
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/golden");
    let mut files: Vec<PathBuf> = fs::read_dir(&directory)
        .unwrap_or_else(|error| panic!("读不到语料目录 {}: {error}", directory.display()))
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
        .collect();
    files.sort();
    assert!(
        files.len() >= 20,
        "语料太少（{} 份）：应当是导出器漏跑，而不是手工删文件",
        files.len()
    );

    let mut failures: Vec<String> = Vec::new();
    for file in &files {
        if let Err(message) = run_case(file) {
            failures.push(format!(
                "{}: {message}",
                file.file_name().unwrap_or_default().to_string_lossy()
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "{} 份语料不匹配：\n{}",
        failures.len(),
        failures.join("\n")
    );
}

fn run_case(file: &Path) -> Result<(), String> {
    let text = fs::read_to_string(file).map_err(|error| format!("读文件失败：{error}"))?;
    let case: GoldenCase =
        serde_json::from_str(&text).map_err(|error| format!("JSON 解析失败：{error}"))?;

    if case.python_version.is_empty() {
        return Err("缺少 python_version：语料来源不可追溯".into());
    }
    if case.generated_by.is_empty() {
        return Err("缺少 generated_by：语料不是导出器产物".into());
    }
    if case.baseline_commit.is_empty() {
        return Err("缺少 baseline_commit：对不上导出时的 Python 版本".into());
    }
    if case.name.is_empty() {
        return Err("缺少 name".into());
    }

    let mods: Vec<ListedMod> = case.mods.iter().map(build_mod).collect();
    let active: std::collections::BTreeSet<PathBuf> =
        case.active.iter().map(PathBuf::from).collect();
    let algorithm = match case.algorithm.as_str() {
        "topological" => SortAlgorithm::Topological,
        "alphabetical" => SortAlgorithm::Alphabetical,
        other => return Err(format!("未知算法 {other}")),
    };
    let options = SortOptions {
        use_moddependencies_as_load_these_before: case
            .options
            .use_moddependencies_as_load_these_before,
        use_alternative_package_ids: case.options.use_alternative_package_ids,
    };

    let community = build_external(&case.mods, |rules| &rules.community);
    let user = build_external(&case.mods, |rules| &rules.user);

    let result = Sorter::new(&mods, &active)
        .with_algorithm(algorithm)
        .with_options(options)
        .with_community_rules(&community)
        .with_user_rules(&user)
        .sort();

    if let Some(expected_error) = &case.expect_error {
        if expected_error != "cycle" {
            return Err(format!("未知的 expect_error：{expected_error}"));
        }
        return match result {
            Err(SortError::Cycle { cycles }) => {
                if cycles.is_empty() {
                    return Err("返回了 Cycle 但没有任何环".into());
                }
                for cycle in &cycles {
                    if cycle.len() < 2 || cycle.first() != cycle.last() {
                        return Err(format!("环没有闭合：{cycle:?}"));
                    }
                }
                Ok(())
            }
            Ok(_) => Err("期望报环，实际排序成功".into()),
        };
    }

    let result = result.map_err(|error| format!("排序失败：{error}"))?;
    let actual: Vec<String> = result
        .order
        .iter()
        .map(|path| common::normalize(path))
        .collect();

    compare_order(&case, &actual)?;
    check_rules(&case, &actual)?;
    Ok(())
}

fn compare_order(case: &GoldenCase, actual: &[String]) -> Result<(), String> {
    let expected = &case.expected;
    if actual.len() != expected.len() {
        return Err(format!(
            "长度不一致：期望 {} 条，实际 {} 条\nexpected={expected:?}\nactual={actual:?}",
            expected.len(),
            actual.len()
        ));
    }
    if case.tie_groups.is_empty() {
        if actual != expected.as_slice() {
            return Err(format!(
                "顺序不一致\nexpected={expected:?}\nactual={actual:?}"
            ));
        }
        return Ok(());
    }

    // tie_groups 用 packageId 描述，这里换成路径再比。
    let groups: Vec<Vec<String>> = case
        .tie_groups
        .iter()
        .map(|group| {
            group
                .iter()
                .filter_map(|package_id| {
                    case.mods
                        .iter()
                        .find(|module| module.package_id.eq_ignore_ascii_case(package_id))
                        .map(|module| module.path.clone())
                })
                .collect()
        })
        .collect();

    for (index, (left, right)) in actual.iter().zip(expected).enumerate() {
        if left == right {
            continue;
        }
        let left_group = groups.iter().position(|group| group.contains(left));
        let right_group = groups.iter().position(|group| group.contains(right));
        if left_group.is_none() || left_group != right_group {
            return Err(format!(
                "位置 {index}：{left} 与 {right} 不在同一个 tie 组\nactual={actual:?}"
            ));
        }
    }
    Ok(())
}

fn check_rules(case: &GoldenCase, order: &[String]) -> Result<(), String> {
    let mut position: BTreeMap<String, usize> = BTreeMap::new();
    for (index, path) in order.iter().enumerate() {
        if let Some(module) = case.mods.iter().find(|module| &module.path == path) {
            position.insert(module.package_id.to_lowercase(), index);
        }
    }

    for module in &case.mods {
        let Some(&owner) = position.get(&module.package_id.to_lowercase()) else {
            continue;
        };
        let mut after: Vec<&str> = module
            .rules
            .about
            .load_after
            .iter()
            .map(String::as_str)
            .collect();
        after.extend(module.rules.community.load_after.iter().map(String::as_str));
        after.extend(module.rules.user.load_after.iter().map(String::as_str));
        // 推断边不参与满足性校验：它与显式规则冲突时会被有意丢弃（ADR 0003 D7），
        // 强求它成立会把「丢弃冲突边」判成回归。推断行为由 expected 逐条比对覆盖。
        for dependency in after {
            if let Some(&dependency_position) = position.get(&dependency.to_lowercase())
                && dependency_position >= owner
            {
                return Err(format!(
                    "规则不满足：{} 应加载在 {dependency} 之后\norder={order:?}",
                    module.package_id
                ));
            }
        }

        let mut before: Vec<&str> = module
            .rules
            .about
            .load_before
            .iter()
            .map(String::as_str)
            .collect();
        before.extend(
            module
                .rules
                .community
                .load_before
                .iter()
                .map(String::as_str),
        );
        before.extend(module.rules.user.load_before.iter().map(String::as_str));
        for target in before {
            if let Some(&target_position) = position.get(&target.to_lowercase())
                && owner >= target_position
            {
                return Err(format!(
                    "规则不满足：{} 应加载在 {target} 之前\norder={order:?}",
                    module.package_id
                ));
            }
        }
    }

    Ok(())
}

fn build_mod(entry: &GoldenMod) -> ListedMod {
    ListedMod {
        path: PathBuf::from(&entry.path),
        path_hash: format!("hash:{}", entry.path),
        mod_type: ModType::Local,
        published_file_id: None,
        about: Some(AboutXml {
            package_id: PackageId::new(&entry.package_id),
            name: entry.name.clone(),
            authors: Vec::new(),
            mod_version: None,
            supported_versions: Vec::new(),
            url: None,
            description: None,
            mod_icon_path: None,
            rules: Rules {
                load_after: build_ids(&entry.rules.about.load_after),
                load_before: build_ids(&entry.rules.about.load_before),
                incompatible_with: build_ids(&entry.rules.about.incompatible_with),
                dependencies: build_dependencies(&entry.rules.about.dependencies),
            },
        }),
        valid: true,
        invalid_reason: None,
    }
}

fn build_external(
    mods: &[GoldenMod],
    rules: impl Fn(&GoldenRuleSets) -> &GoldenExternal,
) -> BTreeMap<PackageId, ExternalRule> {
    mods.iter()
        .map(|module| {
            let external = rules(&module.rules);
            (
                PackageId::new(&module.package_id),
                ExternalRule {
                    load_after: build_ids(&external.load_after).into_iter().collect(),
                    load_before: build_ids(&external.load_before).into_iter().collect(),
                    load_top: external.load_top,
                    load_bottom: external.load_bottom,
                    dependencies: Vec::new(),
                },
            )
        })
        .collect()
}

fn build_ids(ids: &[String]) -> Vec<PackageId> {
    ids.iter().map(PackageId::new).collect()
}

fn build_dependencies(dependencies: &[GoldenDependency]) -> Vec<ModDependency> {
    dependencies
        .iter()
        .map(|dependency| ModDependency {
            package_id: PackageId::new(&dependency.package_id),
            display_name: Some(dependency.package_id.clone()),
            workshop_url: None,
            alternative_package_ids: build_ids(&dependency.alternative_ids),
        })
        .collect()
}
