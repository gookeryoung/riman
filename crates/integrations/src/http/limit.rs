//! 限速与退避：Steam / GitHub 共用同一套口径（H19、ADR 0005 D2）。
//!
//! - 令牌桶：默认 20 req/s、突发 20；
//! - 指数退避：1s 起，最多 3 次尝试（两次等待 1s / 2s，与 Python 版一致）；
//! - `Retry-After` 优先于指数退避。
//!
//! 这里只做「等多久」的计算，不做 sleep，也不碰网络：时钟由调用方传入，
//! 因此可以用固定 `Instant` 做确定性单测。

use std::time::{Duration, Instant};

/// 令牌桶参数。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RateLimit {
    /// 每秒补充的令牌数（请求速率）。
    pub requests_per_second: f64,
    /// 桶容量：允许的瞬时突发量。
    pub burst: f64,
}

impl Default for RateLimit {
    fn default() -> Self {
        Self {
            requests_per_second: 20.0,
            burst: 20.0,
        }
    }
}

impl RateLimit {
    /// 自定义速率；参数非法时收敛到安全值，避免除零与无上限突发。
    pub fn new(requests_per_second: f64, burst: f64) -> Self {
        Self {
            requests_per_second: if requests_per_second.is_finite() {
                requests_per_second.max(0.001)
            } else {
                20.0
            },
            burst: if burst.is_finite() {
                burst.max(1.0)
            } else {
                1.0
            },
        }
    }
}

/// 令牌桶；`reserve` 返回「还需要等多久」，并把这次请求记成欠账。
#[derive(Debug)]
pub struct TokenBucket {
    rate: f64,
    capacity: f64,
    tokens: f64,
    last: Instant,
}

impl TokenBucket {
    /// 用当前时刻建桶，初始为满桶。
    pub fn new(limit: RateLimit) -> Self {
        Self::at(limit, Instant::now())
    }

    /// 指定起始时刻建桶（测试用）。
    pub fn at(limit: RateLimit, now: Instant) -> Self {
        let limit = RateLimit::new(limit.requests_per_second, limit.burst);
        Self {
            rate: limit.requests_per_second,
            capacity: limit.burst,
            tokens: limit.burst,
            last: now,
        }
    }

    /// 预约一个令牌：返回 0 表示立刻可发，否则是应等待的时长。
    ///
    /// 欠账式实现：先扣令牌，扣成负数时按速率折算等待时间；
    /// 这样并发调用者拿到的是排队顺序，而不是同时被放行。
    pub fn reserve(&mut self, now: Instant) -> Duration {
        self.refill(now);
        self.tokens -= 1.0;
        if self.tokens >= 0.0 {
            Duration::ZERO
        } else {
            Duration::from_secs_f64(-self.tokens / self.rate)
        }
    }

    fn refill(&mut self, now: Instant) {
        let elapsed = now.saturating_duration_since(self.last);
        if elapsed.is_zero() {
            return;
        }
        self.tokens = (self.tokens + elapsed.as_secs_f64() * self.rate).min(self.capacity);
        self.last = now;
    }
}

/// 重试策略：总尝试次数（含首次）与指数退避上限。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RetryPolicy {
    /// 总尝试次数，含第一次；3 表示最多重试 2 次。
    pub max_attempts: u32,
    /// 第一次退避时长。
    pub base_delay: Duration,
    /// 指数退避的上限。
    pub max_delay: Duration,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            max_attempts: 3,
            base_delay: Duration::from_secs(1),
            max_delay: Duration::from_secs(8),
        }
    }
}

impl RetryPolicy {
    /// 第 `attempt` 次失败后的指数退避（`attempt` 从 1 起）。
    pub fn delay(&self, attempt: u32) -> Duration {
        let exponent = attempt.saturating_sub(1).min(16);
        let factor = 2u32.saturating_pow(exponent);
        self.base_delay.saturating_mul(factor).min(self.max_delay)
    }

    /// 有 `Retry-After` 时以服务端为准，否则回退到指数退避。
    pub fn delay_with_retry_after(&self, attempt: u32, retry_after: Option<Duration>) -> Duration {
        retry_after.unwrap_or_else(|| self.delay(attempt))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn burst_is_allowed_then_rate_limits() {
        let start = Instant::now();
        let mut bucket = TokenBucket::at(RateLimit::new(2.0, 2.0), start);
        assert_eq!(bucket.reserve(start), Duration::ZERO);
        assert_eq!(bucket.reserve(start), Duration::ZERO);
        let wait = bucket.reserve(start);
        assert!(
            (wait.as_secs_f64() - 0.5).abs() < 1e-6,
            "第三个请求应等 0.5s，实际 {wait:?}"
        );
    }

    #[test]
    fn refill_restores_tokens() {
        let start = Instant::now();
        let mut bucket = TokenBucket::at(RateLimit::new(10.0, 10.0), start);
        for _ in 0..10 {
            assert_eq!(bucket.reserve(start), Duration::ZERO);
        }
        let later = start + Duration::from_millis(100);
        assert_eq!(
            bucket.reserve(later),
            Duration::ZERO,
            "0.1s 应补回 1 个令牌"
        );
    }

    #[test]
    fn exponential_backoff_caps() {
        let policy = RetryPolicy::default();
        assert_eq!(policy.delay(1), Duration::from_secs(1));
        assert_eq!(policy.delay(2), Duration::from_secs(2));
        assert_eq!(policy.delay(3), Duration::from_secs(4));
        assert_eq!(policy.delay(10), Duration::from_secs(8));
    }

    #[test]
    fn retry_after_wins() {
        let policy = RetryPolicy::default();
        assert_eq!(
            policy.delay_with_retry_after(1, Some(Duration::from_secs(30))),
            Duration::from_secs(30)
        );
        assert_eq!(
            policy.delay_with_retry_after(2, None),
            Duration::from_secs(2)
        );
    }

    #[test]
    fn rate_limit_rejects_zero_rate() {
        let limit = RateLimit::new(0.0, 0.0);
        assert!(limit.requests_per_second > 0.0);
        assert!(limit.burst >= 1.0);
    }
}
