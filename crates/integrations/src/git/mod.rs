//! Git 本地操作（ADR 0006 D1 / D5 / D6 / D8）。
//!
//! 与 Python 版同源：底层是 libgit2（`git2` crate），语义对齐 `app/utils/git_utils.py`：
//! 浅克隆、fetch 后比较、fast-forward / merge、stage + commit、push。
//!
//! 这里全部是**阻塞** API（libgit2 本身同步）。在 async 上下文里调用时，
//! 由调用方放到 `tokio::task::spawn_blocking`，并传入 `CancelToken` 以便中途退出。
//!
//! 安全边界：
//! - HTTPS 凭据只在 `github.com` 上使用，且绝不拼进 URL（D4）；
//! - 任何失败都保证工作区回到操作前的状态（I2）：先检查未提交改动，
//!   checkout 用 safe 策略，失败时回滚引用。

pub mod error;
pub mod install;
pub mod sync;

pub use error::{GitError, GitErrorKind};

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use git2::build::{CheckoutBuilder, RepoBuilder};
use git2::{
    AutotagOption, Cred, CredentialType, ErrorCode, FetchOptions, IndexAddOption, ObjectType, Oid,
    PushOptions as Git2PushOptions, RemoteCallbacks, Repository, ResetType, Signature, Status,
    StatusOptions,
};

use crate::cancel::CancelToken;
use crate::secret::SecretToken;

/// 一次 Git 操作的横切参数。
#[derive(Clone, Default)]
pub struct GitOptions {
    pub cancel: Option<CancelToken>,
    pub timeout: Option<Duration>,
    pub progress: Option<Arc<dyn Fn(TransferProgress) + Send + Sync>>,
}

impl GitOptions {
    pub fn with_cancel(mut self, token: CancelToken) -> Self {
        self.cancel = Some(token);
        self
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = Some(timeout);
        self
    }

    pub fn with_progress(
        mut self,
        sink: impl Fn(TransferProgress) + Send + Sync + 'static,
    ) -> Self {
        self.progress = Some(Arc::new(sink));
        self
    }
}

impl fmt::Debug for GitOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GitOptions")
            .field("cancel", &self.cancel.is_some())
            .field("timeout", &self.timeout)
            .field("progress", &self.progress.is_some())
            .finish()
    }
}

/// HTTPS 用户名 + token。`Debug` 只会看到掩码（token 用 `SecretToken` 承载）。
#[derive(Clone, Debug)]
pub struct BasicCredentials {
    pub username: String,
    pub password: SecretToken,
}

impl BasicCredentials {
    pub fn new(username: impl Into<String>, password: impl Into<String>) -> Self {
        Self {
            username: username.into(),
            password: SecretToken::new(password),
        }
    }
}

/// 传输进度。对象数用于进度条，字节数用于「有没有在动」的判断。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TransferProgress {
    pub received_objects: u32,
    pub total_objects: u32,
    pub indexed_objects: u32,
    pub received_bytes: u64,
}

#[derive(Debug, Clone, Default)]
pub struct CloneOptions {
    pub branch: Option<String>,
    /// `None` = 完整克隆；`Some(1)` = 浅克隆（模组安装默认）。
    pub depth: Option<u32>,
    pub credentials: Option<BasicCredentials>,
    pub git: GitOptions,
}

