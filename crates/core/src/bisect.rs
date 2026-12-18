//! 二分排查坏模组的会话状态机（ADR 0042 F8）。
//!
//! 纯函数：只做候选切分、依赖闭包、回答更新与结果收敛，不读写文件、不取时间。
//! 会话只存 `path_hash`，不落绝对路径（H12）。

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::error::{CoreError, CoreResult};
use crate::mods::{ListedMod, PackageId};
use crate::textures::is_official_mod;

pub const BISECT_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BisectAnswer {
    Persists,
    Gone,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BisectStatus {
    Active,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BisectOutcome {
    Single(String),
    Pair(String, String),
    Inconclusive(Vec<String>),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BisectRound {
    pub number: u32,
    pub disabled: Vec<String>,
    pub answer: Option<BisectAnswer>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BisectSession {
    pub schema_version: u32,
    pub session_id: String,
    pub instance_name: Option<String>,
    pub started_at: u64,
    pub updated_at: u64,
    pub original_active: Vec<String>,
    pub remaining: Vec<String>,
    pub test_active: Vec<String>,
    pub disabled: Vec<String>,
    pub history: Vec<BisectRound>,
    pub status: BisectStatus,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BisectStart {
    Session(BisectSession),
    Outcome(BisectOutcome),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BisectStep {
    Continue(BisectSession),
    Finished(BisectOutcome),
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum BisectError {
    #[error("没有可排查的激活模组")]
    NoCandidates,
}

/// 参与状态机的模组快照。`dependencies` 每项是一组「任一 provider 即满足」的 packageId。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BisectCandidate {
    pub path_hash: String,
    pub package_id: Option<PackageId>,
    pub valid: bool,
    pub official: bool,
    pub dependencies: Vec<Vec<PackageId>>,
}

impl BisectCandidate {
    pub fn from_listed(item: &ListedMod) -> Self {
        let dependencies = item
            .about
            .as_ref()
            .map(|about| {
                about
                    .rules
                    .dependencies
                    .iter()
                    .filter_map(|dep| {
                        let mut ids = vec![dep.package_id.clone()];
                        ids.extend(dep.alternative_package_ids.iter().cloned());
                        ids.retain(|id| !id.as_str().trim().is_empty());
                        if ids.is_empty() { None } else { Some(ids) }
                    })
                    .collect()
            })
            .unwrap_or_default();
        Self {
            path_hash: item.path_hash.clone(),
            package_id: item.package_id().cloned(),
            valid: item.valid,
            official: is_official_mod(item),
            dependencies,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BisectContext {
    pub active_order: Vec<String>,
    pub mods: Vec<BisectCandidate>,
}

impl BisectContext {
    fn by_hash(&self) -> HashMap<&str, &BisectCandidate> {
        let mut map = HashMap::with_capacity(self.mods.len());
        for item in &self.mods {
            map.entry(item.path_hash.as_str()).or_insert(item);
        }
        map
    }
}

/// 读取会话文件：缺失、损坏、未知版本（或非 active 状态）都视为无会话，且不改动文件。
pub fn read_session_file(path: &Path) -> Option<BisectSession> {
    let bytes = std::fs::read(path).ok()?;
    let session: BisectSession = serde_json::from_slice(&bytes).ok()?;
    if session.schema_version != BISECT_SCHEMA_VERSION
        || !matches!(session.status, BisectStatus::Active)
        || session.session_id.trim().is_empty()
    {
        return None;
    }
    Some(session)
}

/// 原子写会话文件（同目录临时文件 + rename）；失败时旧文件保持原样。
pub fn save_session_file(path: &Path, session: &BisectSession) -> CoreResult<()> {
    let bytes = serde_json::to_vec(session).map_err(|error| {
        CoreError::io(
            path,
            std::io::Error::new(std::io::ErrorKind::InvalidData, error),
        )
    })?;
    crate::fs::atomic_write(path, &bytes)
}

/// 删除会话文件；文件已不存在时视为成功。
pub fn remove_session_file(path: &Path) -> CoreResult<()> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(CoreError::io(path, error)),
    }
}

fn is_eligible(candidate: &BisectCandidate) -> bool {
    candidate.valid && !candidate.official && !candidate.path_hash.is_empty()
}

/// 开始会话：候选为激活列表中有效且非官方的模组；0 个返回错误，1 个直接返回 single。
pub fn start_bisect(
    session_id: impl Into<String>,
    instance_name: Option<String>,
    ctx: &BisectContext,
    now: u64,
) -> Result<BisectStart, BisectError> {
    let by_hash = ctx.by_hash();
    let mut seen = HashSet::new();
    let original_active: Vec<String> = ctx
        .active_order
        .iter()
        .filter(|hash| seen.insert((*hash).clone()))
        .cloned()
        .collect();
    let candidates: Vec<String> = original_active
        .iter()
        .filter(|hash| {
            by_hash
                .get(hash.as_str())
                .is_some_and(|candidate| is_eligible(candidate))
        })
        .cloned()
        .collect();
    match candidates.len() {
        0 => return Err(BisectError::NoCandidates),
        1 => {
            return Ok(BisectStart::Outcome(BisectOutcome::Single(
                candidates[0].clone(),
            )));
        }
        _ => {}
    }
    let Some((disabled, test_active)) = plan_round(ctx, &by_hash, &original_active, &candidates)
    else {
        return Ok(BisectStart::Outcome(BisectOutcome::Inconclusive(
            candidates,
        )));
    };
    let session = BisectSession {
        schema_version: BISECT_SCHEMA_VERSION,
        session_id: session_id.into(),
        instance_name,
        started_at: now,
        updated_at: now,
        original_active,
        remaining: candidates,
        test_active,
        disabled,
        history: Vec::new(),
        status: BisectStatus::Active,
    };
    Ok(BisectStart::Session(session))
}

/// 处理一轮用户回答，返回继续的会话或最终结果（调用方负责在最终结果时恢复原列表）。
pub fn answer_bisect(
    session: &BisectSession,
    ctx: &BisectContext,
    answer: BisectAnswer,
    now: u64,
) -> BisectStep {
    let by_hash = ctx.by_hash();
    let disabled_set: BTreeSet<String> = session.disabled.iter().cloned().collect();
    let remaining: Vec<String> = match answer {
        BisectAnswer::Gone => session
            .remaining
            .iter()
            .filter(|hash| disabled_set.contains(*hash))
            .cloned()
            .collect(),
        BisectAnswer::Persists => session
            .remaining
            .iter()
            .filter(|hash| !disabled_set.contains(*hash))
            .cloned()
            .collect(),
    };
    let mut history = session.history.clone();
    history.push(BisectRound {
        number: u32::try_from(history.len())
            .unwrap_or(u32::MAX)
            .saturating_add(1),
        disabled: session.disabled.clone(),
        answer: Some(answer),
    });
    match remaining.len() {
        0 => return BisectStep::Finished(BisectOutcome::Inconclusive(Vec::new())),
        1 => return BisectStep::Finished(BisectOutcome::Single(remaining[0].clone())),
        2 => {
            return BisectStep::Finished(BisectOutcome::Pair(
                remaining[0].clone(),
                remaining[1].clone(),
            ));
        }
        _ => {}
    }
    let Some((disabled, test_active)) =
        plan_round(ctx, &by_hash, &session.original_active, &remaining)
    else {
        return BisectStep::Finished(BisectOutcome::Inconclusive(remaining));
    };
    BisectStep::Continue(BisectSession {
        schema_version: BISECT_SCHEMA_VERSION,
        session_id: session.session_id.clone(),
        instance_name: session.instance_name.clone(),
        started_at: session.started_at,
        updated_at: now,
        original_active: session.original_active.clone(),
        remaining,
        test_active,
        disabled,
        history,
        status: BisectStatus::Active,
    })
}

/// 对 `original_active` 中的每个可禁用候选，预计算其在「禁用闭包」里需要满足的依赖组。
fn build_dep_groups(
    _ctx: &BisectContext,
    by_hash: &HashMap<&str, &BisectCandidate>,
    original_active: &[String],
) -> HashMap<String, Vec<Vec<String>>> {
    let active_candidates: Vec<&BisectCandidate> = original_active
        .iter()
        .filter_map(|hash| by_hash.get(hash.as_str()).copied())
        .collect();
    let eligible: BTreeSet<&str> = active_candidates
        .iter()
        .filter(|item| is_eligible(item))
        .map(|item| item.path_hash.as_str())
        .collect();
    let mut groups = HashMap::new();
    for candidate in &active_candidates {
        if !eligible.contains(candidate.path_hash.as_str()) {
            continue;
        }
        let mut candidate_groups = Vec::new();
        for dep_ids in &candidate.dependencies {
            let keys: BTreeSet<String> = dep_ids
                .iter()
                .map(|id| id.key().to_string())
                .filter(|key| !key.is_empty())
                .collect();
            if keys.is_empty() {
                continue;
            }
            let providers: Vec<&BisectCandidate> = active_candidates
                .iter()
                .filter(|provider| {
                    provider
                        .package_id
                        .as_ref()
                        .is_some_and(|id| keys.contains(id.key()))
                })
                .copied()
                .collect();
            if providers.is_empty() {
                // 原本就缺依赖，不参与禁用闭包。
                continue;
            }
            if providers
                .iter()
                .any(|provider| !eligible.contains(provider.path_hash.as_str()))
            {
                // 官方 / 无效 / 不可禁用的 provider 永远保留，依赖始终满足。
                continue;
            }
            candidate_groups.push(
                providers
                    .iter()
                    .map(|provider| provider.path_hash.clone())
                    .collect::<Vec<_>>(),
            );
        }
        if !candidate_groups.is_empty() {
            groups.insert(candidate.path_hash.clone(), candidate_groups);
        }
    }
    groups
}

fn disable_closure(
    seed: &BTreeSet<String>,
    groups: &HashMap<String, Vec<Vec<String>>>,
) -> BTreeSet<String> {
    let mut disabled = seed.clone();
    loop {
        let mut changed = false;
        for (path_hash, dep_groups) in groups {
            if disabled.contains(path_hash) {
                continue;
            }
            let blocked = dep_groups
                .iter()
                .any(|providers| providers.iter().all(|provider| disabled.contains(provider)));
            if blocked {
                disabled.insert(path_hash.clone());
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    disabled
}

/// 在依赖闭合约束下尝试后缀切分；无可行切点返回 `None`（循环依赖导致不可拆）。
fn plan_round(
    ctx: &BisectContext,
    by_hash: &HashMap<&str, &BisectCandidate>,
    original_active: &[String],
    remaining: &[String],
) -> Option<(Vec<String>, Vec<String>)> {
    let n = remaining.len();
    if n < 2 {
        return None;
    }
    let groups = build_dep_groups(ctx, by_hash, original_active);
    let mut best: Option<(usize, usize, BTreeSet<String>)> = None;
    for cut in 1..n {
        let seed: BTreeSet<String> = remaining[cut..].iter().cloned().collect();
        let disabled = disable_closure(&seed, &groups);
        let count = remaining
            .iter()
            .filter(|hash| disabled.contains(*hash))
            .count();
        if count == 0 || count >= n {
            continue;
        }
        let distance = (count * 2).abs_diff(n);
        let better = match &best {
            None => true,
            Some((best_distance, best_cut, _)) => {
                distance < *best_distance || (distance == *best_distance && cut > *best_cut)
            }
        };
        if better {
            best = Some((distance, cut, disabled));
        }
    }
    let (_, _, disabled) = best?;
    let disabled_list = original_active
        .iter()
        .filter(|hash| disabled.contains(*hash))
        .cloned()
        .collect();
    let test_active = original_active
        .iter()
        .filter(|hash| !disabled.contains(*hash))
        .cloned()
        .collect();
    Some((disabled_list, test_active))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cand(
        hash: &str,
        package: Option<&str>,
        official: bool,
        deps: &[&[&str]],
    ) -> BisectCandidate {
        BisectCandidate {
            path_hash: hash.to_string(),
            package_id: package.map(PackageId::new),
            valid: true,
            official,
            dependencies: deps
                .iter()
                .map(|group| group.iter().map(|id| PackageId::new(*id)).collect())
                .collect(),
        }
    }

    fn ctx(active: &[&str], mods: Vec<BisectCandidate>) -> BisectContext {
        BisectContext {
            active_order: active.iter().map(|item| item.to_string()).collect(),
            mods,
        }
    }

    fn session_of(start: BisectStart) -> BisectSession {
        match start {
            BisectStart::Session(session) => session,
            other => panic!("expected session, got {other:?}"),
        }
    }

    #[test]
    fn start_filters_official_and_invalid() {
        let mut invalid = cand("invalid", Some("a.invalid"), false, &[]);
        invalid.valid = false;
        let context = ctx(
            &["core", "a.mod", "invalid", "b.mod"],
            vec![
                cand("core", Some("ludeon.rimworld"), true, &[]),
                cand("a.mod", Some("a.mod"), false, &[]),
                invalid,
                cand("b.mod", Some("b.mod"), false, &[]),
            ],
        );
        let session = session_of(start_bisect("s1", None, &context, 10).expect("start"));
        assert_eq!(
            session.original_active,
            vec!["core", "a.mod", "invalid", "b.mod"]
        );
        assert_eq!(session.remaining, vec!["a.mod", "b.mod"]);
        assert!(!session.disabled.contains(&"core".to_string()));
        assert!(!session.disabled.contains(&"invalid".to_string()));
        assert!(session.test_active.contains(&"core".to_string()));
        assert!(session.test_active.contains(&"invalid".to_string()));
    }

    #[test]
    fn start_requires_candidates_and_single_is_immediate() {
        let empty = ctx(
            &["core"],
            vec![cand("core", Some("ludeon.rimworld.core"), true, &[])],
        );
        assert_eq!(
            start_bisect("s", None, &empty, 1),
            Err(BisectError::NoCandidates)
        );
        let one = ctx(
            &["core", "a"],
            vec![
                cand("core", Some("ludeon.rimworld"), true, &[]),
                cand("a", Some("a.mod"), false, &[]),
            ],
        );
        assert_eq!(
            start_bisect("s", None, &one, 1).expect("start"),
            BisectStart::Outcome(BisectOutcome::Single("a".to_string()))
        );
    }

    #[test]
    fn dependency_closure_includes_dependents_and_alternatives() {
        let context = ctx(
            &["lib", "alt1", "alt2", "mid", "user"],
            vec![
                cand("lib", Some("lib"), false, &[]),
                cand("alt1", Some("alt1"), false, &[]),
                cand("alt2", Some("alt2"), false, &[]),
                cand("mid", Some("mid"), false, &[&["lib"]]),
                cand("user", Some("user"), false, &[&["mid"], &["alt1", "alt2"]]),
            ],
        );
        let by_hash = context.by_hash();
        let groups = build_dep_groups(&context, &by_hash, &context.active_order);
        let mut seed = BTreeSet::new();
        seed.insert("lib".to_string());
        let disabled = disable_closure(&seed, &groups);
        assert_eq!(
            disabled,
            ["lib", "mid", "user"]
                .into_iter()
                .map(str::to_string)
                .collect::<BTreeSet<_>>()
        );
        let mut alt_seed = BTreeSet::new();
        alt_seed.insert("alt1".to_string());
        let alt_disabled = disable_closure(&alt_seed, &groups);
        assert_eq!(
            alt_disabled,
            ["alt1"]
                .into_iter()
                .map(str::to_string)
                .collect::<BTreeSet<_>>(),
            "另一个 alternative provider 仍启用时不应禁用依赖者"
        );
        let mut missing_seed = BTreeSet::new();
        missing_seed.insert("alt2".to_string());
        let missing_disabled = disable_closure(&missing_seed, &groups);
        assert_eq!(
            missing_disabled,
            ["alt2"]
                .into_iter()
                .map(str::to_string)
                .collect::<BTreeSet<_>>(),
            "只禁用 alternative 的一个 provider 时依赖组仍由另一个满足"
        );
    }

    #[test]
    fn official_provider_never_gets_disabled_or_cascades() {
        let context = ctx(
            &["core", "a"],
            vec![
                cand("core", Some("ludeon.rimworld.core"), true, &[]),
                cand("a", Some("a.mod"), false, &[&["ludeon.rimworld.core"]]),
            ],
        );
        let by_hash = context.by_hash();
        let groups = build_dep_groups(&context, &by_hash, &context.active_order);
        let seed = BTreeSet::from(["a".to_string()]);
        let disabled = disable_closure(&seed, &groups);
        assert!(disabled.contains("a"));
        assert!(!disabled.contains("core"));
    }

    #[test]
    fn answer_branches_preserve_order_and_finish() {
        let context = ctx(
            &["core", "a", "b", "c", "d"],
            vec![
                cand("core", Some("ludeon.rimworld"), true, &[]),
                cand("a", Some("a.mod"), false, &[]),
                cand("b", Some("b.mod"), false, &[]),
                cand("c", Some("c.mod"), false, &[]),
                cand("d", Some("d.mod"), false, &[]),
            ],
        );
        let session =
            session_of(start_bisect("s", Some("Main".to_string()), &context, 100).expect("start"));
        assert_eq!(session.session_id, "s");
        let disabled_count = session.disabled.len();
        assert!((1..4).contains(&disabled_count));
        let test_active = session.test_active.clone();
        assert!(test_active.len() > 1);
        assert!(test_active.windows(2).all(|pair| {
            let left = session
                .original_active
                .iter()
                .position(|item| item == &pair[0])
                .unwrap();
            let right = session
                .original_active
                .iter()
                .position(|item| item == &pair[1])
                .unwrap();
            left < right
        }));
        let step = answer_bisect(&session, &context, BisectAnswer::Persists, 101);
        match step {
            BisectStep::Continue(next) => {
                assert_eq!(next.updated_at, 101);
                assert_eq!(next.history.len(), 1);
                assert_eq!(next.history[0].answer, Some(BisectAnswer::Persists));
                assert!(next.remaining.len() < session.remaining.len());
                assert!(
                    !next
                        .disabled
                        .iter()
                        .any(|hash| next.remaining.contains(hash))
                );
            }
            BisectStep::Finished(outcome) => match outcome {
                BisectOutcome::Single(_)
                | BisectOutcome::Pair(_, _)
                | BisectOutcome::Inconclusive(_) => {}
            },
        }
        // gone 分支：当轮禁用的模组里包含剩余候选。
        let step_gone = answer_bisect(&session, &context, BisectAnswer::Gone, 102);
        match step_gone {
            BisectStep::Finished(outcome) => match outcome {
                BisectOutcome::Single(id) => assert!(session.disabled.contains(&id)),
                BisectOutcome::Pair(a, b) => {
                    assert!(session.disabled.contains(&a) && session.disabled.contains(&b));
                }
                BisectOutcome::Inconclusive(items) => {
                    assert!(items.iter().all(|id| session.disabled.contains(id)))
                }
            },
            BisectStep::Continue(next) => {
                assert!(
                    next.remaining
                        .iter()
                        .all(|hash| session.disabled.contains(hash))
                );
                assert!(next.remaining.len() < session.remaining.len());
            }
        }
    }

    #[test]
    fn converges_to_single_or_pair_without_disabling_official() {
        let context = ctx(
            &["core", "dlc", "a", "b", "c", "d", "e"],
            vec![
                cand("core", Some("ludeon.rimworld"), true, &[]),
                cand("dlc", Some("ludeon.rimworld.royalty"), true, &[]),
                cand("a", Some("a.mod"), false, &[]),
                cand("b", Some("b.mod"), false, &[]),
                cand("c", Some("c.mod"), false, &[]),
                cand("d", Some("d.mod"), false, &[]),
                cand("e", Some("e.mod"), false, &[]),
            ],
        );
        let mut session = session_of(start_bisect("s", None, &context, 1).expect("start"));
        let culprit = "c";
        for _ in 0..10 {
            let answer = if session.disabled.iter().any(|hash| hash == culprit) {
                BisectAnswer::Gone
            } else {
                BisectAnswer::Persists
            };
            assert!(
                !session
                    .disabled
                    .iter()
                    .any(|hash| hash == "core" || hash == "dlc")
            );
            match answer_bisect(&session, &context, answer, 2) {
                BisectStep::Continue(next) => session = next,
                BisectStep::Finished(outcome) => {
                    match outcome {
                        BisectOutcome::Single(id) => assert_eq!(id, culprit),
                        BisectOutcome::Pair(a, b) => assert!(a == culprit || b == culprit),
                        BisectOutcome::Inconclusive(items) => {
                            panic!("unexpected inconclusive: {items:?}")
                        }
                    }
                    return;
                }
            }
        }
        panic!("未在 10 轮内收敛");
    }

    #[test]
    fn cyclic_dependency_cluster_is_inconclusive() {
        let context = ctx(
            &["a", "b", "c"],
            vec![
                cand("a", Some("a.mod"), false, &[&["b.mod"]]),
                cand("b", Some("b.mod"), false, &[&["c.mod"]]),
                cand("c", Some("c.mod"), false, &[&["a.mod"]]),
            ],
        );
        assert_eq!(
            start_bisect("s", None, &context, 1).expect("start"),
            BisectStart::Outcome(BisectOutcome::Inconclusive(vec![
                "a".to_string(),
                "b".to_string(),
                "c".to_string()
            ]))
        );
    }

    #[test]
    fn session_roundtrip_has_no_paths() {
        let session = BisectSession {
            schema_version: BISECT_SCHEMA_VERSION,
            session_id: "b-1".to_string(),
            instance_name: None,
            started_at: 1,
            updated_at: 2,
            original_active: vec!["hash-a".to_string()],
            remaining: vec!["hash-a".to_string()],
            test_active: vec!["hash-a".to_string()],
            disabled: Vec::new(),
            history: Vec::new(),
            status: BisectStatus::Active,
        };
        let json = serde_json::to_string(&session).expect("serialize");
        assert!(!json.contains('/') && !json.contains("\\\\"));
        let back: BisectSession = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(back, session);
        assert!(serde_json::from_str::<BisectSession>("{\"schema_version\":1}").is_err());
    }

    #[test]
    fn session_file_roundtrip_and_bad_files_stay_untouched() {
        let dir = std::env::temp_dir().join(format!(
            "riman-bisect-file-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("time")
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("dir");
        let path = dir.join("bisect.json");
        let session = BisectSession {
            schema_version: BISECT_SCHEMA_VERSION,
            session_id: "b-2".to_string(),
            instance_name: Some("默认".to_string()),
            started_at: 10,
            updated_at: 20,
            original_active: vec!["a".to_string(), "b".to_string(), "c".to_string()],
            remaining: vec!["a".to_string(), "b".to_string(), "c".to_string()],
            test_active: vec!["a".to_string(), "b".to_string()],
            disabled: vec!["c".to_string()],
            history: Vec::new(),
            status: BisectStatus::Active,
        };
        save_session_file(&path, &session).expect("save");
        assert_eq!(read_session_file(&path), Some(session.clone()));
        assert!(!dir.join(".bisect.json.tmp").exists());

        let corrupt = b"{not json".to_vec();
        std::fs::write(&path, &corrupt).expect("write corrupt");
        assert_eq!(read_session_file(&path), None);
        assert_eq!(std::fs::read(&path).expect("unchanged"), corrupt);

        let mut unknown = serde_json::to_value(&session).expect("value");
        unknown["schema_version"] = serde_json::json!(99);
        let unknown_bytes = serde_json::to_vec(&unknown).expect("unknown");
        std::fs::write(&path, &unknown_bytes).expect("write unknown");
        assert_eq!(read_session_file(&path), None);
        assert_eq!(
            std::fs::read(&path).expect("unchanged unknown"),
            unknown_bytes
        );

        remove_session_file(&path).expect("remove");
        assert!(!path.exists());
        remove_session_file(&path).expect("remove idempotent");
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn assert_session_invariants(session: &BisectSession, ctx: &BisectContext) {
        let by_hash: HashMap<&str, &BisectCandidate> = ctx
            .mods
            .iter()
            .map(|item| (item.path_hash.as_str(), item))
            .collect();
        let original_set: BTreeSet<&str> =
            session.original_active.iter().map(String::as_str).collect();
        let disabled_set: BTreeSet<&str> = session.disabled.iter().map(String::as_str).collect();
        assert_eq!(
            disabled_set.len(),
            session.disabled.len(),
            "disabled 不应重复"
        );
        for hash in &session.disabled {
            assert!(original_set.contains(hash.as_str()));
            let candidate = by_hash.get(hash.as_str()).expect("candidate");
            assert!(!candidate.official, "官方模组绝不能被禁用");
        }
        let expected_test_active: Vec<String> = session
            .original_active
            .iter()
            .filter(|hash| !disabled_set.contains(hash.as_str()))
            .cloned()
            .collect();
        assert_eq!(session.test_active, expected_test_active);
        let active_set: BTreeSet<&str> = session.test_active.iter().map(String::as_str).collect();
        for candidate in &ctx.mods {
            if candidate.official
                && candidate.valid
                && original_set.contains(candidate.path_hash.as_str())
            {
                assert!(active_set.contains(candidate.path_hash.as_str()));
            }
        }
        let remaining_set: BTreeSet<&str> = session.remaining.iter().map(String::as_str).collect();
        assert_eq!(remaining_set.len(), session.remaining.len());
        assert!(remaining_set.iter().all(|hash| {
            by_hash
                .get(hash)
                .is_some_and(|candidate| candidate.valid && !candidate.official)
        }));
        // 依赖闭合：任何仍激活的非官方模组，其「所有 provider 都可禁用」的依赖组至少保留一个 provider。
        for hash in &session.test_active {
            let Some(candidate) = by_hash.get(hash.as_str()) else {
                continue;
            };
            if candidate.official {
                continue;
            }
            for group in &candidate.dependencies {
                let keys: BTreeSet<String> = group.iter().map(|id| id.key().to_string()).collect();
                let providers: Vec<&BisectCandidate> = ctx
                    .mods
                    .iter()
                    .filter(|item| {
                        item.valid
                            && !item.official
                            && original_set.contains(item.path_hash.as_str())
                            && item
                                .package_id
                                .as_ref()
                                .is_some_and(|id| keys.contains(id.key()))
                    })
                    .collect();
                if providers.is_empty() {
                    continue;
                }
                assert!(
                    providers
                        .iter()
                        .any(|item| active_set.contains(item.path_hash.as_str())),
                    "激活模组 {hash} 的依赖组 {:?} 被全部禁用",
                    keys
                );
            }
        }
    }

    #[test]
    fn random_small_graphs_preserve_invariants_and_always_converge() {
        let mut seed = 0x5eed_1234_abcd_9876_u64;
        let mut next = |bound: usize| -> usize {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) as usize % bound
        };
        for _case in 0..48 {
            let count = 2 + next(3); // 2..4 个可禁候选 + 官方
            let mut mods = vec![cand("core", Some("ludeon.rimworld"), true, &[])];
            for index in 0..count {
                let mut deps: Vec<Vec<PackageId>> = Vec::new();
                if next(2) == 0 {
                    let target = next(count);
                    if target != index {
                        deps.push(vec![PackageId::new(format!("p{target}"))]);
                    }
                }
                if next(3) == 0 {
                    let left = next(count);
                    let right = next(count);
                    let mut group = vec![PackageId::new(format!("p{left}"))];
                    if right != left {
                        group.push(PackageId::new(format!("p{right}")));
                    }
                    deps.push(group);
                }
                mods.push(BisectCandidate {
                    path_hash: format!("h{index}"),
                    package_id: Some(PackageId::new(format!("p{index}"))),
                    valid: true,
                    official: false,
                    dependencies: deps,
                });
            }
            let mut active = vec!["core".to_string()];
            active.extend((0..count).map(|index| format!("h{index}")));
            let context = BisectContext {
                active_order: active,
                mods,
            };
            match start_bisect("s".to_string(), None, &context, 1).expect("start") {
                BisectStart::Outcome(_) => continue,
                BisectStart::Session(session) => {
                    assert_session_invariants(&session, &context);
                    for mode in 0..3u8 {
                        let mut current = session.clone();
                        let mut converged = false;
                        for step in 0..24 {
                            assert_session_invariants(&current, &context);
                            let answer = match mode {
                                0 => BisectAnswer::Gone,
                                1 => BisectAnswer::Persists,
                                _ if (step + current.remaining.len()) % 2 == 0 => {
                                    BisectAnswer::Gone
                                }
                                _ => BisectAnswer::Persists,
                            };
                            match answer_bisect(&current, &context, answer, 2 + step as u64) {
                                BisectStep::Continue(next) => {
                                    assert!(next.remaining.len() < current.remaining.len());
                                    current = next;
                                }
                                BisectStep::Finished(outcome) => {
                                    let allowed: BTreeSet<&str> =
                                        current.remaining.iter().map(String::as_str).collect();
                                    match outcome {
                                        BisectOutcome::Single(hash) => {
                                            assert!(allowed.contains(hash.as_str()));
                                        }
                                        BisectOutcome::Pair(left, right) => {
                                            assert!(allowed.contains(left.as_str()));
                                            assert!(allowed.contains(right.as_str()));
                                            assert_ne!(left, right);
                                        }
                                        BisectOutcome::Inconclusive(items) => {
                                            assert!(
                                                items
                                                    .iter()
                                                    .all(|item| allowed.contains(item.as_str()))
                                            );
                                        }
                                    }
                                    converged = true;
                                    break;
                                }
                            }
                        }
                        assert!(converged, "case={_case} mode={mode} 未在 24 轮内收敛");
                    }
                }
            }
        }
    }
}
