//! Git 错误分类（ADR 0006 D8）。
//!
//! 目标不是「把 libgit2 的消息包一层」，而是让 UI 能回答用户最关心的问题：
//! 是网络、证书、权限，还是本地有改动被拒绝？因此每个错误都有稳定的 `code`，
//! 消息按类别固定，底层细节只放在 `detail` 里且经过脱敏（H12）。

use std::fmt;

use git2::{ErrorClass, ErrorCode};

/// 可分支的错误类别。`code()` 是 UI / 日志用的稳定标识，`message()` 是默认文案。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GitErrorKind {
    Cancelled,
    Timeout,
    Authentication,
    Certificate,
    Dns,
    NotFound,
    Conflict,
    DirtyWorkTree,
    Diverged,
    NonFastForward,
    NotARepository,
    RemoteNotFound,
    RefNotFound,
    PathNotDirectory,
    PathNotEmpty,
    MissingAboutXml,
    InvalidArchive,
    Io,
    Protocol,
    Other,
}

impl GitErrorKind {
    pub const fn code(self) -> &'static str {
        match self {
            Self::Cancelled => "git.cancelled",
            Self::Timeout => "git.timeout",
            Self::Authentication => "git.auth",
            Self::Certificate => "git.tls",
            Self::Dns => "git.dns",
            Self::NotFound => "git.not_found",
            Self::Conflict => "git.conflict",
            Self::DirtyWorkTree => "git.dirty_worktree",
            Self::Diverged => "git.diverged",
            Self::NonFastForward => "git.non_fast_forward",
            Self::NotARepository => "git.not_a_repository",
            Self::RemoteNotFound => "git.remote_not_found",
            Self::RefNotFound => "git.ref_not_found",
            Self::PathNotDirectory => "git.path_not_directory",
            Self::PathNotEmpty => "git.path_not_empty",
            Self::MissingAboutXml => "git.missing_about_xml",
            Self::InvalidArchive => "git.invalid_archive",
            Self::Io => "git.io",
            Self::Protocol => "git.protocol",
            Self::Other => "git.other",
        }
    }

    pub const fn message(self) -> &'static str {
        match self {
            Self::Cancelled => "操作已取消",
            Self::Timeout => "操作超时",
            Self::Authentication => "认证失败：请检查 GitHub token、SSH 密钥或仓库权限",
            Self::Certificate => "TLS 证书校验失败：请检查系统证书或代理设置",
            Self::Dns => "无法解析仓库主机名：请检查网络、DNS 或代理设置",
            Self::NotFound => "仓库或资源不存在",
            Self::Conflict => "合并冲突：已恢复工作区，未做任何改动",
            Self::DirtyWorkTree => "存在未提交的改动：已拒绝拉取，请先提交或还原",
            Self::Diverged => "本地与远端已分叉：不会自动 merge / rebase，请人工处理",
            Self::NonFastForward => "推送被拒绝：远端包含本地没有的提交",
            Self::NotARepository => "不是 Git 仓库",
            Self::RemoteNotFound => "找不到远端",
            Self::RefNotFound => "找不到分支或引用",
            Self::PathNotDirectory => "目标路径不是目录",
            Self::PathNotEmpty => "目标目录非空：为避免覆盖用户文件，已停止",
            Self::MissingAboutXml => "仓库缺少 About/About.xml，不能作为模组安装",
            Self::InvalidArchive => "压缩包无效或包含不安全的路径",
            Self::Io => "文件操作失败",
            Self::Protocol => "Git 协议错误",
            Self::Other => "Git 操作失败",
        }
    }
}

/// 集成层的 Git 错误。`detail` 只放脱敏后的底层信息，用于排查而不是展示给用户。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitError {
    kind: GitErrorKind,
    detail: Option<String>,
}

impl GitError {
    pub fn new(kind: GitErrorKind) -> Self {
        Self { kind, detail: None }
    }

    pub fn with_detail(kind: GitErrorKind, detail: impl Into<String>) -> Self {
        Self {
            kind,
            detail: Some(sanitize(&detail.into())),
        }
    }

    pub fn io(path: impl AsRef<std::path::Path>, source: std::io::Error) -> Self {
        Self::with_detail(
            GitErrorKind::Io,
            format!("{}: {source}", path.as_ref().display()),
        )
    }

    pub fn kind(&self) -> GitErrorKind {
        self.kind
    }

    pub fn code(&self) -> &'static str {
        self.kind.code()
    }

    pub fn message(&self) -> &'static str {
        self.kind.message()
    }

    pub fn detail(&self) -> Option<&str> {
        self.detail.as_deref()
    }
}

impl fmt::Display for GitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.detail {
            Some(detail) if !detail.is_empty() => write!(f, "{}：{detail}", self.kind.message()),
            _ => f.write_str(self.kind.message()),
        }
    }
}

impl std::error::Error for GitError {}

impl From<git2::Error> for GitError {
    fn from(err: git2::Error) -> Self {
        Self::with_detail(classify(&err), err.message())
    }
}

