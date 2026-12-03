//! "Open trace": a link into the app's own tracing tool, built from a URL template. Pure.
//!
//! Laravel Rust tags the span of every workflow advance with `workflow.run` and `workflow.name`,
//! so a tool is searched by those tags; there is no single trace ID per run, because each advance
//! is its own queued job.

use std::fmt::Write as _;

use jiff::{SignedDuration, Timestamp};

use crate::source::RunRow;

/// Check a template before saving it. Empty turns the link off.
///
/// # Errors
///
/// Says what is wrong, in words fit to show.
pub fn check(template: &str) -> Result<(), String> {
    if template.is_empty() {
        return Ok(());
    }
    // The browser follows this link, so a `javascript:` or `data:` URL would run in the dashboard.
    if !(template.starts_with("https://") || template.starts_with("http://"))
        || template
            .chars()
            .any(|c| c.is_whitespace() || c.is_control())
    {
        return Err("Trace URL must start with http:// or https:// and contain no spaces.".into());
    }
    if template.len() > 2000 {
        return Err("Trace URL is too long.".into());
    }
    Ok(())
}

/// Fill `{run_id}`, `{workflow}`, `{from_ms}` and `{to_ms}` (a minute either side of the run, in
/// Unix milliseconds). `None` without a usable template.
#[must_use]
pub fn link(template: &str, run: &RunRow, now: Timestamp) -> Option<String> {
    if template.is_empty() || check(template).is_err() {
        return None;
    }
    let margin = SignedDuration::from_secs(60);
    let time = |text: &str| text.parse::<Timestamp>().ok();
    let from = time(&run.created_at).unwrap_or(now) - margin;
    let to = run.finished_at.as_deref().and_then(time).unwrap_or(now) + margin;
    Some(
        template
            .replace("{run_id}", &encode(&run.id))
            .replace("{workflow}", &encode(&run.workflow))
            .replace("{from_ms}", &from.as_millisecond().to_string())
            .replace("{to_ms}", &to.as_millisecond().to_string()),
    )
}

/// Percent-encode everything but RFC 3986's unreserved characters, so a value can't add
/// parameters or change the host.
fn encode(value: &str) -> String {
    value.bytes().fold(String::new(), |mut out, byte| {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
        out
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run() -> RunRow {
        RunRow {
            id: "01a2-run".into(),
            workflow: "order.fulfil&x=1 #é".into(),
            status: "completed".into(),
            error: None,
            wake_at: None,
            created_at: "1970-01-01T00:02:00Z".into(),
            finished_at: Some("1970-01-01T00:03:00Z".into()),
            waiting_for: vec![],
        }
    }

    #[test]
    fn placeholders_are_filled_and_values_cannot_escape_their_place() {
        let url = link(
            "https://t.example/s?id={run_id}&w={workflow}&from={from_ms}&to={to_ms}&q={other}",
            &run(),
            Timestamp::UNIX_EPOCH,
        )
        .expect("a link");
        assert_eq!(
            url,
            "https://t.example/s?id=01a2-run&w=order.fulfil%26x%3D1%20%23%C3%A9&from=60000&to=240000&q={other}"
        );
    }

    #[test]
    fn only_web_links_are_accepted() {
        for bad in [
            "javascript:alert(1)",
            "data:text/html,x",
            "//evil.example",
            "https://a b",
            "ftp://x",
        ] {
            assert!(check(bad).is_err(), "{bad}");
            assert_eq!(link(bad, &run(), Timestamp::UNIX_EPOCH), None);
        }
        assert!(check("").is_ok());
        assert!(check("http://localhost:16686/trace/{run_id}").is_ok());
        assert_eq!(link("", &run(), Timestamp::UNIX_EPOCH), None);
    }
}
