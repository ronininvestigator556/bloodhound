//! Fetching feeds and reading Articles out of them.
//!
//! An Article is a headline, a summary and a link. Full text is never read
//! here (see `docs/adr/0003`).

use crate::sources::SourceList;
use crate::text;
use anyhow::{Context, Result, anyhow};
use regex::Regex;
use std::sync::LazyLock;
use std::time::Duration;

/// Sites answer a plain, honest client; several refuse one that pretends to
/// be a browser.
const USER_AGENT: &str = concat!("Bloodhound/", env!("CARGO_PKG_VERSION"), " (personal news reader)");
const TIMEOUT: Duration = Duration::from_secs(25);
const SUMMARY_MAX_CHARS: usize = 500;
/// Feeds keep old items around; anything older than this is not news.
const MAX_AGE_SECS: i64 = 7 * 24 * 3600;
/// A date further ahead than this is a mislabelled time zone, not a scoop.
const MAX_AHEAD_SECS: i64 = 3600;

/// Path segments that mark an item as something other than news. Feeds are
/// chosen to be news feeds, but several mix these in.
const NOT_NEWS: [&str; 6] = ["opinion", "opinions", "commentisfree", "editorial", "sport", "sports"];

static LEADING_TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\([^)]{1,60}\)\s*").unwrap());

/// An Article as read from a feed, before it is stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchedArticle {
    pub source_id: String,
    pub url: String,
    pub headline: String,
    pub summary: String,
    pub byline: Option<String>,
    pub published_at: i64,
}

/// What came of fetching one feed.
#[derive(Debug)]
pub struct FeedResult {
    pub source_id: String,
    pub feed_url: String,
    pub outcome: Result<Vec<FetchedArticle>, String>,
}

/// Fetches every feed in the Source list at once. A feed that fails is
/// reported in its result and does not hold up the others.
pub async fn fetch_all(sources: &SourceList, now: i64) -> Vec<FeedResult> {
    fetch_feeds(feeds(sources).collect(), now).await
}

/// Fetches the given feeds at once, each as a Source id and a feed address.
pub async fn fetch_feeds(feeds: Vec<(String, String)>, now: i64) -> Vec<FeedResult> {
    // Two clients, differing only in TLS library. Some sites refuse the
    // bundled Rust one (Arab News answers 403) and some cannot be reached
    // with the operating system's (IRNA, on macOS). Each feed is tried with
    // the first and, if that fails, with the second.
    let clients = match clients() {
        Ok(clients) => clients,
        Err(error) => {
            return feeds
                .into_iter()
                .map(|(source_id, feed_url)| FeedResult { source_id, feed_url, outcome: Err(error.to_string()) })
                .collect();
        }
    };
    let fetches = feeds.into_iter().map(|(source_id, feed_url)| {
        let clients = clients.clone();
        async move {
            let mut outcome = fetch_one(&clients[0], &source_id, &feed_url, now).await;
            if outcome.is_err() {
                // Report the second failure only if it is all we have.
                outcome = fetch_one(&clients[1], &source_id, &feed_url, now).await.or(outcome);
            }
            FeedResult { source_id, feed_url, outcome: outcome.map_err(|error| format!("{error:#}")) }
        }
    });
    futures::future::join_all(fetches).await
}

/// The two clients every site is tried with: the bundled TLS library first,
/// then the operating system's.
pub(crate) fn clients() -> reqwest::Result<[reqwest::Client; 2]> {
    let builder = || reqwest::Client::builder().user_agent(USER_AGENT).timeout(TIMEOUT);
    Ok([builder().tls_backend_rustls().build()?, builder().tls_backend_native().build()?])
}

fn feeds(sources: &SourceList) -> impl Iterator<Item = (String, String)> + '_ {
    sources
        .all()
        .iter()
        .flat_map(|source| source.feeds.iter().map(move |feed| (source.id.clone(), feed.clone())))
}

