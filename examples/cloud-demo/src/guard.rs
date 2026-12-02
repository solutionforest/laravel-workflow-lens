//! Abuse prevention for the public demo: per-IP + global sliding-window rate limiting and
//! same-origin / custom-header CSRF protection on demo trigger endpoints.

use std::collections::{HashMap, VecDeque};
use std::net::IpAddr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Maximum demo trigger requests per client IP per minute.
pub const PER_IP_PER_MINUTE: usize = 15;
/// Maximum demo trigger requests across all visitors combined per minute.
pub const GLOBAL_PER_MINUTE: usize = 60;
const WINDOW: Duration = Duration::from_secs(60);
const MAX_TRACKED_IPS: usize = 4096;

#[derive(Debug, Default)]
struct State {
    per_ip: HashMap<IpAddr, VecDeque<Instant>>,
    global: VecDeque<Instant>,
}

/// Thread-safe in-memory rate limiter for demo mutation endpoints.
#[derive(Debug, Default)]
pub struct RateLimiter {
    state: Mutex<State>,
    per_ip_limit: usize,
    global_limit: usize,
}

impl RateLimiter {
    /// Create a limiter with the given per-IP and global per-minute caps.
    #[must_use]
    pub fn new(per_ip_limit: usize, global_limit: usize) -> Self {
        Self {
            state: Mutex::new(State::default()),
            per_ip_limit,
            global_limit,
        }
    }

    /// Record one request from `ip`. Returns `Ok(())` when allowed, or `Err(retry_after_secs)`.
    pub fn check(&self, ip: IpAddr, now: Instant) -> Result<(), u64> {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);

        prune(&mut state.global, now);
        if state.global.len() >= self.global_limit {
            let wait = retry_after(state.global.front().copied(), now);
            return Err(wait);
        }

        // Evict stale IP buckets if many distinct IPs hit the demo, keeping memory bounded.
        if state.per_ip.len() >= MAX_TRACKED_IPS && !state.per_ip.contains_key(&ip) {
            state.per_ip.retain(|_, q| {
                prune(q, now);
                !q.is_empty()
            });
            if state.per_ip.len() >= MAX_TRACKED_IPS {
                return Err(5);
            }
        }

        let bucket = state.per_ip.entry(ip).or_default();
        prune(bucket, now);
        if bucket.len() >= self.per_ip_limit {
            let wait = retry_after(bucket.front().copied(), now);
            return Err(wait);
        }

        bucket.push_back(now);
        state.global.push_back(now);
        Ok(())
    }
}

fn prune(queue: &mut VecDeque<Instant>, now: Instant) {
    while let Some(&oldest) = queue.front() {
        if now.saturating_duration_since(oldest) >= WINDOW {
            queue.pop_front();
        } else {
            break;
        }
    }
}

fn retry_after(oldest: Option<Instant>, now: Instant) -> u64 {
    oldest
        .and_then(|t| WINDOW.checked_sub(now.saturating_duration_since(t)))
        .map_or(1, |d| d.as_secs().max(1))
}

/// Verify that a `POST /demo/*` request carries our custom header (which cross-site HTML forms
/// cannot set) and, if `Origin` is present, that its host matches the `Host` header.
#[must_use]
pub fn is_same_origin(
    custom_header: Option<&str>,
    origin: Option<&str>,
    host: Option<&str>,
) -> bool {
    if custom_header != Some("1") {
        return false;
    }
    let Some(origin) = origin.map(str::trim).filter(|s| !s.is_empty()) else {
        return true;
    };
    let Some(host) = host.map(str::trim).filter(|s| !s.is_empty()) else {
        return false;
    };
    let origin_host = origin
        .strip_prefix("https://")
        .or_else(|| origin.strip_prefix("http://"))
        .map(|rest| rest.split('/').next().unwrap_or_default());
    origin_host.is_some_and(|oh| oh.eq_ignore_ascii_case(host))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enforces_per_ip_and_global_limits_and_recovers_after_window() {
        let limiter = RateLimiter::new(2, 3);
        let ip1: IpAddr = "203.0.113.10".parse().expect("valid ip");
        let ip2: IpAddr = "203.0.113.11".parse().expect("valid ip");
        let t0 = Instant::now();

        assert!(limiter.check(ip1, t0).is_ok());
        assert!(limiter.check(ip1, t0).is_ok());
        assert!(limiter.check(ip1, t0).is_err());

        // Second IP still allowed until global cap (3) is reached.
        assert!(limiter.check(ip2, t0).is_ok());
        assert!(limiter.check(ip2, t0).is_err());

        // After 61 seconds, window clears.
        let t1 = t0 + Duration::from_secs(61);
        assert!(limiter.check(ip1, t1).is_ok());
    }

    #[test]
    fn csrf_guard_requires_custom_header_and_matching_origin() {
        assert!(!is_same_origin(None, None, Some("demo.laravel.cloud")));
        assert!(is_same_origin(Some("1"), None, Some("demo.laravel.cloud")));
        assert!(is_same_origin(
            Some("1"),
            Some("https://demo.laravel.cloud"),
            Some("demo.laravel.cloud")
        ));
        assert!(!is_same_origin(
            Some("1"),
            Some("https://evil.example"),
            Some("demo.laravel.cloud")
        ));
    }
}
