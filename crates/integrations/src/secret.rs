//! 凭据：token 类型、系统凭据库与明文迁移（ADR 0006 D3 / D4、H12）。
//!
//! 设计约束：
//! - `SecretToken` 的 `Debug` / `Display` 永远只输出掩码，任何 `{:?}` 都不会泄露；
//! - 凭据库不可用时**不**回退到新文件，只保留迁移期的 `settings.json` 字段；
//! - 迁移结果是一个可分支的枚举，调用方据此决定是否清空明文与如何提示 UI。

use std::collections::HashMap;
use std::fmt;
use std::sync::Mutex;

/// 系统凭据库中的服务名（ADR 0006 D3）。账户名 = GitHub 用户名。
pub const KEYRING_SERVICE: &str = "riman.github";
/// 更名前（RimSort 时期）的凭据库服务名；只读兼容，避免升级后要求重新填 token（ADR 0033）。
pub const LEGACY_KEYRING_SERVICE: &str = "rimsort.github";

/// 环境变量兜底（CI / 高级用户）。
pub const ENV_TOKEN: &str = "RIMAN_GITHUB_TOKEN";

/// 一段不应出现在日志里的字符串。
///
/// 只提供显式的 `expose()` 取原文，避免 `to_string()` 之类的隐式泄露路径。
#[derive(Clone, PartialEq, Eq)]
pub struct SecretToken(String);

impl SecretToken {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn expose(&self) -> &str {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.trim().is_empty()
    }

    /// UI 用掩码：长度 ≤ 8 时全遮，否则保留末 4 位便于用户确认「是哪一把」。
    pub fn masked(&self) -> String {
        let len = self.0.chars().count();
        if len == 0 {
            return String::new();
        }
        if len <= 8 {
            return "****".to_string();
        }
        let tail: String = self.0.chars().skip(len - 4).collect();
        format!("****{tail}")
    }
}

impl fmt::Debug for SecretToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretToken(")?;
        f.write_str(&self.masked())?;
        f.write_str(")")
    }
}

impl fmt::Display for SecretToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.masked())
    }
}

impl From<String> for SecretToken {
    fn from(value: String) -> Self {
        Self::new(value)
    }
}

/// 凭据库故障。消息里只放后端给的错误文本，不放 token。
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SecretError {
    #[error("系统凭据库不可用：{0}")]
    Unavailable(String),
    #[error("系统凭据库访问失败：{0}")]
    Access(String),
}

/// 凭据存取后端。测试与无桌面环境用 `MemoryStore` / `UnavailableStore`。
pub trait SecretStore: Send + Sync {
    fn get(&self, service: &str, account: &str) -> Result<Option<String>, SecretError>;
    fn set(&self, service: &str, account: &str, secret: &str) -> Result<(), SecretError>;
    fn delete(&self, service: &str, account: &str) -> Result<(), SecretError>;

    /// 供 UI 展示的存储类型（"keyring" / "memory" / "unavailable"）。
    fn backend(&self) -> &'static str;
}

/// 进程内实现：只用于测试与 headless 场景，绝不落盘。
#[derive(Debug, Default)]
pub struct MemoryStore {
    entries: Mutex<HashMap<(String, String), String>>,
}

impl MemoryStore {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<(String, String), String>> {
        self.entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

impl SecretStore for MemoryStore {
    fn get(&self, service: &str, account: &str) -> Result<Option<String>, SecretError> {
        Ok(self
            .lock()
            .get(&(service.to_string(), account.to_string()))
            .cloned())
    }

    fn set(&self, service: &str, account: &str, secret: &str) -> Result<(), SecretError> {
        self.lock().insert(
            (service.to_string(), account.to_string()),
            secret.to_string(),
        );
        Ok(())
    }

    fn delete(&self, service: &str, account: &str) -> Result<(), SecretError> {
        self.lock()
            .remove(&(service.to_string(), account.to_string()));
        Ok(())
    }

    fn backend(&self) -> &'static str {
        "memory"
    }
}

/// 明确的「没有凭据库」后端：Linux 缺 secret-service 或关闭 feature 时使用。
#[derive(Debug, Clone)]
pub struct UnavailableStore {
    reason: String,
}

impl UnavailableStore {
    pub fn new(reason: impl Into<String>) -> Self {
        Self {
            reason: reason.into(),
        }
    }
}

impl SecretStore for UnavailableStore {
    fn get(&self, _service: &str, _account: &str) -> Result<Option<String>, SecretError> {
        Err(SecretError::Unavailable(self.reason.clone()))
    }