async fn fetch_one(client: &reqwest::Client, source_id: &str, feed_url: &str, now: i64) -> Result<Vec<FetchedArticle>> {
    let response = client
        .get(feed_url)
        .header("Accept", "application/rss+xml, application/atom+xml, application/xml, text/xml, */*")
        .send()
        .await
        .context("could not reach the site")?;
    let status = response.status();
    if !status.is_success() {
        return Err(anyhow!("the site answered {status}"));
    }
    let body = response.bytes().await.context("the download was cut short")?;
    parse(source_id, feed_url, &body, now)
}

/// Reads the Articles out of a feed document.
pub fn parse(source_id: &str, feed_url: &str, document: &[u8], now: i64) -> Result<Vec<FetchedArticle>> {
    let feed = feed_rs::parser::parse(document).map_err(|error| anyhow!("not a readable feed: {error}"))?;
    let via_google_news = feed_url.contains("://news.google.com/");

    let mut articles = Vec::new();
    for entry in feed.entries {
        let Some(url) = entry
            .links
            .iter()
            .find(|link| link.rel.as_deref().is_none_or(|rel| rel == "alternate"))
            .or(entry.links.first())
            .map(|link| link.href.trim().to_string())
            .filter(|href| href.starts_with("http"))
        else {
            continue;
        };
        if is_not_news(&url) {
            continue;
        }

        let mut headline = entry.title.map(|title| text::plain(&title.content)).unwrap_or_default();
        let mut summary = entry
            .summary
            .map(|summary| summary.content)
            .or_else(|| entry.content.and_then(|content| content.body))
            .map(|markup| text::truncate(&text::plain(&markup), SUMMARY_MAX_CHARS))
            .unwrap_or_default();
        if via_google_news {
            // Google News appends " - Publisher" to the headline and repeats
            // the headline as the summary.
            if let Some(cut) = headline.rfind(" - ") {
                headline.truncate(cut);
            }
            summary.clear();
            // A page with no title of its own comes through as "- Publisher".
            // So does a site's list of its own pages: "December 2026 Archive".
            if headline.starts_with("- ") || headline.ends_with(" Archive") || headline.ends_with(" Archives") {
                continue;
            }
        }
        // Agencies prefix updates with tags such as "(LEAD)" or "(2nd LD)".
        if let Some(tag) = LEADING_TAG.find(&headline) {
            if tag.as_str().to_uppercase().contains("EDITORIAL") {
                continue;
            }
            headline = headline[tag.end()..].to_string();
        }
        if headline.is_empty() {
            continue;
        }
        if summary == headline {
            summary.clear();
        }

        let byline = entry
            .authors
            .iter()
            .filter_map(|author| author.name.as_deref())
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .collect::<Vec<_>>()
            .join(", ");

        let stated = entry.published.or(entry.updated).map(|time| time.timestamp().as_second());
        let published_at = match stated {
            Some(at) if at <= now + MAX_AHEAD_SECS => at,
            _ => now,
        };
        if published_at < now - MAX_AGE_SECS {
            continue;
        }

        articles.push(FetchedArticle {
            source_id: source_id.to_string(),
            url,
            headline,
            summary,
            byline: (!byline.is_empty()).then_some(byline),
            published_at,
        });
    }
    Ok(articles)
}

