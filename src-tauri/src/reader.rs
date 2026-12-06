//! Reads the full text of an Article from its web page, for the Briefing
//! writer only (see `docs/adr/0003`).
//!
//! The text is handed to the writer and dropped. It is never stored and
//! never shown: in Bloodhound an Article is a headline, a summary and a link.
//! Many sites refuse or sit behind a paywall; the caller falls back to the
//! feed's summary and the Briefing says so.

use crate::feed;
use crate::text;
use anyhow::{Context, Result, anyhow};
use dom_smoothie::{Config, Readability, TextMode};
use std::time::Duration;

/// A page slower than this is given up on; a Briefing is already slow.
const TIMEOUT: Duration = Duration::from_secs(15);
/// Pages are read up to this size. An Article's own text sits well inside it.
const MAX_BYTES: usize = 2_500_000;
/// Fewer words than this is a teaser, a paywall notice or a consent page.
const MIN_WORDS: usize = 120;

/// The full text of each page, in the order of `urls`; `None` where the
/// page could not be fetched or holds too little text to be the Article.
pub async fn read_all(urls: &[String]) -> Vec<Option<String>> {
    let Ok(clients) = feed::clients() else { return vec![None; urls.len()] };
    let reads = urls.iter().map(|url| {
        let clients = clients.clone();
        async move {
            let page = match tokio::time::timeout(TIMEOUT, fetch(&clients, url)).await {
                Ok(Ok(page)) => page,
                _ => return None,
            };
            let url = url.clone();
            // Finding the Article in a page is slow work; keep it off the async threads.
            tokio::task::spawn_blocking(move || text_of(&page, &url)).await.ok().flatten()
        }
    });
    futures::future::join_all(reads).await
}

async fn fetch(clients: &[reqwest::Client; 2], url: &str) -> Result<String> {
    let mut outcome = fetch_with(&clients[0], url).await;
    if outcome.is_err() {
        outcome = fetch_with(&clients[1], url).await.or(outcome);
    }
    outcome
}

async fn fetch_with(client: &reqwest::Client, url: &str) -> Result<String> {
    let mut response =
        client.get(url).header("Accept", "text/html").send().await.context("could not reach the site")?;
    if !response.status().is_success() {
        return Err(anyhow!("the site answered {}", response.status()));
    }
    let mut page = Vec::new();
    while let Some(chunk) = response.chunk().await.context("the download was cut short")? {
        page.extend_from_slice(&chunk);
        if page.len() >= MAX_BYTES {
            break;
        }
    }
    Ok(String::from_utf8_lossy(&page).into_owned())
}

/// The Article's own text from its page, without menus, captions and links
/// to other news; `None` if the page holds too little to be the Article.
pub fn text_of(page: &str, url: &str) -> Option<String> {
    let config = Config { text_mode: TextMode::Formatted, ..Default::default() };
    let article = Readability::new(page, Some(url), Some(config)).ok()?.parse().ok()?;
    let found = text::plain(&article.text_content);
    (found.split_whitespace().count() >= MIN_WORDS).then_some(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(body: &str) -> String {
        format!(
            "<html><head><title>Port reopens</title></head><body>
             <nav><a href='/'>Home</a> <a href='/world'>World</a> <a href='/markets'>Markets</a></nav>
             <article><h1>Port reopens after strike</h1>{body}</article>
             <aside><h2>Most read</h2><ul><li><a href='/a'>Eight killed in mine attack</a></li></ul></aside>
             <footer>Copyright</footer></body></html>"
        )
    }

    #[test]
    fn the_articles_own_text_is_found_and_the_page_around_it_left_out() {
        let paragraph = "<p>The port reopened on Monday after dock workers ended a strike that had halted grain \
                         shipments for nine days, the harbour authority said in a statement to reporters.</p>";
        let found = text_of(&page(&paragraph.repeat(6)), "https://example.com/port").unwrap();
        assert!(found.contains("dock workers ended a strike"));
        assert!(!found.contains("Eight killed"), "{found}");
        assert!(!found.contains("Copyright"));
    }

    #[test]
    fn a_page_with_only_a_teaser_is_not_an_article() {
        let teaser = "<p>Subscribe to read the full story.</p>";
        assert_eq!(text_of(&page(teaser), "https://example.com/port"), None);
    }
}
