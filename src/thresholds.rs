//! Per-workflow alert thresholds: one rule per line, such as `order.* failure_rate=10 p95=30s`.
//! Pure.

/// Most rules the settings accept.
const MAX_RULES: usize = 50;

/// Limits for the workflows a pattern matches.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Threshold {
    /// Workflow name, where `*` matches anything.
    pub pattern: String,
    /// Alert when failed / finished reaches this percentage.
    pub failure_rate: Option<u8>,
    /// Alert when the 95th percentile duration reaches this many milliseconds.
    pub p95_ms: Option<u64>,
}

/// How one workflow did in the last hour.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorkflowFigure {
    /// The workflow's name.
    pub workflow: String,
    /// Runs that finished.
    pub finished: u64,
    /// Of those, runs that failed.
    pub failed: u64,
    /// 95th percentile start-to-finish time.
    pub p95_ms: u64,
}

/// Read the rules.
///
/// # Errors
///
/// Names the first line that is wrong, in words fit to show.
pub fn parse(text: &str) -> Result<Vec<Threshold>, String> {
    let mut rules = Vec::new();
    for (number, line) in text.lines().enumerate() {
        let mut words = line.split_whitespace();
        let Some(pattern) = words.next() else {
            continue;
        };
        let wrong = |why: &str| format!("Workflow rule line {}: {why}", number + 1);
        let mut rule = Threshold {
            pattern: pattern.to_owned(),
            failure_rate: None,
            p95_ms: None,
        };
        for word in words {
            match word.split_once('=') {
                Some(("failure_rate", value)) => {
                    let percent = value.trim_end_matches('%').parse::<u8>().ok();
                    rule.failure_rate = Some(
                        percent
                            .filter(|p| (1..=100).contains(p))
                            .ok_or_else(|| wrong("failure_rate is 1 to 100."))?,
                    );
                }
                Some(("p95", value)) => {
                    rule.p95_ms = Some(
                        duration_ms(value)
                            .ok_or_else(|| wrong("p95 looks like 500ms, 30s, 5m or 2h."))?,
                    );
                }
                _ => return Err(wrong("use failure_rate=10 or p95=30s.")),
            }
        }
        if rule.failure_rate.is_none() && rule.p95_ms.is_none() {
            return Err(wrong("give failure_rate, p95, or both."));
        }
        if rules.len() == MAX_RULES {
            return Err(format!("Use at most {MAX_RULES} workflow rules."));
        }
        rules.push(rule);
    }
    Ok(rules)
}

fn duration_ms(text: &str) -> Option<u64> {
    let split = text.find(|c: char| !c.is_ascii_digit())?;
    let (number, unit) = text.split_at(split);
    let scale = match unit {
        "ms" => 1,
        "s" => 1_000,
        "m" => 60_000,
        "h" => 3_600_000,
        _ => return None,
    };
    number
        .parse::<u64>()
        .ok()?
        .checked_mul(scale)
        .filter(|ms| *ms > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rules_are_read_line_by_line() {
        let rules =
            parse("order.* failure_rate=10% p95=30s\n\n  email.drip   p95=2h \n").expect("valid");
        assert_eq!(rules.len(), 2);
        assert_eq!(
            (rules[0].failure_rate, rules[0].p95_ms),
            (Some(10), Some(30_000))
        );
        assert_eq!(rules[1].p95_ms, Some(7_200_000));
        assert!(parse("").expect("empty").is_empty());
    }

    #[test]
    fn mistakes_name_the_line() {
        for bad in [
            "order",
            "order failure_rate=0",
            "order failure_rate=101",
            "order p95=30",
            "order p95=0s",
            "order p95=99999999999999999999h",
            "order colour=red",
        ] {
            let error = parse(&format!("ok p95=1s\n{bad}")).expect_err(bad);
            assert!(error.contains("line 2"), "{bad}: {error}");
        }
    }
}
