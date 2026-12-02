//! Access rules and runtime settings. Pure logic, no framework types.

use serde::{Deserialize, Serialize};
use std::net::IpAddr;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Allow,
    Deny,
}

/// One access rule. `cidr` is an address (`10.0.0.5`) or network (`10.0.0.0/8`, `::1/128`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rule {
    pub action: Action,
    pub cidr: String,
}

/// Alert thresholds, channels, and cooldown for Slack webhook and email notifications.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AlertSettings {
    /// Master switch for alert notifications.
    pub enabled: bool,
    /// Incoming Slack webhook URL (`https://hooks.slack.com/services/...`), empty to disable.
    pub slack_webhook: String,
    /// Comma-separated email recipients, empty to disable.
    pub mail_to: String,
    /// Alert when failed / finished reaches this percentage (1..=100).
    pub failure_rate_percent: u8,
    /// Minimum finished runs in the evaluation window before checking failure rate.
    pub min_runs: u32,
    /// Alert when overdue runs reach at least this count.
    pub overdue_threshold: u32,
    /// Alert when the `workflow:recover` heartbeat is older than this many minutes.
    pub heartbeat_max_age_minutes: u32,
    /// Minimum minutes between repeat notifications for the same alert key.
    pub cooldown_minutes: u32,
}

impl Default for AlertSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            slack_webhook: String::new(),
            mail_to: String::new(),
            failure_rate_percent: 20,
            min_runs: 5,
            overdue_threshold: 1,
            heartbeat_max_age_minutes: 15,
            cooldown_minutes: 30,
        }
    }
}

/// What the settings panel edits. Persisted by a [`crate::SettingsStore`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Master switch. When off the dashboard answers 404; only the settings page stays reachable (to allowed IPs).
    pub enabled: bool,
    /// When on, the settings panel is the only thing that can change state (no run actions).
    pub read_only: bool,
    /// Opt-in Prometheus scrape endpoint at `<prefix>/metrics` (still guarded by IP rules).
    pub prometheus: bool,
    /// Alert channels, thresholds and cooldown.
    pub alerts: AlertSettings,
    /// Evaluated top to bottom, first match wins. No match: allowed only if there are no `Allow` rules.
    pub rules: Vec<Rule>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: true,
            read_only: true,
            prometheus: false,
            alerts: AlertSettings::default(),
            rules: vec![
                Rule {
                    action: Action::Allow,
                    cidr: "127.0.0.1/32".into(),
                },
                Rule {
                    action: Action::Allow,
                    cidr: "::1/128".into(),
                },
            ],
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Access {
    Allowed,
    Blocked,
}

impl Settings {
    pub fn check(&self, ip: IpAddr) -> Access {
        for rule in &self.rules {
            if matches(&rule.cidr, ip) {
                return match rule.action {
                    Action::Allow => Access::Allowed,
                    Action::Deny => Access::Blocked,
                };
            }
        }
        if self.rules.iter().any(|r| r.action == Action::Allow) {
            Access::Blocked
        } else {
            Access::Allowed
        }
    }
}

/// Validate a rule's address text.
pub fn parse_cidr(text: &str) -> Option<(IpAddr, u8)> {
    let (addr, bits) = match text.split_once('/') {
        Some((a, b)) => (a, Some(b.parse::<u8>().ok()?)),
        None => (text, None),
    };
    let ip: IpAddr = addr.trim().parse().ok()?;
    let max = if ip.is_ipv4() { 32 } else { 128 };
    let bits = bits.unwrap_or(max);
    (bits <= max).then_some((ip, bits))
}

fn matches(cidr: &str, ip: IpAddr) -> bool {
    let Some((net, bits)) = parse_cidr(cidr) else {
        return false;
    };
    match (net, ip) {
        (IpAddr::V4(n), IpAddr::V4(i)) => {
            mask(u32::from(n) as u128, u32::from(i) as u128, bits, 32)
        }
        (IpAddr::V6(n), IpAddr::V6(i)) => mask(u128::from(n), u128::from(i), bits, 128),
        (IpAddr::V6(n), IpAddr::V4(i)) => {
            mask(u128::from(n), u128::from(i.to_ipv6_mapped()), bits, 128)
        }
        (IpAddr::V4(n), IpAddr::V6(i)) => i
            .to_ipv4_mapped()
            .is_some_and(|i| mask(u32::from(n) as u128, u32::from(i) as u128, bits, 32)),
    }
}

fn mask(net: u128, ip: u128, bits: u8, width: u8) -> bool {
    if bits == 0 {
        return true;
    }
    let shift = u32::from(width - bits);
    (net >> shift) == (ip >> shift)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    #[test]
    fn default_allows_only_localhost() {
        let s = Settings::default();
        assert_eq!(s.check(ip("127.0.0.1")), Access::Allowed);
        assert_eq!(s.check(ip("::1")), Access::Allowed);
        assert_eq!(s.check(ip("10.1.2.3")), Access::Blocked);
    }

    #[test]
    fn first_match_wins_and_cidr_works() {
        let s = Settings {
            rules: vec![
                Rule {
                    action: Action::Deny,
                    cidr: "10.0.0.5".into(),
                },
                Rule {
                    action: Action::Allow,
                    cidr: "10.0.0.0/8".into(),
                },
            ],
            ..Settings::default()
        };
        assert_eq!(s.check(ip("10.0.0.5")), Access::Blocked);
        assert_eq!(s.check(ip("10.9.9.9")), Access::Allowed);
        assert_eq!(s.check(ip("11.0.0.1")), Access::Blocked);
    }

    #[test]
    fn deny_only_rules_allow_everyone_else() {
        let s = Settings {
            rules: vec![Rule {
                action: Action::Deny,
                cidr: "1.2.3.0/24".into(),
            }],
            ..Settings::default()
        };
        assert_eq!(s.check(ip("1.2.3.4")), Access::Blocked);
        assert_eq!(s.check(ip("8.8.8.8")), Access::Allowed);
    }

    #[test]
    fn parses_and_rejects_cidr() {
        assert!(parse_cidr("10.0.0.0/8").is_some());
        assert!(parse_cidr("10.0.0.0/33").is_none());
        assert!(parse_cidr("nope").is_none());
        assert!(parse_cidr("::1/128").is_some());
    }

    #[test]
    fn zero_prefix_matches_all() {
        assert!(matches("0.0.0.0/0", ip("9.9.9.9")));
    }

    #[test]
    fn ipv4_mapped_v6_matches_v4_rule() {
        assert!(matches("::ffff:10.0.0.0/104", ip("10.1.1.1")));
    }
}