    fn set(&self, _service: &str, _account: &str, _secret: &str) -> Result<(), SecretError> {
        Err(SecretError::Unavailable(self.reason.clone()))
    }

    fn delete(&self, _service: &str, _account: &str) -> Result<(), SecretError> {
        Err(SecretError::Unavailable(self.reason.clone()))
    }

    fn backend(&self) -> &'static str {
        "unavailable"
    }
}

/// 系统凭据库（Windows 凭据管理器 / macOS Keychain）。
///
/// Linux 的 secret-service 后端尚未接入（ADR 0006 交接里的已知项）：
/// 没有后端时 `Entry::new` 会返回错误，调用方按 `StoreUnavailable` 降级。
#[cfg(feature = "keyring-store")]
#[derive(Debug, Default)]
pub struct KeyringStore;

#[cfg(feature = "keyring-store")]
impl KeyringStore {
    pub fn new() -> Self {
        Self
    }
}

#[cfg(feature = "keyring-store")]
fn map_keyring_unavailable(err: &keyring::Error) -> bool {
    matches!(
        err,
        keyring::Error::NoStorageAccess(_) | keyring::Error::PlatformFailure(_)
    )
}

#[cfg(feature = "keyring-store")]
fn map_keyring_error(err: keyring::Error) -> SecretError {
    if map_keyring_unavailable(&err) {
        SecretError::Unavailable(err.to_string())
    } else {
        SecretError::Access(err.to_string())
    }
}

#[cfg(feature = "keyring-store")]
impl SecretStore for KeyringStore {
    fn get(&self, service: &str, account: &str) -> Result<Option<String>, SecretError> {
        let entry = keyring::Entry::new(service, account).map_err(map_keyring_error)?;
        match entry.get_password() {
            Ok(secret) => Ok(Some(secret)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(err) => Err(map_keyring_error(err)),
        }
    }

    fn set(&self, service: &str, account: &str, secret: &str) -> Result<(), SecretError> {
        let entry = keyring::Entry::new(service, account).map_err(map_keyring_error)?;
        entry.set_password(secret).map_err(map_keyring_error)
    }

    fn delete(&self, service: &str, account: &str) -> Result<(), SecretError> {
        let entry = keyring::Entry::new(service, account).map_err(map_keyring_error)?;
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(err) => Err(map_keyring_error(err)),
        }
    }

    fn backend(&self) -> &'static str {
        "keyring"
    }
}

/// 当前平台的默认后端。
pub fn system_store() -> Box<dyn SecretStore> {
    #[cfg(feature = "keyring-store")]
    {
        Box::new(KeyringStore::new())
    }
    #[cfg(not(feature = "keyring-store"))]
    {
        Box::new(UnavailableStore::new(
            "未启用 keyring-store：token 只能来自 settings.json 或环境变量",
        ))
    }
}

/// 明文 token 迁移结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MigrationOutcome {
    /// 已写入系统凭据库，调用方应清空 `settings.json` 的 `github_token` 并写 `token_migrated_at`。
    Migrated,
    /// 凭据库里已有值：不覆盖（凭据库优先级更高），明文是否清理由调用方决定。
    AlreadyStored,
    /// 没有明文可迁移。
    NothingToMigrate,
    /// 没有可用的凭据库后端：保留明文，UI 标注「明文存储」。
    StoreUnavailable { reason: String },
    /// 后端拒绝写入（配额、权限等）。
    Rejected { reason: String },
}

impl MigrationOutcome {
    /// 只有真正写入成功才清空明文；其它分支都保持现状，避免把用户的 token 弄丢。
    pub fn should_clear_plaintext(&self) -> bool {
        matches!(self, Self::Migrated)
    }

    /// 机器可读的状态，供 server / UI 映射文案。
    pub fn status(&self) -> &'static str {
        match self {
            Self::Migrated => "migrated",
            Self::AlreadyStored => "already_stored",
            Self::NothingToMigrate => "nothing_to_migrate",
            Self::StoreUnavailable { .. } => "store_unavailable",
            Self::Rejected { .. } => "rejected",
        }
    }
}

