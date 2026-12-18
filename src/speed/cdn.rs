//! CDN edges answer from a nearby cache, so they say little about a country's network.
use reqwest::header::HeaderMap;

pub fn is_edge(headers: &HeaderMap) -> bool {
    ["cf-ray", "x-amz-cf-id", "x-fastly-request-id"]
        .iter()
        .any(|h| headers.contains_key(*h))
}

/// Statuses that suggest a firewall or rate limit in front of an operator.
pub fn is_block(status: u16) -> bool {
    matches!(status, 403 | 429)
}
