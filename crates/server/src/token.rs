//! 一次性本地访问令牌（ADR 0001 D3）。
//!
//! 目的不是防本机恶意进程，而是防「另一个程序/另一个标签页误调本机 API」。
//! 因此用 `RandomState`（进程随机种子的 SipHash）拼出 256 位，够用且不引依赖；
//! 真正需要密码学强度时再换 `getrandom`，届时这里是一处替换点。

use std::collections::hash_map::RandomState;
use std::fmt;
use std::hash::{BuildHasher, Hash, Hasher};
use std::time::{SystemTime, UNIX_EPOCH};

/// 鉴权请求头；除 `/api/health` 外的端点都要求它。
pub const HEADER: &str = "x-rimsort-token";

#[derive(Clone)]
pub struct Token(String);

impl Token {
    pub fn generate() -> Self {
        let mut value = String::with_capacity(64);
        for round in 0..4u8 {
            let mut hasher = RandomState::new().build_hasher();
            round.hash(&mut hasher);
            std::process::id().hash(&mut hasher);
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
                .hash(&mut hasher);
            value.push_str(&format!("{:016x}", hasher.finish()));
        }
        Self(value)
    }

    /// 测试与 CLI 显式注入用。
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// 定长比较：长度不同直接失败，长度相同则不提前退出。
    pub fn matches(&self, candidate: &str) -> bool {
        let expected = self.0.as_bytes();
        let provided = candidate.as_bytes();
        if expected.len() != provided.len() {
            return false;
        }
        let mut diff = 0u8;
        for (a, b) in expected.iter().zip(provided) {
            diff |= a ^ b;
        }
        diff == 0
    }
}

// 凭据不进日志（H12）：Debug 只留长度。
impl fmt::Debug for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Token(<{} chars>)", self.0.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_tokens_are_long_and_unique() {
        let a = Token::generate();
        let b = Token::generate();
        assert_eq!(a.as_str().len(), 64);
        assert_ne!(a.as_str(), b.as_str());
    }

    #[test]
    fn matches_only_exact_value() {
        let token = Token::new("secret");
        assert!(token.matches("secret"));
        assert!(!token.matches("secreT"));
        assert!(!token.matches("secret "));
        assert!(!token.matches(""));
    }

    #[test]
    fn debug_does_not_leak_secret() {
        let debug = format!("{:?}", Token::new("super-secret"));
        assert!(!debug.contains("super-secret"));
    }
}