/// 把 `settings.json` 里的明文 token 迁移到系统凭据库（ADR 0006 D3）。
///
/// 只做「读明文 → 写凭据库」这一段；清空明文字段与写 `token_migrated_at`
/// 属于设置模块的事务，由调用方在 `Migrated` 分支里完成（H9 原子写）。
pub fn migrate_plaintext_token(
    store: &dyn SecretStore,
    account: &str,
    settings_token: Option<&str>,
) -> MigrationOutcome {
    let account = account.trim();
    if account.is_empty() {
        return MigrationOutcome::Rejected {
            reason: "GitHub 用户名为空，无法确定凭据库账户".to_string(),
        };
    }

    let Some(token) = settings_token.map(str::trim).filter(|t| !t.is_empty()) else {
        return MigrationOutcome::NothingToMigrate;
    };

    for service in [KEYRING_SERVICE, LEGACY_KEYRING_SERVICE] {
        match store.get(service, account) {
            Ok(Some(existing)) if !existing.trim().is_empty() => {
                return MigrationOutcome::AlreadyStored;
            }
            Ok(_) => {}
            Err(SecretError::Unavailable(reason)) | Err(SecretError::Access(reason)) => {
                return MigrationOutcome::StoreUnavailable { reason };
            }
        }
    }

    match store.set(KEYRING_SERVICE, account, token) {
        Ok(()) => MigrationOutcome::Migrated,
        Err(SecretError::Unavailable(reason)) => MigrationOutcome::StoreUnavailable { reason },
        Err(SecretError::Access(reason)) => MigrationOutcome::Rejected { reason },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_and_display_never_show_the_middle_of_a_token() {
        let token = SecretToken::new("ghp_1234567890abcdef");
        let debug = format!("{token:?}");
        let display = format!("{token}");
        assert!(!debug.contains("1234567890"));
        assert!(!display.contains("1234567890"));
        assert!(debug.contains("cdef"));
        assert_eq!(token.masked(), "****cdef");
    }

    #[test]
    fn short_tokens_are_fully_masked() {
        assert_eq!(SecretToken::new("short").masked(), "****");
        assert_eq!(SecretToken::new("").masked(), "");
        assert_eq!(SecretToken::new("12345678").masked(), "****");
    }

    #[test]
    fn migrates_plaintext_into_the_store() {
        let store = MemoryStore::new();
        let outcome = migrate_plaintext_token(&store, "octocat", Some("token-123"));
        assert_eq!(outcome, MigrationOutcome::Migrated);
        assert!(outcome.should_clear_plaintext());
        assert_eq!(
            store.get(KEYRING_SERVICE, "octocat").expect("读取"),
            Some("token-123".to_string())
        );
    }

    #[test]
    fn does_not_overwrite_an_existing_keyring_entry() {
        let store = MemoryStore::new();
        store
            .set(KEYRING_SERVICE, "octocat", "from-keyring")
            .expect("预置");
        let outcome = migrate_plaintext_token(&store, "octocat", Some("from-settings"));
        assert_eq!(outcome, MigrationOutcome::AlreadyStored);
        assert!(!outcome.should_clear_plaintext());
        assert_eq!(
            store.get(KEYRING_SERVICE, "octocat").expect("读取"),
            Some("from-keyring".to_string())
        );
    }

    #[test]
    fn legacy_keyring_entry_also_counts_as_existing() {
        let store = MemoryStore::new();
        store
            .set(LEGACY_KEYRING_SERVICE, "octocat", "from-legacy")
            .expect("预置旧服务名");
        let outcome = migrate_plaintext_token(&store, "octocat", Some("from-settings"));
        assert_eq!(outcome, MigrationOutcome::AlreadyStored);
        assert_eq!(
            store.get(LEGACY_KEYRING_SERVICE, "octocat").expect("读取"),
            Some("from-legacy".to_string())
        );
        assert_eq!(store.get(KEYRING_SERVICE, "octocat").expect("读取"), None);
    }

    #[test]
    fn unavailable_store_keeps_plaintext() {
        let store = UnavailableStore::new("no secret service");
        let outcome = migrate_plaintext_token(&store, "octocat", Some("token"));
        assert_eq!(
            outcome,
            MigrationOutcome::StoreUnavailable {
                reason: "no secret service".to_string()
            }
        );
        assert!(!outcome.should_clear_plaintext());
        assert_eq!(outcome.status(), "store_unavailable");
    }

    #[test]
    fn empty_inputs_are_no_ops() {
        let store = MemoryStore::new();
        assert_eq!(
            migrate_plaintext_token(&store, "octocat", Some("   ")),
            MigrationOutcome::NothingToMigrate
        );
        assert_eq!(
            migrate_plaintext_token(&store, "  ", Some("token")),
            MigrationOutcome::Rejected {
                reason: "GitHub 用户名为空，无法确定凭据库账户".to_string()
            }
        );
    }
}
