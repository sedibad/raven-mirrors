use crate::mirror::Mirror;
use std::collections::HashSet;

/// Keeps one entry per host, port and path. https wins over http.
pub fn apply(mirrors: &mut Vec<Mirror>) {
    mirrors.sort_by_key(|m| m.url.scheme() != "https");
    let mut seen = HashSet::new();
    mirrors.retain(|m| {
        seen.insert((
            m.url.host_str().map(str::to_string),
            m.url.port(),
            m.url.path().to_string(),
        ))
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mirror::parse_base;

    #[test]
    fn prefers_https() {
        let make = |u| Mirror::new(parse_base(u).unwrap(), "x", None, None).unwrap();
        let mut list = vec![make("http://a.example/r"), make("https://a.example/r/")];
        apply(&mut list);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].url.scheme(), "https");
    }
}
