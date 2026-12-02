//! The search box's syntax, such as `status:failed workflow:order.* customer_id:42
//! after:2026-12-01`. Pure.
//!
//! - `status:`, `workflow:` (`*` matches anything), `after:` and `before:` (UTC dates, inclusive)
//! - `id:` or a bare word: part of a run ID or of an attribute
//! - any other `key:value`: runs whose attribute `key` is exactly `value`
//! - quote a value with spaces (`team:"north west"`), or a whole word that contains a colon

use jiff::civil::Date;

use crate::source::STATUSES;

/// Most attribute conditions one search may carry.
const MAX_ATTRIBUTES: usize = 8;

/// What the search text asks for.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Search {
    /// `status:`
    pub status: Option<String>,
    /// `workflow:`, possibly with `*`.
    pub workflow: Option<String>,
    /// `after:`
    pub from: Option<Date>,
    /// `before:`
    pub through: Option<Date>,
    /// `key:value` pairs that must all match.
    pub attributes: Vec<(String, String)>,
    /// The remaining words, matched against run IDs and attributes.
    pub text: String,
}

/// Read the search box.
///
/// # Errors
///
/// Says which term is wrong, in words fit to show.
pub fn parse(input: &str) -> Result<Search, String> {
    let mut search = Search::default();
    let mut words = Vec::new();
    for (token, quoted_whole) in tokens(input)? {
        let term = if quoted_whole {
            None
        } else {
            token.split_once(':')
        };
        let Some((key, value)) = term else {
            words.push(token);
            continue;
        };
        if key.is_empty() || value.is_empty() {
            return Err(format!(
                "`{token}` needs a name and a value, like `status:failed`."
            ));
        }
        let date = || {
            value
                .parse::<Date>()
                .map_err(|_| format!("`{token}`: dates look like 2026-12-01."))
        };
        match key.to_ascii_lowercase().as_str() {
            "status" => {
                let status = value.to_ascii_lowercase();
                if !STATUSES.contains(&status.as_str()) {
                    return Err(format!(
                        "`{value}` is not a status: use {}.",
                        STATUSES.join(", ")
                    ));
                }
                search.status = Some(status);
            }
            "workflow" => search.workflow = Some(value.to_owned()),
            "after" => search.from = Some(date()?),
            "before" => search.through = Some(date()?),
            "id" => words.push(value.to_owned()),
            _ => {
                if search.attributes.len() == MAX_ATTRIBUTES {
                    return Err(format!("Use at most {MAX_ATTRIBUTES} attribute terms."));
                }
                search.attributes.push((key.to_owned(), value.to_owned()));
            }
        }
    }
    search.text = words.join(" ");
    Ok(search)
}

/// Split on spaces outside double quotes. The flag marks a token that was quoted from its start.
fn tokens(input: &str) -> Result<Vec<(String, bool)>, String> {
    let mut tokens = Vec::new();
    let (mut current, mut quoted, mut whole) = (String::new(), false, false);
    for c in input.chars() {
        match c {
            '"' => {
                whole |= current.is_empty() && !quoted;
                quoted = !quoted;
            }
            c if c.is_whitespace() && !quoted => {
                if !current.is_empty() {
                    tokens.push((std::mem::take(&mut current), whole));
                }
                whole = false;
            }
            c => current.push(c),
        }
    }
    if quoted {
        return Err("A quote is not closed.".to_owned());
    }
    if !current.is_empty() {
        tokens.push((current, whole));
    }
    Ok(tokens)
}

/// Whether `name` matches a workflow filter, where `*` matches anything and case is ignored.
#[must_use]
pub fn workflow_matches(filter: &str, name: &str) -> bool {
    if filter.contains('*') {
        crate::payload::glob(&filter.to_lowercase(), &name.to_lowercase())
    } else {
        filter == name
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terms_words_and_quotes() {
        let search = parse(
            r#"  status:Failed workflow:order.* customer_id:42 after:2026-12-01 before:2026-12-02 abc id:def team:"north west" "a:b" "#,
        )
        .expect("valid");
        assert_eq!(search.status.as_deref(), Some("failed"));
        assert_eq!(search.workflow.as_deref(), Some("order.*"));
        assert_eq!(search.from, "2026-12-01".parse().ok());
        assert_eq!(search.through, "2026-12-02".parse().ok());
        assert_eq!(
            search.attributes,
            [
                ("customer_id".to_owned(), "42".to_owned()),
                ("team".to_owned(), "north west".to_owned())
            ]
        );
        assert_eq!(search.text, "abc def a:b");
        assert_eq!(parse("").expect("empty"), Search::default());
    }

    #[test]
    fn mistakes_are_explained() {
        for (input, hint) in [
            ("status:done", "is not a status"),
            ("after:yesterday", "dates look like"),
            ("status:", "needs a name and a value"),
            ("team:\"x", "not closed"),
            ("a:1 b:1 c:1 d:1 e:1 f:1 g:1 h:1 i:1", "at most 8"),
        ] {
            let error = parse(input).expect_err(input);
            assert!(error.contains(hint), "{input}: {error}");
        }
    }

    #[test]
    fn workflow_wildcards() {
        assert!(workflow_matches("order.*", "order.fulfil"));
        assert!(workflow_matches("*.FULFIL", "order.fulfil"));
        assert!(!workflow_matches("order", "order.fulfil"));
    }
}
