//! Small text helpers shared by fetching and Wire copy collapsing.

use regex::Regex;
use std::collections::HashSet;
use std::sync::LazyLock;

static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)<[^>]*>").unwrap());
static SPACE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").unwrap());
/// A full stop after a single capital letter, as in "U.S." or "U.K.".
static DOTTED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b(\p{Lu})\.").unwrap());

/// Turns feed markup into plain text: tags removed, entities decoded,
/// whitespace collapsed.
pub fn plain(markup: &str) -> String {
    let without_tags = TAG.replace_all(markup, " ");
    let decoded = html_escape::decode_html_entities(&without_tags);
    // Some feeds escape twice, so tags can reappear after decoding.
    let without_tags = TAG.replace_all(&decoded, " ");
    let decoded = html_escape::decode_html_entities(&without_tags);
    SPACE.replace_all(decoded.trim(), " ").into_owned()
}

/// Cuts text to at most `max` characters, on a word boundary where possible.
pub fn truncate(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let cut: String = text.chars().take(max).collect();
    let trimmed = match cut.rfind(' ') {
        Some(space) if space > max / 2 => &cut[..space],
        _ => cut.as_str(),
    };
    format!("{}…", trimmed.trim_end_matches([',', ';', ':', ' ']))
}

/// The words of a headline, lower-cased, with punctuation dropped.
pub fn words(text: &str) -> HashSet<String> {
    // "U.S." and "US" are the same word.
    DOTTED.replace_all(text, "$1")
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_string)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_strips_tags_and_decodes_entities() {
        assert_eq!(
            plain("<p>Oil &amp; gas prices&nbsp;rose</p>\n<img src=\"x\"/> on Friday"),
            "Oil & gas prices rose on Friday"
        );
    }

    #[test]
    fn plain_handles_doubly_escaped_markup() {
        assert_eq!(plain("&lt;p&gt;Talks resume&lt;/p&gt;"), "Talks resume");
    }

    #[test]
    fn dotted_abbreviations_are_one_word() {
        assert_eq!(words("U.S. and U.K. envoys"), words("US and UK envoys"));
    }

    #[test]
    fn truncate_cuts_on_a_word_boundary() {
        assert_eq!(truncate("one two three four", 9), "one two…");
        assert_eq!(truncate("short", 9), "short");
    }
}
