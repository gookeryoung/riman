//! 数据库仓库同步（ADR 0006 D5）。
//!
//! 与「模组仓库 pull」的区别：这里**只做 fast-forward**，不做隐式 merge / rebase。
//! 数据库文件是用户可能手改的资产，自动合并会把「一个 JSON 冲突」变成难以解释的坏库。
//!
//! 顺序与 ADR 一致：fetch → 比较 → 有本地未提交改动才拒绝。
//! 拒绝发生在任何写工作区的动作之前，因此本地文件内容不变（I2）。

use std::path::Path;

use super::{
    BasicCredentials, GitError, GitErrorKind, GitOptions, current_branch, divergence, fast_forward,
    fetch, has_uncommitted_changes, open, remote_branch_oid, status,
};

#[derive(Debug, Clone, Default)]
pub struct SyncOptions {
    pub remote: String,
    /// `None` = 当前分支。
    pub branch: Option<String>,
    pub credentials: Option<BasicCredentials>,
    pub git: GitOptions,
}

impl SyncOptions {
    pub fn new() -> Self {
        Self {
            remote: "origin".to_string(),
            ..Self::default()
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncOutcome {
    /// 本地与远端一致（即使工作区有未提交改动也不影响这个结论）。
    UpToDate { commit: String },
    /// 已 fast-forward 到远端。
    Updated { from: String, to: String },
    /// 本地领先远端：有未推送的提交，不动工作区。
    Ahead { commit: String },
}

/// 只读检查结果：只 fetch 并比较引用，不修改工作区（ADR 0022 D2）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckOutcome {
    UpToDate {
        commit: String,
    },
    UpdateAvailable {
        local: String,
        remote: String,
        behind: usize,
    },
    Ahead {
        commit: String,
    },
    Diverged {
        ahead: usize,
        behind: usize,
    },
}

/// 检查一个仓库是否有远端更新（只 fetch，不写工作区）。
pub fn check_repository(path: &Path, options: &SyncOptions) -> Result<CheckOutcome, GitError> {
    let repo = open(path)?;
    let branch = options
        .branch
        .clone()
        .or_else(|| current_branch(&repo))
        .ok_or_else(|| {
            GitError::with_detail(GitErrorKind::RefNotFound, "当前处于 detached HEAD")
        })?;

    fetch(
        &repo,
        &options.remote,
        options.credentials.as_ref(),
        &options.git,
    )?;

    let local = repo
        .head()
        .ok()
        .and_then(|head| head.target())
        .ok_or_else(|| GitError::with_detail(GitErrorKind::RefNotFound, "仓库还没有提交"))?;
    let remote_oid = remote_branch_oid(&repo, &options.remote, &branch)?;

    if local == remote_oid {
        return Ok(CheckOutcome::UpToDate {
            commit: local.to_string(),
        });
    }

    let divergence = divergence(&repo, local, remote_oid)?;
    if divergence.behind == 0 {
        return Ok(CheckOutcome::Ahead {
            commit: local.to_string(),
        });
    }
    if divergence.ahead > 0 {
        return Ok(CheckOutcome::Diverged {
            ahead: divergence.ahead,
            behind: divergence.behind,
        });
    }
    Ok(CheckOutcome::UpdateAvailable {
        local: local.to_string(),
        remote: remote_oid.to_string(),
        behind: divergence.behind,
    })
}

/// 同步一个数据库仓库目录。
pub fn sync_repository(path: &Path, options: &SyncOptions) -> Result<SyncOutcome, GitError> {
    let repo = open(path)?;
    let branch = options
        .branch
        .clone()
        .or_else(|| current_branch(&repo))
        .ok_or_else(|| {
            GitError::with_detail(GitErrorKind::RefNotFound, "当前处于 detached HEAD")
        })?;

    fetch(
        &repo,
        &options.remote,
        options.credentials.as_ref(),
        &options.git,
    )?;

    let local = repo
        .head()
        .ok()
        .and_then(|head| head.target())
        .ok_or_else(|| GitError::with_detail(GitErrorKind::RefNotFound, "仓库还没有提交"))?;
    let remote_oid = remote_branch_oid(&repo, &options.remote, &branch)?;

    if local == remote_oid {
        return Ok(SyncOutcome::UpToDate {
            commit: local.to_string(),
        });
    }

    let divergence = divergence(&repo, local, remote_oid)?;
    if divergence.behind == 0 {
        return Ok(SyncOutcome::Ahead {
            commit: local.to_string(),
        });
    }

    if has_uncommitted_changes(&repo)? {
        let dirty = status(&repo)?;
        let count = dirty.staged.len() + dirty.unstaged.len() + dirty.untracked.len();
        return Err(GitError::with_detail(
            GitErrorKind::DirtyWorkTree,
            format!("{count} 个文件有未提交改动"),
        ));
    }

    if divergence.ahead > 0 {
        return Err(GitError::with_detail(
            GitErrorKind::Diverged,
            format!(
                "本地领先 {} 个提交、落后 {} 个提交；数据库仓库只做 fast-forward",
                divergence.ahead, divergence.behind
            ),
        ));
    }

    match fast_forward(&repo, &branch, local, remote_oid)? {
        super::PullOutcome::FastForward { from, to } => Ok(SyncOutcome::Updated { from, to }),
        other => Err(GitError::with_detail(
            GitErrorKind::Other,
            format!("意外的 fast-forward 结果：{other:?}"),
        )),
    }
}
