//! Prepares run payloads for the screen: masks secrets, then pretty-prints. Pure.

use serde::Serialize;
use serde_json::Value;

/// Keys that are always masked, whatever the settings say. `*` matches any run of characters.
pub const ALWAYS_MASKED: [&str; 13] = [
    "*password*",
    "*passwd*",
    "*secret*",
    "*token*",
    "*api_key*",
    "*apikey*",
    "*private_key*",
    "*authorization*",
    "*cookie*",
    "card*",
    "cvv",
    "cvc",
    "ssn",
];
const MASK: &str = "••••";
/// Longest text shown for one payload.
const LIMIT: usize = 20_000;

/// A run's stored payloads, as raw JSON text.
#[derive(Debug, Clone, Default)]
pub struct Payload {
    /// The workflow struct.
    pub input: Option<String>,
    /// The logged context values. Hidden context must never be put here.
    pub context: Option<String>,
    /// What the workflow returned.
    pub output: Option<String>,
    /// `(name, output)` of each step or wait that stored one.
    pub steps: Vec<(String, String)>,
    /// The run asked for its data to be deleted when it finished, and it has finished.
    pub purged: bool,
}

/// One block on the page.
#[derive(Debug, Serialize)]
pub struct Block {
    /// What this is.
    pub title: String,
    /// Masked, readable JSON.
    pub json: String,
}

/// Mask and format every payload. `extra` are the app's own patterns.
#[must_use]
pub fn blocks(payload: &Payload, extra: &[String]) -> Vec<Block> {
    let patterns: Vec<String> = ALWAYS_MASKED
        .iter()
        .map(|p| (*p).to_owned())
        .chain(extra.iter().map(|p| p.trim().to_lowercase()))
        .filter(|p| !p.is_empty())
        .collect();
    let named = [
        ("Input", &payload.input),
        ("Context", &payload.context),
        ("Output", &payload.output),
    ];
    let mut blocks: Vec<Block> = named
        .into_iter()
        .filter_map(|(title, text)| {
            Some(Block {
                title: title.to_owned(),
                json: show(text.as_deref()?, &patterns),
            })
        })
        .collect();
    blocks.extend(payload.steps.iter().map(|(name, text)| Block {
        title: format!("Step: {name}"),
        // A step or token named like a secret returns one, often as a bare string with no key.
        json: if matches_any(&patterns, name) {
            MASK.to_owned()
        } else {
            show(text, &patterns)
        },
    }));
    blocks
}

/// Masked pretty JSON. Text that isn't JSON can't be inspected, so none of it is shown.
#[must_use]
pub fn show(text: &str, patterns: &[String]) -> String {
    let Ok(mut value) = serde_json::from_str::<Value>(text) else {
        return "(not JSON, hidden)".to_owned();
    };
    mask(&mut value, patterns);
    let mut pretty = serde_json::to_string_pretty(&value).unwrap_or_default();
    if pretty.len() > LIMIT {
        let mut end = LIMIT;
        while !pretty.is_char_boundary(end) {
            end -= 1;
        }
        pretty.truncate(end);
        pretty.push_str("\n… (truncated)");
    }
    pretty
}

fn mask(value: &mut Value, patterns: &[String]) {
    match value {
        Value::Object(map) => {
            for (key, child) in map.iter_mut() {
                if matches_any(patterns, key) {
                    *child = Value::String(MASK.to_owned());
                } else {
                    mask(child, patterns);
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(|item| mask(item, patterns)),
        _ => {}
    }
}

fn matches_any(patterns: &[String], name: &str) -> bool {
    let name = name.to_lowercase();
    patterns.iter().any(|p| glob(p, &name))
}

/// `*` matches any run of characters; everything else is literal.
pub(crate) fn glob(pattern: &str, text: &str) -> bool {
    let mut parts = pattern.split('*');
    let first = parts.next().unwrap_or_default();
    let Some(mut rest) = text.strip_prefix(first) else {
        return false;
    };
    let mut parts: Vec<&str> = parts.collect();
    let Some(last) = parts.pop() else {
        return rest.is_empty();
    };
    for part in parts {
        let Some(at) = rest.find(part) else {
            return false;
        };
        rest = &rest[at + part.len()..];
    }
    rest.ends_with(last)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn globbing() {
        for (pattern, text, want) in [
            ("cvv", "cvv", true),
            ("cvv", "cvv2", false),
            ("card*", "card_number", true),
            ("card*", "discard", false),
            ("*token*", "api_token_v2", true),
            ("*_key", "api_key", true),
            ("a*b*c", "a-b-c", true),
            ("a*b*c", "a-c-b", false),
        ] {
            assert_eq!(glob(pattern, text), want, "{pattern} {text}");
        }
    }

    #[test]
    fn secrets_are_masked_at_any_depth_and_in_any_case() {
        let out = show(
            r#"{"email":"a@b.c","Password":"x1","nested":[{"API_KEY":"x2","cardNumber":"x3"}],"token":{"v":"x4"}}"#,
            &ALWAYS_MASKED.map(String::from),
        );
        assert!(out.contains("a@b.c"));
        for secret in ["x1", "x2", "x3", "x4"] {
            assert!(!out.contains(secret), "{secret}: {out}");
        }
    }

    #[test]
    fn app_patterns_add_to_the_defaults_and_bare_secrets_hide_by_step_name() {
        let blocks = blocks(
            &Payload {
                input: Some(r#"{"phone":"555","secret":"s1"}"#.into()),
                output: Some("not json s2".into()),
                steps: vec![
                    ("create api_token".into(), r#""sk_live_s3""#.into()),
                    ("charge".into(), r#""ok""#.into()),
                ],
                ..Payload::default()
            },
            &[" Phone ".into()],
        );
        let all: String = blocks.iter().map(|b| b.json.as_str()).collect();
        for secret in ["555", "s1", "s2", "s3"] {
            assert!(!all.contains(secret), "{secret}: {all}");
        }
        assert!(all.contains("\"ok\""));
    }

    #[test]
    fn long_payloads_are_cut_on_a_character_boundary() {
        let text = format!("\"{}\"", "é".repeat(LIMIT));
        assert!(show(&text, &[]).ends_with("(truncated)"));
    }
}