fn is_not_news(url: &str) -> bool {
    let path = url.split_once("://").map_or(url, |(_, rest)| rest);
    let path = path.split(['?', '#']).next().unwrap_or(path);
    path.split('/').skip(1).any(|segment| NOT_NEWS.contains(&segment.to_lowercase().as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;

    // 2026-12-04 06:00:00 UTC
    const NOW: i64 = 1_796_364_000;

    fn rss(items: &str) -> String {
        format!(
            r#"<?xml version="1.0"?><rss version="2.0" xmlns:dc="http://purl.org/dc/elements/1.1/">
            <channel><title>Feed</title><link>https://example.com</link><description>d</description>{items}</channel></rss>"#
        )
    }

    fn only(articles: Vec<FetchedArticle>) -> FetchedArticle {
        assert_eq!(articles.len(), 1, "{articles:?}");
        articles.into_iter().next().unwrap()
    }

    #[test]
    fn an_article_is_a_headline_a_summary_and_a_link() {
        let document = rss(
            r#"<item><title>Talks resume in Geneva</title>
            <link>https://example.com/world/talks</link>
            <description>&lt;p&gt;Delegations met for a &lt;b&gt;second&lt;/b&gt; day.&lt;/p&gt;</description>
            <dc:creator>Reuters</dc:creator>
            <pubDate>Fri, 04 Dec 2026 05:00:00 GMT</pubDate></item>"#,
        );
        let article = only(parse("bbc", "https://example.com/feed", document.as_bytes(), NOW).unwrap());
        assert_eq!(article.source_id, "bbc");
        assert_eq!(article.headline, "Talks resume in Geneva");
        assert_eq!(article.summary, "Delegations met for a second day.");
        assert_eq!(article.url, "https://example.com/world/talks");
        assert_eq!(article.byline.as_deref(), Some("Reuters"));
        assert_eq!(article.published_at, NOW - 3600);
    }

    #[test]
    fn google_news_items_lose_the_publisher_suffix_and_the_repeated_summary() {
        let document = rss(
            r#"<item><title>Oil extends decline - sources say - Reuters</title>
            <link>https://news.google.com/rss/articles/abc</link>
            <description>Oil extends decline - sources say&amp;nbsp;&amp;nbsp;Reuters</description>
            <pubDate>Fri, 04 Dec 2026 05:00:00 GMT</pubDate></item>"#,
        );
        let feed_url = "https://news.google.com/rss/search?q=site:reuters.com";
        let article = only(parse("reuters", feed_url, document.as_bytes(), NOW).unwrap());
        assert_eq!(article.headline, "Oil extends decline - sources say");
        assert_eq!(article.summary, "");
    }

    #[test]
    fn a_date_in_the_future_or_missing_becomes_the_time_of_fetching() {
        let document = rss(
            r#"<item><title>Mislabelled zone</title><link>https://example.com/a</link>
            <pubDate>Fri, 04 Dec 2026 15:00:00 GMT</pubDate></item>
            <item><title>No date at all</title><link>https://example.com/b</link></item>"#,
        );
        let articles = parse("x", "https://example.com/feed", document.as_bytes(), NOW).unwrap();
        assert_eq!(articles.iter().map(|a| a.published_at).collect::<Vec<_>>(), [NOW, NOW]);
    }

    #[test]
    fn opinion_and_sport_are_left_out() {
        let document = rss(
            r#"<item><title>Why the talks will fail</title><link>https://example.com/opinion/talks</link></item>
            <item><title>Cup final ends level</title><link>https://example.com/sport/football/final</link></item>
            <item><title>Talks resume in Geneva</title><link>https://example.com/world/talks</link></item>"#,
        );
        let article = only(parse("x", "https://example.com/feed", document.as_bytes(), NOW).unwrap());
        assert_eq!(article.headline, "Talks resume in Geneva");
    }

    #[test]
    fn an_agencys_update_tag_is_dropped_from_the_headline() {
        let document = rss(
            r#"<item><title>(2nd LD) Top court finalizes prison term</title><link>https://example.com/a</link></item>
            <item><title>(EDITORIAL from Korea JoongAng Daily on Dec. 4)</title><link>https://example.com/b</link></item>"#,
        );
        let article = only(parse("yonhap", "https://example.com/feed", document.as_bytes(), NOW).unwrap());
        assert_eq!(article.headline, "Top court finalizes prison term");
    }

    #[test]
    fn items_older_than_a_week_are_left_out() {
        let document = rss(
            r#"<item><title>Old news</title><link>https://example.com/old</link>
            <pubDate>Fri, 20 Nov 2026 05:00:00 GMT</pubDate></item>"#,
        );
        assert!(parse("x", "https://example.com/feed", document.as_bytes(), NOW).unwrap().is_empty());
    }

    #[test]
    fn something_that_is_not_a_feed_is_an_error() {
        let error = parse("x", "https://example.com/feed", b"<html>Access denied</html>", NOW).unwrap_err();
        assert!(error.to_string().contains("not a readable feed"), "{error}");
    }
}
