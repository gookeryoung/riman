//! 列表行内诊断徽标的只读视图（ADR 0040 D2）。
//!
//! 复用 `/api/check` 同一条检查管线，把完整报告归并为每个模组的四类问题码；
//! 响应只含 `path_hash` 与枚举码，不含名称、路径或问题正文（H12）。

use std::collections::BTreeMap;

use axum::Json;
use axum::extract::State;
use serde::Serialize;

use crate::check_view::CheckReportView;
use crate::error::ApiError;
use crate::state::AppState;

pub const KIND_MISSING_DEPENDENCY: usize = 0;
pub const KIND_LOAD_ORDER: usize = 1;
pub const KIND_DUPLICATE: usize = 2;
pub const KIND_VERSION_MISMATCH: usize = 3;
const KIND_NAMES: [&str; 4] = [
    "missing_dependency",
    "load_order",
    "duplicate",
    "version_mismatch",
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DiagnosticItem {
    pub id: String,
    pub kinds: Vec<&'static str>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ModDiagnosticsResponse {
    pub items: Vec<DiagnosticItem>,
}

/// 把检查报告归并为按 `id` 升序的诊断列表。
pub fn diagnostics_from_view(view: &CheckReportView) -> ModDiagnosticsResponse {
    let mut flags: BTreeMap<String, [bool; 4]> = BTreeMap::new();
    let mut mark = |id: &str, kind: usize| {
        if !id.is_empty() {
            flags.entry(id.to_string()).or_insert([false; 4])[kind] = true;
        }
    };
    for issue in &view.missing_dependencies {
        mark(&issue.owner_id, KIND_MISSING_DEPENDENCY);
    }
    for issue in &view.load_order_violations {
        mark(&issue.owner_id, KIND_LOAD_ORDER);
    }
    for issue in &view.duplicate_packages {
        mark(&issue.kept_id, KIND_DUPLICATE);
        mark(&issue.duplicate_id, KIND_DUPLICATE);
    }
    for issue in &view.version_issues {
        if issue.code == "version_mismatch" {
            mark(&issue.id, KIND_VERSION_MISMATCH);
        }
    }
    let items = flags
        .into_iter()
        .map(|(id, flags)| DiagnosticItem {
            id,
            kinds: KIND_NAMES
                .iter()
                .enumerate()
                .filter_map(|(index, name)| flags[index].then_some(*name))
                .collect(),
        })
        .collect();
    ModDiagnosticsResponse { items }
}

pub async fn get(State(state): State<AppState>) -> Result<Json<ModDiagnosticsResponse>, ApiError> {
    let view = crate::api::build_check_view(&state).await?;
    Ok(Json(diagnostics_from_view(&view)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::check_view::{
        CheckDependencyView, CheckDuplicatePackageView, CheckLoadOrderView, CheckVersionIssueView,
    };

    fn empty_view() -> CheckReportView {
        CheckReportView {
            active_mods: 0,
            inactive_mods: 0,
            total_issues: 0,
            error_count: 0,
            warning_count: 0,
            info_count: 0,
            game_version: None,
            missing_dependencies: Vec::new(),
            incompatibilities: Vec::new(),
            load_order_violations: Vec::new(),
            invalid_mods: Vec::new(),
            duplicate_packages: Vec::new(),
            cycles: Vec::new(),
            unknown_active_paths: 0,
            version_issues: Vec::new(),
            config_issues: Vec::new(),
        }
    }

    #[test]
    fn maps_all_four_kinds_with_fixed_order_and_duplicate_pair() {
        let mut view = empty_view();
        view.missing_dependencies.push(CheckDependencyView {
            owner_id: "b".into(),
            owner_name: "B".into(),
            owner_package_id: "b.mod".into(),
            owner_active: true,
            declared_package_id: "missing".into(),
            declared_name: None,
            kind: "not_installed",
            resolved_id: None,
            resolved_name: None,
            resolved_package_id: None,
        });
        view.load_order_violations.push(CheckLoadOrderView {
            owner_id: "a".into(),
            owner_name: "A".into(),
            owner_package_id: "a.mod".into(),
            target_id: "b".into(),
            target_name: "B".into(),
            target_package_id: "b.mod".into(),
            kind: "load_after",
        });
        // 同一模组同时命中两类：验证 kinds 固定顺序（missing_dependency 在 load_order 前）。
        view.load_order_violations.push(CheckLoadOrderView {
            owner_id: "b".into(),
            owner_name: "B".into(),
            owner_package_id: "b.mod".into(),
            target_id: "a".into(),
            target_name: "A".into(),
            target_package_id: "a.mod".into(),
            kind: "load_before",
        });
        view.duplicate_packages.push(CheckDuplicatePackageView {
            package_id: "dup.mod".into(),
            kept_id: "c".into(),
            kept_name: "C".into(),
            kept_active: false,
            duplicate_id: "d".into(),
            duplicate_name: "D".into(),
            duplicate_active: false,
        });
        view.version_issues.push(CheckVersionIssueView {
            id: "e".into(),
            name: "E".into(),
            package_id: "e.mod".into(),
            active: false,
            code: "version_mismatch",
            supported_versions: vec!["1.4".into()],
            replacement: None,
        });
        view.version_issues.push(CheckVersionIssueView {
            id: "f".into(),
            name: "F".into(),
            package_id: "f.mod".into(),
            active: false,
            code: "use_this_instead",
            supported_versions: Vec::new(),
            replacement: None,
        });

        let response = diagnostics_from_view(&view);
        let ids: Vec<&str> = response.items.iter().map(|item| item.id.as_str()).collect();
        assert_eq!(ids, vec!["a", "b", "c", "d", "e"]);
        assert_eq!(response.items[0].kinds, vec!["load_order"]);
        assert_eq!(
            response.items[1].kinds,
            vec!["missing_dependency", "load_order"]
        );
        assert_eq!(response.items[2].kinds, vec!["duplicate"]);
        assert_eq!(response.items[3].kinds, vec!["duplicate"]);
        assert_eq!(response.items[4].kinds, vec!["version_mismatch"]);
    }
}