impl CloneOptions {
    /// 默认策略：depth=1（ADR 0006「浅克隆」）。
    pub fn shallow() -> Self {
        Self {
            depth: Some(1),
            ..Self::default()
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloneOutcome {
    pub path: PathBuf,
    pub head: Option<CommitInfo>,
    /// 实际是否用了浅克隆。本地 file 传输不支持 shallow 时会回退为 `false`。
    pub shallow: bool,
}

#[derive(Debug, Clone, Default)]
pub struct PullOptions {
    pub remote: String,
    /// `None` = 当前分支。
    pub branch: Option<String>,
    /// 是否允许真正的 merge commit。数据库仓库同步用 `false`（D5）。
    pub allow_merge: bool,
    pub credentials: Option<BasicCredentials>,
    pub git: GitOptions,
}

impl PullOptions {
    pub fn new() -> Self {
        Self {
            remote: "origin".to_string(),
            ..Self::default()
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PullOutcome {
    UpToDate { commit: String },
    Ahead { commit: String },
    FastForward { from: String, to: String },
    Merged { commit: String },
    Conflict { branch: String },
}

#[derive(Debug, Clone, Default)]
pub struct PushOptions {
    pub remote: String,
    /// `None` = 当前分支。
    pub branch: Option<String>,
    pub force: bool,
    pub credentials: Option<BasicCredentials>,
    pub git: GitOptions,
}

impl PushOptions {
    pub fn new() -> Self {
        Self {
            remote: "origin".to_string(),
            ..Self::default()
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PushOutcome {
    pub branch: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitInfo {
    pub id: String,
    pub short_id: String,
    pub summary: String,
    pub author: String,
    pub time: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeState {
    New,
    Modified,
    Deleted,
    Renamed,
    Typechange,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusItem {
    pub path: String,
    pub state: ChangeState,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RepoStatus {
    pub staged: Vec<StatusItem>,
    pub unstaged: Vec<StatusItem>,
    pub untracked: Vec<String>,
}

impl RepoStatus {
    /// 与 Python 的 `git_has_uncommitted_changes` 对齐：暂存、未暂存、未跟踪都算脏。
    pub fn is_clean(&self) -> bool {
        self.staged.is_empty() && self.unstaged.is_empty() && self.untracked.is_empty()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Divergence {
    pub ahead: usize,
    pub behind: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommitOutcome {
    Committed(CommitInfo),
    NoChanges,
}

/// 打开仓库；路径不是仓库时返回 `NotARepository`，而不是含糊的 IO 错误。
pub fn open(path: &Path) -> Result<Repository, GitError> {
    Repository::open(path).map_err(|err| {
        if matches!(err.code(), ErrorCode::NotFound)
            || err.message().contains("could not find repository")
        {
            GitError::with_detail(GitErrorKind::NotARepository, path.display().to_string())
        } else {
            GitError::from(err)
        }
    })
}

/// 克隆。目标目录必须不存在或为空，避免覆盖用户文件。
pub fn clone_repo(
    url: &str,
    dest: &Path,
    options: &CloneOptions,
) -> Result<CloneOutcome, GitError> {
    validate_destination(dest)?;
    if let Some(parent) = dest.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent).map_err(|e| GitError::io(parent, e))?;
    }

    let deadline = Deadline::from_options(&options.git);
    deadline.check()?;
    let dest_existed = dest.exists();

    let mut builder = RepoBuilder::new();
    if let Some(branch) = &options.branch {
        builder.branch(branch);
    }
    builder.fetch_options(fetch_options_for(options, options.depth)?);

    let mut shallow = options.depth.is_some();
    let repo = match builder.clone(url, dest) {
        Ok(repo) => repo,
        Err(err) if options.depth.is_some() && is_shallow_unsupported(&err) => {
            // libgit2 的本地 file 传输不支持 shallow（"shallow fetch is not supported
            // by the local transport"）。depth 只是体积优化，不是语义要求：
            // 清掉半成品后按完整克隆重试，避免本地源直接不可用。
            tracing::debug!(url, "本地传输不支持浅克隆，回退为完整克隆");
            if dest.exists() {
                std::fs::remove_dir_all(dest).map_err(|e| GitError::io(dest, e))?;
            }
            let mut retry = RepoBuilder::new();
            if let Some(branch) = &options.branch {
                retry.branch(branch);
            }
            retry.fetch_options(fetch_options_for(options, None)?);
            shallow = false;
            match retry.clone(url, dest) {
                Ok(repo) => repo,
                Err(err) => {
                    cleanup_partial_clone(dest, dest_existed);
                    return Err(map_operation_error(err, &deadline));
                }
            }
        }
        Err(err) => {
            // I3：取消 / 失败不留半成品目录。目标若是调用方预先建好的空目录，只清内容不删目录。
            cleanup_partial_clone(dest, dest_existed);
            return Err(map_operation_error(err, &deadline));
        }
    };
    let head = head_commit(&repo)?;
    Ok(CloneOutcome {
        path: dest.to_path_buf(),
        head,
        shallow,
    })
}

fn fetch_options_for(
    options: &CloneOptions,
    depth: Option<u32>,
) -> Result<FetchOptions<'_>, GitError> {
    let mut fetch = FetchOptions::new();
    if let Some(depth) = depth {
        let depth = i32::try_from(depth)
            .map_err(|_| GitError::with_detail(GitErrorKind::Other, "depth 超出 i32 范围"))?;
        fetch.depth(depth);
    }
    fetch.remote_callbacks(remote_callbacks(&options.git, options.credentials.clone()));
    fetch.download_tags(AutotagOption::All);
    Ok(fetch)
}

fn is_shallow_unsupported(err: &git2::Error) -> bool {
    let message = err.message().to_ascii_lowercase();
    message.contains("shallow") && message.contains("not supported")
}

/// 克隆失败后的清理：目标原本不存在就整个删掉；原本是空目录就只清内容。
///
/// 清理失败只记日志：调用方已经拿到主错误，不能再用清洁错误盖掉它。
fn cleanup_partial_clone(dest: &Path, existed: bool) {
    let outcome = if existed {
        let entries = match std::fs::read_dir(dest) {
            Ok(entries) => entries,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return,
            Err(err) => {
                tracing::warn!(%err, path = %dest.display(), "读取失败的克隆目录时出错");
                return;
            }
        };
        let mut outcome = Ok(());
        for entry in entries.flatten() {
            let path = entry.path();
            let result = if path.is_dir() {
                std::fs::remove_dir_all(&path)
            } else {
                std::fs::remove_file(&path)
            };
            if result.is_err() {
                outcome = result;
            }
        }
        outcome
    } else {
        match std::fs::remove_dir_all(dest) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(err),
        }
    };

    if let Err(err) = outcome {
        tracing::warn!(%err, path = %dest.display(), "清理失败的克隆目录时出错");
    }
}

/// fetch 指定远端。用于「先 fetch 再比较」的同步流程。
pub fn fetch(
    repo: &Repository,
    remote_name: &str,
    credentials: Option<&BasicCredentials>,
    options: &GitOptions,
) -> Result<(), GitError> {
    let deadline = Deadline::from_options(options);
    deadline.check()?;

    let mut remote = find_remote(repo, remote_name)?;
    let mut fetch_options = FetchOptions::new();
    fetch_options.remote_callbacks(remote_callbacks(options, credentials.cloned()));

    remote
        .fetch(&[] as &[&str], Some(&mut fetch_options), None)
        .map_err(|err| map_operation_error(err, &deadline))?;
    deadline.check()
}

/// pull：fetch → 比较 → fast-forward / merge。
///
/// 前置条件：工作区干净（与 Python 版不同，这里不替用户丢弃改动，I2）。
pub fn pull(repo: &Repository, options: &PullOptions) -> Result<PullOutcome, GitError> {
    let deadline = Deadline::from_options(&options.git);
    deadline.check()?;

    let branch = options
        .branch
        .clone()
        .or_else(|| current_branch(repo))
        .ok_or_else(|| {
            GitError::with_detail(GitErrorKind::RefNotFound, "当前处于 detached HEAD")
        })?;

    ensure_clean(repo)?;
    fetch(
        repo,
        &options.remote,
        options.credentials.as_ref(),
        &options.git,
    )?;

    let local = repo
        .head()
        .ok()
        .and_then(|head| head.target())
        .ok_or_else(|| GitError::with_detail(GitErrorKind::RefNotFound, "仓库还没有提交"))?;
    let remote_oid = remote_branch_oid(repo, &options.remote, &branch)?;

    if local == remote_oid {
        return Ok(PullOutcome::UpToDate {
            commit: local.to_string(),
        });
    }

    let divergence = divergence(repo, local, remote_oid)?;
    if divergence.ahead == 0 {
        return fast_forward(repo, &branch, local, remote_oid);
    }
    if divergence.behind == 0 {
        return Ok(PullOutcome::Ahead {
            commit: local.to_string(),
        });
    }

    if !options.allow_merge {
        return Err(GitError::with_detail(
            GitErrorKind::Diverged,
            format!(
                "本地领先 {} 个提交、落后 {} 个提交",
                divergence.ahead, divergence.behind
            ),
        ));
    }

    merge_remote(repo, &branch, remote_oid)
}

/// push 当前分支（或指定分支）。
pub fn push(repo: &Repository, options: &PushOptions) -> Result<PushOutcome, GitError> {
    let deadline = Deadline::from_options(&options.git);
    deadline.check()?;

    let branch = options
        .branch
        .clone()
        .or_else(|| current_branch(repo))
        .ok_or_else(|| {
            GitError::with_detail(GitErrorKind::RefNotFound, "当前处于 detached HEAD")
        })?;

    let local = repo
        .head()
        .ok()
        .and_then(|head| head.target())
        .ok_or_else(|| GitError::with_detail(GitErrorKind::RefNotFound, "没有可推送的提交"))?;
    let _ = local;

    let mut remote = find_remote(repo, &options.remote)?;
    let refspec = if options.force {
        format!("+refs/heads/{branch}:refs/heads/{branch}")
    } else {
        format!("refs/heads/{branch}:refs/heads/{branch}")
    };

    let mut push_options = Git2PushOptions::new();
    push_options.remote_callbacks(remote_callbacks(&options.git, options.credentials.clone()));
    remote
        .push(&[refspec.as_str()], Some(&mut push_options))
        .map_err(|err| map_operation_error(err, &deadline))?;

    Ok(PushOutcome { branch })
}

/// 暂存全部改动并提交。返回 `NoChanges` 时不产生空提交（对齐 Python 的 NO_CHANGES）。
pub fn stage_and_commit(
    repo: &Repository,
    message: &str,
    author: Option<(&str, &str)>,
) -> Result<CommitOutcome, GitError> {
    if message.trim().is_empty() {
        return Err(GitError::with_detail(
            GitErrorKind::Other,
            "commit message 不能为空",
        ));
    }

    let mut index = repo.index().map_err(GitError::from)?;
    index
        .add_all(["*"].iter(), IndexAddOption::DEFAULT, None)
        .map_err(GitError::from)?;
    index
        .update_all(["*"].iter(), None)
        .map_err(GitError::from)?;
    index.write().map_err(GitError::from)?;

    let tree_id = index.write_tree().map_err(GitError::from)?;
    let tree = repo.find_tree(tree_id).map_err(GitError::from)?;
    let parent = repo.head().ok().and_then(|head| head.peel_to_commit().ok());

    if let Some(parent) = &parent
        && parent.tree_id() == tree_id
    {
        return Ok(CommitOutcome::NoChanges);
    }

    let signature = match author {
        Some((name, email)) => Signature::now(name, email).map_err(GitError::from)?,
        None => signature(repo)?,
    };

    let parents: Vec<&git2::Commit<'_>> = parent.iter().collect();
    let oid = repo
        .commit(
            Some("HEAD"),
            &signature,
            &signature,
            message,
            &tree,
            &parents,
        )
        .map_err(GitError::from)?;
    let commit = repo.find_commit(oid).map_err(GitError::from)?;
    Ok(CommitOutcome::Committed(commit_info(&commit)))
}

/// 工作区状态（暂存 / 未暂存 / 未跟踪）。忽略文件不返回，避免大仓库白扫。
pub fn status(repo: &Repository) -> Result<RepoStatus, GitError> {
    let mut options = StatusOptions::new();
    options
        .include_untracked(true)
        .recurse_untracked_dirs(true)
        .include_ignored(false);

    let statuses = repo.statuses(Some(&mut options)).map_err(GitError::from)?;
    let mut result = RepoStatus::default();

    for entry in statuses.iter() {
        let path = match entry.path() {
            Ok(path) => path.to_string(),
            Err(_) => continue,
        };
        let flags = entry.status();

        if flags.contains(Status::INDEX_NEW) {
            result.staged.push(StatusItem {
                path: path.clone(),
                state: ChangeState::New,
            });
        } else if flags.contains(Status::INDEX_MODIFIED) {
            result.staged.push(StatusItem {
                path: path.clone(),
                state: ChangeState::Modified,
            });
        } else if flags.contains(Status::INDEX_DELETED) {
            result.staged.push(StatusItem {
                path: path.clone(),
                state: ChangeState::Deleted,
            });
        } else if flags.contains(Status::INDEX_RENAMED) {
            result.staged.push(StatusItem {
                path: path.clone(),
                state: ChangeState::Renamed,
            });
        }

        if flags.contains(Status::WT_NEW) {
            result.untracked.push(path.clone());
        } else if flags.contains(Status::WT_MODIFIED) {
            result.unstaged.push(StatusItem {
                path: path.clone(),
                state: ChangeState::Modified,
            });
        } else if flags.contains(Status::WT_DELETED) {
            result.unstaged.push(StatusItem {
                path: path.clone(),
                state: ChangeState::Deleted,
            });
        } else if flags.contains(Status::WT_RENAMED) {
            result.unstaged.push(StatusItem {
                path: path.clone(),
                state: ChangeState::Renamed,
            });
        } else if flags.contains(Status::WT_TYPECHANGE) {
            result.unstaged.push(StatusItem {
                path,
                state: ChangeState::Typechange,
            });
        }
    }

    Ok(result)
}

/// 是否存在未提交改动（含未跟踪）。
pub fn has_uncommitted_changes(repo: &Repository) -> Result<bool, GitError> {
    let statuses = repo.statuses(None).map_err(GitError::from)?;
    let dirty = statuses.iter().any(|entry| {
        entry.status().intersects(
            Status::INDEX_NEW
                | Status::INDEX_MODIFIED
                | Status::INDEX_DELETED
                | Status::INDEX_RENAMED
                | Status::WT_NEW
                | Status::WT_MODIFIED
                | Status::WT_DELETED
                | Status::WT_RENAMED
                | Status::WT_TYPECHANGE,
        )
    });
    Ok(dirty)
}

pub fn current_branch(repo: &Repository) -> Option<String> {
    let head = repo.head().ok()?;
    let name = head.name().ok()?;
    name.strip_prefix("refs/heads/").map(ToString::to_string)
}

pub fn head_commit(repo: &Repository) -> Result<Option<CommitInfo>, GitError> {
    match repo.head() {
        Ok(head) => match head.target() {
            Some(oid) => {
                let commit = repo.find_commit(oid).map_err(GitError::from)?;
                Ok(Some(commit_info(&commit)))
            }
            None => Ok(None),
        },
        Err(err) if matches!(err.code(), ErrorCode::UnbornBranch | ErrorCode::NotFound) => Ok(None),
        Err(err) => Err(GitError::from(err)),
    }
}

pub fn divergence(repo: &Repository, local: Oid, upstream: Oid) -> Result<Divergence, GitError> {
    let (ahead, behind) = repo
        .graph_ahead_behind(local, upstream)
        .map_err(GitError::from)?;
    Ok(Divergence { ahead, behind })
}

/// 远端分支的 Oid（`refs/remotes/<remote>/<branch>`）。
pub fn remote_branch_oid(repo: &Repository, remote: &str, branch: &str) -> Result<Oid, GitError> {
    let name = format!("refs/remotes/{remote}/{branch}");
    let reference = repo.find_reference(&name).map_err(|err| {
        if matches!(err.code(), ErrorCode::NotFound) {
            GitError::with_detail(GitErrorKind::RefNotFound, name.clone())
        } else {
            GitError::from(err)
        }
    })?;
    reference
        .target()
        .ok_or_else(|| GitError::with_detail(GitErrorKind::RefNotFound, &name))
}

fn validate_destination(dest: &Path) -> Result<(), GitError> {
    if !dest.exists() {
        return Ok(());
    }
    if !dest.is_dir() {
        return Err(GitError::with_detail(
            GitErrorKind::PathNotDirectory,
            dest.display().to_string(),
        ));
    }
    let mut entries = std::fs::read_dir(dest).map_err(|e| GitError::io(dest, e))?;
    if entries.next().is_some() {
        return Err(GitError::with_detail(
            GitErrorKind::PathNotEmpty,
            dest.display().to_string(),
        ));
    }
    Ok(())
}

fn ensure_clean(repo: &Repository) -> Result<(), GitError> {
    if has_uncommitted_changes(repo)? {
        return Err(GitError::with_detail(
            GitErrorKind::DirtyWorkTree,
            "工作区存在未提交改动",
        ));
    }
    Ok(())
}

fn find_remote<'repo>(
    repo: &'repo Repository,
    name: &str,
) -> Result<git2::Remote<'repo>, GitError> {
    repo.find_remote(name).map_err(|err| {
        if matches!(err.code(), ErrorCode::NotFound) {
            GitError::with_detail(GitErrorKind::RemoteNotFound, name)
        } else {
            GitError::from(err)
        }
    })
}

pub(crate) fn fast_forward(
    repo: &Repository,
    branch: &str,
    from: Oid,
    to: Oid,
) -> Result<PullOutcome, GitError> {
    let object = repo
        .find_object(to, Some(ObjectType::Commit))
        .map_err(GitError::from)?;
    {
        let mut checkout = CheckoutBuilder::new();
        checkout.safe();
        checkout.remove_untracked(false);
        checkout.update_index(true);
        repo.checkout_tree(&object, Some(&mut checkout))
            .map_err(GitError::from)?;
    }

    if let Err(err) = repo.reference(&format!("refs/heads/{branch}"), to, true, "fast-forward") {
        // 引用没更新成功：把工作区还原到旧提交，保证「失败不改工作树」（I2）。
        if let Ok(old) = repo.find_object(from, Some(ObjectType::Commit)) {
            let mut checkout = CheckoutBuilder::new();
            checkout.force();
            checkout.remove_untracked(false);
            let _ = repo.checkout_tree(&old, Some(&mut checkout));
        }
        return Err(GitError::from(err));
    }

    Ok(PullOutcome::FastForward {
        from: from.to_string(),
        to: to.to_string(),
    })
}

fn merge_remote(repo: &Repository, branch: &str, remote_oid: Oid) -> Result<PullOutcome, GitError> {
    let remote_commit = repo.find_commit(remote_oid).map_err(GitError::from)?;
    let annotated = repo
        .find_annotated_commit(remote_oid)
        .map_err(GitError::from)?;
    repo.merge(&[&annotated], None, None)
        .map_err(GitError::from)?;

    let mut index = repo.index().map_err(GitError::from)?;
    if index.has_conflicts() {
        // 冲突时回到 pull 前的 HEAD；pull 前已确认工作区干净，所以 hard reset 是安全且完整的。
        let _ = repo.cleanup_state();
        if let Ok(head) = repo.head()
            && let Ok(object) = head.peel(ObjectType::Commit)
        {
            let _ = repo.reset(&object, ResetType::Hard, None);
        }
        return Ok(PullOutcome::Conflict {
            branch: branch.to_string(),
        });
    }

    let tree_id = index.write_tree().map_err(GitError::from)?;
    let tree = repo.find_tree(tree_id).map_err(GitError::from)?;
    let head_commit = repo
        .head()
        .and_then(|head| head.peel_to_commit())
        .map_err(GitError::from)?;
    let signature = signature(repo)?;
    let oid = repo
        .commit(
            Some("HEAD"),
            &signature,
            &signature,
            &format!("Merge branch '{branch}' from origin"),
            &tree,
            &[&head_commit, &remote_commit],
        )
        .map_err(GitError::from)?;
    repo.cleanup_state().map_err(GitError::from)?;

    Ok(PullOutcome::Merged {
        commit: oid.to_string(),
    })
}

fn signature(repo: &Repository) -> Result<Signature<'static>, GitError> {
    repo.signature()
        .or_else(|_| Signature::now("RimSort", "rimsort@localhost"))
        .map_err(GitError::from)
}

fn commit_info(commit: &git2::Commit<'_>) -> CommitInfo {
    let id = commit.id().to_string();
    let short_id = id.chars().take(7).collect();
    CommitInfo {
        id,
        short_id,
        summary: commit.summary().ok().flatten().unwrap_or("").to_string(),
        author: commit.author().name().unwrap_or("").to_string(),
        time: commit.time().seconds(),
    }
}

fn remote_callbacks(
    options: &GitOptions,
    credentials: Option<BasicCredentials>,
) -> RemoteCallbacks<'static> {
    let deadline = Deadline::from_options(options);
    let progress = options.progress.clone();

    let mut callbacks = RemoteCallbacks::new();
    callbacks.transfer_progress(move |stats| {
        if let Some(sink) = &progress {
            sink(TransferProgress {
                received_objects: stats.received_objects() as u32,
                total_objects: stats.total_objects() as u32,
                indexed_objects: stats.indexed_objects() as u32,
                received_bytes: stats.received_bytes() as u64,
            });
        }
        deadline.check().is_ok()
    });
    callbacks.credentials(move |_url, username_from_url, allowed| {
        if let Some(credentials) = &credentials
            && allowed.contains(CredentialType::USER_PASS_PLAINTEXT)
        {
            return Cred::userpass_plaintext(&credentials.username, credentials.password.expose());
        }
        if allowed.contains(CredentialType::SSH_KEY) {
            return Cred::ssh_key_from_agent(username_from_url.unwrap_or("git"));
        }
        if allowed.contains(CredentialType::USERNAME) {
            return Cred::username(username_from_url.unwrap_or("git"));
        }
        Err(git2::Error::from_str(
            "no supported credential type (提供的凭据仅支持 HTTPS token)",
        ))
    });
    callbacks
}

fn map_operation_error(err: git2::Error, deadline: &Deadline) -> GitError {
    // 回调返回 false 时 libgit2 报的是泛化的 callback error；真正的取消/超时原因在这里。
    if let Err(stop) = deadline.check() {
        return stop;
    }
    GitError::from(err)
}

/// 解析后的仓库地址：去掉 GitHub / GitLab 浏览路径后缀，并给出去重后的仓库名。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedRepoUrl {
    pub clone_url: String,
    /// 仅从 `/tree/<branch>` 或 `/blob/<branch>` 浏览链接里提取；显式参数可覆盖。
    pub branch: Option<String>,
    /// 用作本地模组目录名；保证不含路径分隔符、控制字符与 Windows 保留名。
    pub repo_name: String,
}

/// 解析 Git 仓库地址（ADR 0006 D6）。
///
/// 支持 `http(s)://host/owner/repo[.git]`（含浏览路径后缀）、`git@host:owner/repo.git`、
/// `ssh://` 与 `file://`。拒绝 URL 内嵌凭据（D4：token 绝不拼进 clone URL）。
pub fn parse_repo_url(input: &str) -> Option<ParsedRepoUrl> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(rest) = trimmed.strip_prefix("git@") {
        let (host, path) = rest.split_once(':')?;
        if host.is_empty() || path.is_empty() {
            return None;
        }
        let last = path
            .split(['/', '\\'])
            .rev()
            .find(|segment| !segment.is_empty())?;
        let repo_name = normalize_repo_name(last)?;
        return Some(ParsedRepoUrl {
            clone_url: trimmed.to_string(),
            branch: None,
            repo_name,
        });
    }

    let mut url = url::Url::parse(trimmed).ok()?;
    if url.password().is_some() {
        return None;
    }
    if url.scheme() != "ssh" && !url.username().is_empty() {
        return None;
    }
    match url.scheme() {
        "http" | "https" => parse_browse_url(url),
        "ssh" | "file" => {
            let last = url
                .path_segments()?
                .rev()
                .find(|segment| !segment.is_empty())?;
            let repo_name = normalize_repo_name(last)?;
            url.set_query(None);
            url.set_fragment(None);
            Some(ParsedRepoUrl {
                clone_url: url.to_string(),
                branch: None,
                repo_name,
            })
        }
        _ => None,
    }
}

fn parse_browse_url(mut url: url::Url) -> Option<ParsedRepoUrl> {
    if !url.username().is_empty() || url.host_str().is_none() {
        return None;
    }
    let segments: Vec<String> = url
        .path_segments()?
        .filter(|segment| !segment.is_empty())
        .map(str::to_string)
        .collect();
    if segments.len() < 2 {
        return None;
    }
    let owner = &segments[0];
    let repo_with_ext = &segments[1];
    let repo_name = normalize_repo_name(repo_with_ext)?;
    let branch = match segments.get(2).map(String::as_str) {
        Some(kind) if matches!(kind, "tree" | "blob") && segments.len() >= 4 => {
            Some(segments[3..].join("/"))
        }
        _ => None,
    };
    url.set_path(&format!("/{owner}/{repo_with_ext}"));
    url.set_query(None);
    url.set_fragment(None);
    Some(ParsedRepoUrl {
        clone_url: url.to_string(),
        branch,
        repo_name,
    })
}

fn normalize_repo_name(segment: &str) -> Option<String> {
    let name = segment.strip_suffix(".git").unwrap_or(segment);
    is_safe_repo_name(name).then(|| name.to_string())
}

fn is_safe_repo_name(name: &str) -> bool {
    if name.is_empty()
        || matches!(name, "." | "..")
        || name.trim() != name
        || name.ends_with('.')
        || name.contains(['/', '\\', ':', '\0'])
        || name.chars().any(char::is_control)
    {
        return false;
    }
    let stem = name.split('.').next().unwrap_or(name).to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.as_bytes()[3].is_ascii_digit());
    !reserved
}

#[derive(Clone)]
struct Deadline {
    start: Instant,
    timeout: Option<Duration>,
    cancel: Option<CancelToken>,
}

impl Deadline {
    fn from_options(options: &GitOptions) -> Self {
        Self {
            start: Instant::now(),
            timeout: options.timeout,
            cancel: options.cancel.clone(),
        }
    }

    fn check(&self) -> Result<(), GitError> {
        if self.cancel.as_ref().is_some_and(CancelToken::is_cancelled) {
            return Err(GitError::new(GitErrorKind::Cancelled));
        }
        if let Some(timeout) = self.timeout
            && self.start.elapsed() >= timeout
        {
            return Err(GitError::with_detail(
                GitErrorKind::Timeout,
                format!("超过 {} ms", timeout.as_millis()),
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_repo_urls_and_rejects_unsafe_names_or_embedded_credentials() {
        let https = parse_repo_url("https://github.com/Owner/Repo.git").expect("https");
        assert_eq!(https.clone_url, "https://github.com/Owner/Repo.git");
        assert_eq!(https.repo_name, "Repo");
        assert_eq!(https.branch, None);

        let browse =
            parse_repo_url("https://github.com/Owner/Repo/tree/dev-1.6/docs").expect("tree");
        assert_eq!(browse.clone_url, "https://github.com/Owner/Repo");
        assert_eq!(browse.repo_name, "Repo");
        assert_eq!(browse.branch.as_deref(), Some("dev-1.6/docs"));

        let scp = parse_repo_url("git@github.com:Owner/Repo.git").expect("scp");
        assert_eq!(scp.clone_url, "git@github.com:Owner/Repo.git");
        assert_eq!(scp.repo_name, "Repo");

        let file = parse_repo_url("file:///tmp/mods/Cool.Mod.git").expect("file url");
        assert_eq!(file.clone_url, "file:///tmp/mods/Cool.Mod.git");
        assert_eq!(file.repo_name, "Cool.Mod");

        assert!(parse_repo_url("not-a-url").is_none());
        assert!(parse_repo_url("https://github.com/owner").is_none());
        assert!(parse_repo_url("https://user:pass@github.com/Owner/Repo.git").is_none());
        assert!(parse_repo_url("https://github.com/Owner/CON").is_none());
        assert!(parse_repo_url("file:///tmp/..").is_none());
    }

    #[test]
    fn rejects_relative_destination_that_is_a_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let file = dir.path().join("a-file");
        std::fs::write(&file, b"x").expect("写文件");
        let err = clone_repo("https://example.com/x.git", &file, &CloneOptions::default())
            .expect_err("不应克隆到文件");
        assert_eq!(err.kind(), GitErrorKind::PathNotDirectory);
    }

    #[test]
    fn rejects_non_empty_destination() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("keep.txt"), b"x").expect("写文件");
        let err = clone_repo(
            "https://example.com/x.git",
            dir.path(),
            &CloneOptions::default(),
        )
        .expect_err("不应覆盖非空目录");
        assert_eq!(err.kind(), GitErrorKind::PathNotEmpty);
    }

    #[test]
    fn cancelled_before_start_never_touches_network() {
        let dir = tempfile::tempdir().expect("tempdir");
        let token = CancelToken::new();
        token.cancel();
        let options = CloneOptions {
            git: GitOptions::default().with_cancel(token),
            ..CloneOptions::default()
        };
        let err = clone_repo(
            "https://example.invalid/nope.git",
            &dir.path().join("dest"),
            &options,
        )
        .expect_err("应取消");
        assert_eq!(err.kind(), GitErrorKind::Cancelled);
    }
}