/// 把 libgit2 的错误归到用户能自助处理的类别里（ADR 0006 I4）。
///
/// libgit2 的 `code()` 粒度很粗（很多网络失败都是 `GenericError`），
/// 所以先按消息特征判，再用 code / class 兜底。
pub fn classify(err: &git2::Error) -> GitErrorKind {
    let message = err.message().to_ascii_lowercase();

    if message.contains("authentication")
        || message.contains("401")
        || message.contains("credentials")
        || message.contains("permission denied")
        || err.code() == ErrorCode::Auth
    {
        return GitErrorKind::Authentication;
    }
    if message.contains("certificate")
        || message.contains("ssl")
        || message.contains("tls")
        || message.contains("unknown ca")
        || err.class() == ErrorClass::Ssl
    {
        return GitErrorKind::Certificate;
    }
    if message.contains("resolve")
        || message.contains("name or service not known")
        || message.contains("getaddrinfo")
        || message.contains("no address")
    {
        return GitErrorKind::Dns;
    }
    if message.contains("non-fast-forward")
        || message.contains("nonfastforwardable")
        || message.contains("fastforward")
        || message.contains("not fast-forward")
    {
        return GitErrorKind::NonFastForward;
    }
    if message.contains("conflict") || err.code() == ErrorCode::Conflict {
        return GitErrorKind::Conflict;
    }
    if message.contains("no such remote") || message.contains("remote does not exist") {
        return GitErrorKind::RemoteNotFound;
    }
    if message.contains("reference") && message.contains("not found") {
        return GitErrorKind::RefNotFound;
    }
    if message.contains("not found") || err.code() == ErrorCode::NotFound {
        return GitErrorKind::NotFound;
    }
    if message.contains("corrupt") || message.contains("invalid") {
        return GitErrorKind::Protocol;
    }

    match err.class() {
        ErrorClass::Net | ErrorClass::Http => GitErrorKind::Protocol,
        ErrorClass::Ssl => GitErrorKind::Certificate,
        ErrorClass::Os => GitErrorKind::Io,
        _ => GitErrorKind::Other,
    }
}

/// 脱敏：去掉 URL 里的 userinfo 与形如 GitHub token 的长串（H12）。
pub fn sanitize(text: &str) -> String {
    let redacted = redact_tokens(text);
    let redacted = redact_userinfo(&redacted);
    let mut out = redacted;
    const MAX: usize = 400;
    if out.chars().count() > MAX {
        out = out.chars().take(MAX).collect::<String>() + "…";
    }
    out
}

fn redact_tokens(text: &str) -> String {
    const PREFIXES: [&str; 6] = ["ghp_", "gho_", "ghu_", "ghs_", "ghr_", "github_pat_"];
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(position) = PREFIXES.iter().filter_map(|prefix| rest.find(prefix)).min() {
        out.push_str(&rest[..position]);
        let candidate = &rest[position..];
        let prefix_len = PREFIXES
            .iter()
            .find(|prefix| candidate.starts_with(**prefix))
            .map(|prefix| prefix.len())
            .unwrap_or(0);
        let token_len = candidate[prefix_len..]
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .unwrap_or(candidate.len() - prefix_len);
        out.push_str("[REDACTED]");
        rest = &candidate[prefix_len + token_len..];
    }
    out.push_str(rest);
    out
}

fn redact_userinfo(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(scheme) = rest.find("://") {
        let after = scheme + 3;
        let remainder = &rest[after..];
        let end = remainder
            .find(|c: char| c == '/' || c == '?' || c == '#' || c.is_whitespace())
            .unwrap_or(remainder.len());
        let authority = &remainder[..end];
        if let Some(at) = authority.rfind('@') {
            let userinfo = &authority[..at];
            if userinfo.contains(':') {
                out.push_str(&rest[..after]);
                out.push_str("[REDACTED]@");
                out.push_str(&authority[at + 1..]);
                rest = &remainder[end..];
                continue;
            }
        }
        out.push_str(&rest[..after + end]);
        rest = &remainder[end..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_authentication_failures() {
        let err = git2::Error::from_str("authentication required but no callback set");
        assert_eq!(classify(&err), GitErrorKind::Authentication);
        assert_eq!(GitError::from(err).code(), "git.auth");
    }

    #[test]
    fn classifies_dns_and_tls() {
        assert_eq!(
            classify(&git2::Error::from_str(
                "failed to resolve address for github.com"
            )),
            GitErrorKind::Dns
        );
        assert_eq!(
            classify(&git2::Error::from_str(
                "SSL certificate problem: unable to get local issuer"
            )),
            GitErrorKind::Certificate
        );
    }

    #[test]
    fn classifies_non_fast_forward() {
        assert_eq!(
            classify(&git2::Error::from_str(
                "cannot push non-fastforwardable reference"
            )),
            GitErrorKind::NonFastForward
        );
    }

    #[test]
    fn sanitizes_tokens_and_userinfo() {
        let text = "fetch https://user:ghp_abcdefghijklmnop@github.com/o/r failed";
        let clean = sanitize(text);
        assert!(!clean.contains("ghp_abcdefghijklmnop"));
        assert!(!clean.contains("user:"));
        assert!(clean.contains("[REDACTED]@github.com"));
    }

    #[test]
    fn keeps_plain_urls_intact() {
        let url = "https://github.com/RimSort/RimSort";
        assert_eq!(sanitize(url), url);
    }

    #[test]
    fn display_includes_detail_when_present() {
        let err = GitError::with_detail(GitErrorKind::Io, "permission denied");
        assert!(err.to_string().contains("permission denied"));
        assert_eq!(
            GitError::new(GitErrorKind::Cancelled).to_string(),
            "操作已取消"
        );
    }
}
