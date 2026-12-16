//! HTTP 侧公共约定：User-Agent 与 `Retry-After` 解析。
//!
//! 放在这里而不是各通道里各写一遍，是为了让「限速与退避」（H19）只有一个口径。
//! `client` / `limit` 是 ADR 0005 的通用异步客户端与令牌桶；测试只连回环 mock（H14）。

pub mod client;
pub mod limit;

pub use client::{
    ConditionalHeaders, DownloadOutcome, DownloadValidators, HttpClient, HttpClientConfig,
};

use std::time::Duration;

/// 对 Steam / GitHub 的统一 UA；版本取自本 crate。
pub fn user_agent() -> String {
    format!(
        "RimSort/{} (+https://github.com/RimSort/RimSort)",
        env!("CARGO_PKG_VERSION")
    )
}

/// 解析 `Retry-After`：既支持秒数，也支持 HTTP-date。
///
/// 只做「能不能等到一个明确的时长」这一件事；解析不出来返回 `None`，
/// 调用方回退到指数退避，而不是猜一个数字。
pub fn retry_after(value: &str) -> Option<Duration> {
    let value = value.trim();
    if value.is_empty() {
        return None;
    }
    if let Ok(seconds) = value.parse::<u64>() {
        return Some(Duration::from_secs(seconds));
    }
    parse_http_date(value).map(|when| {
        when.duration_since(std::time::SystemTime::now())
            .unwrap_or(Duration::ZERO)
    })
}

/// 解析 `Sun, 06 Nov 1994 08:49:37 GMT` 形式的日期（RFC 7231 IMF-fixdate）。
fn parse_http_date(value: &str) -> Option<std::time::SystemTime> {
    let mut parts = value.split_whitespace();
    let _weekday = parts.next()?;
    let day = parts.next()?.trim_end_matches(',').parse::<u64>().ok()?;
    let month = match parts.next()? {
        "Jan" => 1,
        "Feb" => 2,
        "Mar" => 3,
        "Apr" => 4,
        "May" => 5,
        "Jun" => 6,
        "Jul" => 7,
        "Aug" => 8,
        "Sep" => 9,
        "Oct" => 10,
        "Nov" => 11,
        "Dec" => 12,
        _ => return None,
    };
    let year = parts.next()?.parse::<i32>().ok()?;
    let clock = parts.next()?;
    let mut clock_parts = clock.split(':');
    let hour = clock_parts.next()?.parse::<i64>().ok()?;
    let minute = clock_parts.next()?.parse::<i64>().ok()?;
    let second = clock_parts.next()?.parse::<i64>().ok()?;
    if parts.next()? != "GMT" {
        return None;
    }

    let days = days_from_civil(year, month, day);
    let seconds = days * 86_400 + hour * 3_600 + minute * 60 + second;
    let unix_epoch = std::time::UNIX_EPOCH;
    Some(if seconds >= 0 {
        unix_epoch + Duration::from_secs(u64::try_from(seconds).ok()?)
    } else {
        unix_epoch - Duration::from_secs(u64::try_from(-seconds).ok()?)
    })
}

/// 公历日期 → 1970-01-01 起的天数（Howard Hinnant 的 `days_from_civil`）。
fn days_from_civil(year: i32, month: u64, day: u64) -> i64 {
    let year = i64::from(year) - i64::from(month <= 2);
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = year - era * 400;
    let month = i64::try_from(month).unwrap_or(1);
    let day = i64::try_from(day).unwrap_or(1);
    let day_of_year = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_seconds() {
        assert_eq!(retry_after(" 120 "), Some(Duration::from_secs(120)));
        assert_eq!(retry_after("0"), Some(Duration::from_secs(0)));
    }

    #[test]
    fn rejects_garbage() {
        assert_eq!(retry_after(""), None);
        assert_eq!(retry_after("soon"), None);
        assert_eq!(retry_after("-5"), None);
    }

    #[test]
    fn parses_http_date_in_the_past_as_zero() {
        let wait = retry_after("Sun, 06 Nov 1994 08:49:37 GMT");
        assert_eq!(wait, Some(Duration::ZERO), "过去的日期等价于立刻重试");
    }

    #[test]
    fn user_agent_contains_version() {
        let ua = user_agent();
        assert!(ua.starts_with("RimSort/"));
        assert!(ua.contains(env!("CARGO_PKG_VERSION")));
    }
}
