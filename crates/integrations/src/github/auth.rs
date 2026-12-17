//! GitHub 凭据解析与使用边界（ADR 0006 D3 / D4、H12）。
//!
//! 解析顺序按 ADR：系统凭据库 → `settings.json` → 环境变量。
//! 环境变量排最后不是笔误：它是 CI / 高级用户的兜底，桌面端以凭据库为准，
//! 避免一个过期的 shell 变量悄悄覆盖用户在 UI 里设置的 token。

use url::Url;

use crate::secret::{ENV_TOKEN, SecretStore, SecretToken};

/// token 的来源。UI 需要区分「凭据库里的」和「明文存的」。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenSource {
    Keyring,
    Settings,
    Environment,
    None,
}

impl TokenSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Keyring => "keyring",
            Self::Settings => "settings",
            Self::Environment => "environment",
            Self::None => "none",
        }
    }

    /// 明文来源需要在 UI 上标注风险（ADR 0006 D3 的降级路径）。
    pub fn is_plaintext(self) -> bool {
        matches!(self, Self::Settings | Self::Environment)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedToken {
    pub token: Option<SecretToken>,
    pub source: TokenSource,
}

impl ResolvedToken {
    pub fn none() -> Self {
        Self {
            token: None,
            source: TokenSource::None,
        }
    }

    pub fn is_some(&self) -> bool {
        self.token.is_some()
    }
}

/// 按 ADR 0006 的顺序解析 token。
///
/// 凭据库读取失败（Linux 没有 secret-service 等）不阻断：继续看 settings / 环境变量，
/// 最终 `source` 会如实反映用了哪一条。
pub fn resolve_token(
    store: &dyn SecretStore,
    account: &str,
    settings_token: Option<&str>,
    env_token: Option<&str>,
) -> ResolvedToken {
    if !account.trim().is_empty() {
        for service in [
            crate::secret::KEYRING_SERVICE,
            crate::secret::LEGACY_KEYRING_SERVICE,
        ] {
            if let Ok(Some(secret)) = store.get(service, account.trim()) {
                let secret = secret.trim();
                if !secret.is_empty() {
                    return ResolvedToken {
                        token: Some(SecretToken::new(secret)),
                        source: TokenSource::Keyring,
                    };
                }
            }
        }
    }

    if let Some(secret) = settings_token.map(str::trim).filter(|s| !s.is_empty()) {
        return ResolvedToken {
            token: Some(SecretToken::new(secret)),
            source: TokenSource::Settings,
        };
    }

    if let Some(secret) = env_token.map(str::trim).filter(|s| !s.is_empty()) {
        return ResolvedToken {
            token: Some(SecretToken::new(secret)),
            source: TokenSource::Environment,
        };
    }

    ResolvedToken::none()
}

/// 从进程环境读取兜底 token。
pub fn env_token() -> Option<String> {
    std::env::var(ENV_TOKEN).ok()
}

/// 凭据只允许发往 `https://github.com` / `https://api.github.com`。
///
/// 额外放行回环地址，且必须由配置显式打开（`allow_loopback_credentials`）：
/// 它只服务于本地 mock 测试，不改变「凭据不出本机」这条线。
pub fn credentials_allowed(url: &Url, allow_loopback: bool) -> bool {
    if url.scheme() == "https"
        && let Some("github.com" | "api.github.com" | "www.github.com") = url.host_str()
    {
        return true;
    }

    if allow_loopback {
        return is_loopback(url);
    }
    false
}

fn is_loopback(url: &Url) -> bool {
    let Some(host) = url.host_str() else {
        return false;
    };
    if host.eq_ignore_ascii_case("localhost") {
        return true;
    }
    host.parse::<std::net::IpAddr>()
        .map(|ip| ip.is_loopback())
        .unwrap_or(false)
}

/// UI 展示用的掩码；`SecretToken::masked` 的快捷方式。
pub fn mask_token(token: &str) -> String {
    SecretToken::new(token).masked()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secret::{KEYRING_SERVICE, MemoryStore};

    #[test]
    fn keyring_wins_over_settings_and_env() {
        let store = MemoryStore::new();
        store
            .set(KEYRING_SERVICE, "octocat", "from-keyring")
            .expect("预置");
        let resolved = resolve_token(&store, "octocat", Some("from-settings"), Some("from-env"));
        assert_eq!(resolved.source, TokenSource::Keyring);
        assert_eq!(resolved.token.expect("token").expose(), "from-keyring");
    }

    #[test]
    fn legacy_keyring_service_still_resolves() {
        let store = MemoryStore::new();
        store
            .set(
                crate::secret::LEGACY_KEYRING_SERVICE,
                "octocat",
                "from-legacy-keyring",
            )
            .expect("预置旧服务名");
        let resolved = resolve_token(&store, "octocat", Some("from-settings"), None);
        assert_eq!(resolved.source, TokenSource::Keyring);
        assert_eq!(
            resolved.token.expect("token").expose(),
            "from-legacy-keyring"
        );
    }

    #[test]
    fn falls_back_settings_then_env() {
        let store = MemoryStore::new();
        let settings = resolve_token(&store, "octocat", Some("from-settings"), Some("from-env"));
        assert_eq!(settings.source, TokenSource::Settings);

        let env = resolve_token(&store, "octocat", Some("  "), Some("from-env"));
        assert_eq!(env.source, TokenSource::Environment);

        let none = resolve_token(&store, "octocat", None, None);
        assert_eq!(none.source, TokenSource::None);
        assert!(!none.is_some());
    }

    #[test]
    fn unavailable_store_falls_through_to_env() {
        let store = crate::secret::UnavailableStore::new("no backend");
        let resolved = resolve_token(&store, "octocat", None, Some("from-env"));
        assert_eq!(resolved.source, TokenSource::Environment);
    }

    #[test]
    fn credentials_only_for_github_and_explicit_loopback() {
        let github = Url::parse("https://api.github.com/repos/o/r").expect("url");
        assert!(credentials_allowed(&github, false));

        let http_github = Url::parse("http://api.github.com/repos/o/r").expect("url");
        assert!(!credentials_allowed(&http_github, false));

        let evil = Url::parse("https://github.com.evil.example/x").expect("url");
        assert!(!credentials_allowed(&evil, false));

        let local = Url::parse("http://127.0.0.1:8080/repos/o/r").expect("url");
        assert!(!credentials_allowed(&local, false));
        assert!(credentials_allowed(&local, true));
    }

    #[test]
    fn masks_token_for_display() {
        assert_eq!(mask_token("ghp_1234567890abcdef"), "****cdef");
        assert_eq!(mask_token("short"), "****");
    }
}
