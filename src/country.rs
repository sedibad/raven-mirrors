//! Country table with distances to network neighbours.
#[derive(Debug)]
pub struct Country {
    pub code: &'static str,
    /// English name
    pub name: &'static str,
    /// Other spellings, such as "UK" or "Holland".
    pub aliases: &'static [&'static str],
    pub links: &'static [(&'static str, f64)],
}

include!(concat!(env!("OUT_DIR"), "/countries.rs"));

/// Every country in the table.
pub fn all() -> &'static [Country] {
    COUNTRIES
}

/// Looks up by ISO code, English name or known alias, ignoring case.
pub fn find(text: &str) -> Option<&'static Country> {
    let key = text.trim().to_lowercase();
    let at = LOOKUP
        .binary_search_by_key(&key.as_str(), |&(k, _)| k)
        .ok()?;
    LOOKUP.get(at).and_then(|&(_, i)| COUNTRIES.get(i))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neighbours_are_sensible_and_sorted() {
        let near = |code: &str, n: usize| -> Vec<&str> {
            find(code)
                .unwrap()
                .links
                .iter()
                .take(n)
                .map(|l| l.0)
                .collect()
        };
        assert!(near("DE", 6).contains(&"NL") && near("DE", 6).contains(&"AT"));
        assert!(near("JP", 3).contains(&"KR"));
        assert!(near("GB", 6).contains(&"BE") && near("GB", 6).contains(&"FR"));
        for c in all() {
            assert!(c.links.windows(2).all(|w| w[0].1 <= w[1].1), "{}", c.code);
            assert!(c.links.iter().all(|l| l.0 != c.code && l.1 > 0.0));
        }
        assert_eq!(find("uk").unwrap().code, "GB");
        assert_eq!(find("Holland").unwrap().code, "NL");
    }

    #[test]
    fn lookup_by_code_and_name() {
        assert_eq!(find("in").unwrap().code, "IN");
        assert_eq!(find("Germany").unwrap().code, "DE");
        assert!(find("nowhere").is_none());
    }
}
