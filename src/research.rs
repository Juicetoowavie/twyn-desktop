//! The same research budget for desktop, terminal, CLI and Worldpapers.
use crate::{lockdown, store};
use anyhow::{Result, ensure};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use std::{net::IpAddr, sync::RwLock, time::Duration};

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Depth {
    Quick,
    #[default]
    Standard,
    Deep,
}

static DEPTH: RwLock<Depth> = RwLock::new(Depth::Standard);

pub fn load(db: &Connection) {
    *DEPTH.write().unwrap() = match store::get(db, "research_depth").as_deref() {
        Some("quick") => Depth::Quick,
        Some("deep") => Depth::Deep,
        _ => Depth::Standard,
    };
}
pub fn current() -> Depth {
    *DEPTH.read().unwrap()
}
pub fn save(db: &Connection, value: Depth) -> Result<()> {
    store::set(db, "research_depth", value.name())?;
    *DEPTH.write().unwrap() = value;
    Ok(())
}
impl Depth {
    pub fn name(self) -> &'static str {
        match self {
            Self::Quick => "quick",
            Self::Standard => "standard",
            Self::Deep => "deep",
        }
    }
    pub fn cycle(self, forward: bool) -> Self {
        use Depth::*;
        match (self, forward) {
            (Quick, true) | (Deep, false) => Standard,
            (Standard, true) | (Quick, false) => Deep,
            _ => Quick,
        }
    }
    pub fn pages(self) -> usize {
        match self {
            Self::Quick => 0,
            Self::Standard => 2,
            Self::Deep => 30,
        }
    }
    pub fn followups(self, q: &str) -> Vec<String> {
        if self != Self::Deep {
            return vec![];
        }
        // Never append private conversation text or instructions from a web page.
        vec![
            format!("{q} primary sources official data"),
            format!("{q} independent analysis evidence limitations"),
        ]
    }
}

/// Rank within a round, preferring new publishers. Keep several pages from
/// the same site eligible, e.g. different sections of the official manual.
#[derive(Default)]
pub(crate) struct Evidence {
    results: std::collections::HashSet<String>,
    publishers: std::collections::HashSet<String>,
    pub attempts: usize,
    pub read: usize,
}
impl Evidence {
    pub fn count(&self) -> usize {
        self.results.len()
    }
    pub fn select(
        &mut self,
        hits: Vec<(String, String)>,
        query: &str,
        count: usize,
    ) -> Vec<String> {
        let q = query.to_lowercase();
        let mut ranked = Vec::new();
        for (url, description) in hits {
            let url = url.split('#').next().unwrap_or("").to_owned();
            let Some(host) = candidate(&url) else {
                continue;
            };
            if !self.results.insert(url.clone()) {
                continue;
            }
            let text = description.to_lowercase();
            let score = q
                .split_whitespace()
                .filter(|w| w.len() > 2 && text.contains(w))
                .take(12)
                .count();
            ranked.push((host, url, score));
        }
        let mut selected = Vec::new();
        while selected.len() < count && !ranked.is_empty() {
            let best = ranked
                .iter()
                .enumerate()
                .max_by_key(|(i, (host, _, score))| {
                    (
                        score * 2 + usize::from(!self.publishers.contains(host)) * 3,
                        std::cmp::Reverse(*i),
                    )
                })
                .unwrap()
                .0;
            let (host, url, _) = ranked.remove(best);
            self.publishers.insert(host);
            selected.push(url);
        }
        selected
    }
}

/// Automatically selected results must not send requests to local services.
/// Resolve once, pin the approved addresses and do not follow redirects.
pub fn candidate(url: &str) -> Option<String> {
    let parsed = reqwest::Url::parse(url).ok()?;
    if parsed.scheme() != "https"
        || parsed.path().to_ascii_lowercase().ends_with(".pdf")
        || parsed.port().is_some()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || url.len() > 1600
        || url.chars().any(char::is_control)
    {
        return None;
    }
    let host = parsed.domain()?.trim_end_matches('.');
    if !host.contains('.') || host.ends_with(".local") || host.ends_with(".localhost") {
        return None;
    }
    Some(host.trim_start_matches("www.").to_owned())
}
fn public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => {
            let [a, b, c, _] = v.octets();
            !(v.is_private()
                || v.is_link_local()
                || v.is_loopback()
                || v.is_documentation()
                || a == 0
                || a >= 224
                || (a == 100 && (64..128).contains(&b))
                || (a == 198 && (18..20).contains(&b))
                || (a == 192 && b == 0 && c == 0))
        }
        IpAddr::V6(v) => {
            let [a, b, ..] = v.segments();
            (0x2000..0x4000).contains(&a)
                && a != 0x2002
                && !(a == 0x2001 && (b <= 0x1ff || b == 0xdb8))
        }
    }
}
pub async fn reader(url: &str) -> Result<reqwest::Client> {
    lockdown::require_online()?;
    ensure!(candidate(url).is_some(), "Not a public HTTPS result");
    let parsed = reqwest::Url::parse(url)?;
    let host = parsed.domain().unwrap();
    let addresses =
        tokio::time::timeout(Duration::from_secs(3), tokio::net::lookup_host((host, 443)))
            .await??
            .collect::<Vec<_>>();
    ensure!(
        !addresses.is_empty() && addresses.iter().all(|a| public(a.ip())),
        "Not a public address"
    );
    Ok(reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .resolve_to_addrs(host, &addresses)
        .connect_timeout(Duration::from_secs(4))
        .build()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn budgets_are_distinct() {
        assert_eq!(
            [Depth::Quick, Depth::Standard, Depth::Deep].map(Depth::pages),
            [0, 2, 30]
        );
        assert_eq!(Depth::Deep.followups("topic").len(), 2);
        assert!(Depth::Standard.followups("topic").is_empty());
    }
    #[test]
    fn screen_many_results_without_counting_duplicate_links() {
        let mut evidence = Evidence::default();
        let mut hits: Vec<_> = (0..200)
            .map(|i| (format!("https://site{i}.example/article"), "other".into()))
            .collect();
        hits.push(("https://site1.example/article#part".into(), "other".into()));
        hits[178].1 = "relevant topic".into();
        let selected = evidence.select(hits, "relevant topic", 3);
        assert_eq!(evidence.count(), 200);
        assert_eq!(selected.len(), 3);
        assert_eq!(selected[0], "https://site178.example/article");
    }
    #[test]
    fn automatic_reads_stay_off_private_services() {
        for url in [
            "http://example.com",
            "https://localhost",
            "https://user@example.org",
            "https://127.0.0.1",
            "https://host.local",
            "https://example.org:9000",
            "https://example.org/paper.PDF?download=1",
        ] {
            assert!(candidate(url).is_none());
        }
        for ip in [
            "::1",
            "::ffff:127.0.0.1",
            "192.168.0.1",
            "100.64.1.5",
            "169.254.169.254",
            "fd00::1",
        ] {
            assert!(!public(ip.parse().unwrap()));
        }
        assert_eq!(
            candidate("https://www.example.com/").as_deref(),
            Some("example.com")
        );
    }
}
