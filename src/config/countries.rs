//! Resolves country codes, English names and everyday aliases such as "usa" or "holland".
use crate::country::{self, Country};
use std::collections::HashMap;
use std::sync::OnceLock;

/// Extra spellings that are not in the data file: (alias, ISO code).
const ALIASES: &[(&str, &str)] = &[
    ("usa", "US"),
    ("u s a", "US"),
    ("u s", "US"),
    ("america", "US"),
    ("united states of america", "US"),
    ("uk", "GB"),
    ("u k", "GB"),
    ("britain", "GB"),
    ("great britain", "GB"),
    ("england", "GB"),
    ("united kingdom", "GB"),
    ("deutschland", "DE"),
    ("holland", "NL"),
    ("nederland", "NL"),
    ("south korea", "KR"),
    ("republic of korea", "KR"),
    ("korea south", "KR"),
    ("russia", "RU"),
    ("czechia", "CZ"),
    ("uae", "AE"),
    ("emirates", "AE"),
    ("turkiye", "TR"),
    ("turkey", "TR"),
    ("ivory coast", "CI"),
    ("burma", "MM"),
    ("hongkong", "HK"),
    ("espana", "ES"),
    ("osterreich", "AT"),
    ("schweiz", "CH"),
    ("suisse", "CH"),
    ("svizzera", "CH"),
    ("italia", "IT"),
    ("polska", "PL"),
    ("sverige", "SE"),
    ("norge", "NO"),
    ("danmark", "DK"),
    ("suomi", "FI"),
    ("nippon", "JP"),
    ("brasil", "BR"),
    ("belgie", "BE"),
    ("belgique", "BE"),
    ("magyarorszag", "HU"),
    ("romania", "RO"),
    ("ceska republika", "CZ"),
    ("prc", "CN"),
    ("mainland china", "CN"),
    ("roc", "TW"),
    ("viet nam", "VN"),
    ("macedonia", "MK"),
    ("swaziland", "SZ"),
    ("cabo verde", "CV"),
];

struct Index {
    /// Folded spelling to ISO code.
    by_key: HashMap<String, String>,
    /// Folded spelling, ISO code, display name; sorted for stable suggestions.
    candidates: Vec<(String, String, String)>,
}

/// Lowercase ASCII words: diacritics folded, punctuation turned into single spaces.
fn fold(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars().flat_map(char::to_lowercase) {
        match c {
            'a'..='z' | '0'..='9' => out.push(c),
            'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' => out.push('a'),
            'ç' | 'ć' | 'č' => out.push('c'),
            'è' | 'é' | 'ê' | 'ë' | 'ě' => out.push('e'),
            'ì' | 'í' | 'î' | 'ï' | 'ı' => out.push('i'),
            'ñ' => out.push('n'),
            'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ő' => out.push('o'),
            'ř' => out.push('r'),
            'š' | 'ś' => out.push('s'),
            'ù' | 'ú' | 'û' | 'ü' | 'ű' => out.push('u'),
            'ž' => out.push('z'),
            'ł' => out.push('l'),
            'ğ' => out.push('g'),
            'ß' => out.push_str("ss"),
            _ => out.push(' '),
        }
    }
    let words: Vec<&str> = out.split_whitespace().collect();
    let words = match words.as_slice() {
        ["the", rest @ ..] if !rest.is_empty() => rest,
        all => all,
    };
    words.join(" ")
}

fn index() -> &'static Index {
    static INDEX: OnceLock<Index> = OnceLock::new();
    INDEX.get_or_init(|| {
        let raw = country::all();
        let mut by_key = HashMap::new();
        let mut candidates = Vec::new();
        let mut add = |key: String, code: &str, display: &str| {
            if !key.is_empty() && !by_key.contains_key(&key) {
                by_key.insert(key.clone(), code.to_string());
                candidates.push((key, code.to_string(), display.to_string()));
            }
        };
        for c in raw {
            for name in std::iter::once(&c.name).chain(c.aliases) {
                add(fold(name), c.code, c.name);
            }
        }
        for c in raw {
            add(fold(c.code), c.code, c.name);
        }
        for (alias, code) in ALIASES {
            if let Some(c) = raw.iter().find(|c| c.code == *code) {
                add(fold(alias), code, c.name);
            }
        }
        candidates.sort();
        Index { by_key, candidates }
    })
}

/// Finds a country by ISO code, English name or alias, ignoring case, accents and punctuation.
pub fn resolve(text: &str) -> Option<&'static Country> {
    let code = index().by_key.get(&fold(text))?;
    country::find(code)
}

/// Optimal string alignment distance: insertions, deletions, substitutions and adjacent swaps.
pub fn edit_distance(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let width = b.len() + 1;
    let mut d = vec![0usize; (a.len() + 1) * width];
    for i in 0..=a.len() {
        d[i * width] = i;
    }
    for (j, cell) in d.iter_mut().take(width).enumerate() {
        *cell = j;
    }
    for i in 1..=a.len() {
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            let mut best = (d[(i - 1) * width + j] + 1)
                .min(d[i * width + j - 1] + 1)
                .min(d[(i - 1) * width + j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                best = best.min(d[(i - 2) * width + j - 2] + 1);
            }
            d[i * width + j] = best;
        }
    }
    d[a.len() * width + b.len()]
}

/// Up to `limit` close spellings as "Name (CC)", closest first, one per country.
pub fn suggest(text: &str, limit: usize) -> Vec<String> {
    if limit == 0 {
        return Vec::new();
    }
    let key = fold(text);
    let longest_allowed = (key.chars().count() / 3).max(2);
    let mut scored: Vec<(usize, &str, &str)> = index()
        .candidates
        .iter()
        // Two-letter codes are everywhere within two edits of each other; skip them for long input.
        .filter(|(k, _, _)| k.chars().count() > 2 || key.chars().count() <= 3)
        .map(|(k, code, name)| (edit_distance(&key, k), code.as_str(), name.as_str()))
        .filter(|(d, _, _)| *d <= longest_allowed)
        .collect();
    scored.sort();
    let mut seen = Vec::new();
    let mut out = Vec::new();
    for (_, code, name) in scored {
        if !seen.contains(&code) {
            seen.push(code);
            out.push(format!("{name} ({code})"));
        }
        if out.len() == limit {
            break;
        }
    }
    out
}

enum Item {
    Known(&'static Country),
    /// "ZZ", the pipeline's marker for mirrors without a country.
    Unlabeled,
}

fn resolve_item(entry: &str) -> Result<Item, String> {
    let entry = entry.trim();
    if entry.is_empty() {
        return Err("empty country name".into());
    }
    if entry.eq_ignore_ascii_case("zz") {
        return Ok(Item::Unlabeled);
    }
    resolve(entry).map(Item::Known).ok_or_else(|| {
        let near = suggest(entry, 3);
        if near.is_empty() {
            format!("unknown country {entry:?}")
        } else {
            format!(
                "unknown country {entry:?}, did you mean {}?",
                near.join(" or ")
            )
        }
    })
}

/// Like `resolve_list` but returns ISO codes and also accepts "ZZ".
pub fn resolve_codes(entries: &[String]) -> Result<Vec<String>, String> {
    let mut out: Vec<String> = Vec::new();
    for entry in entries {
        let code = match resolve_item(entry)? {
            Item::Known(c) => c.code.to_string(),
            Item::Unlabeled => "ZZ".to_string(),
        };
        if !out.contains(&code) {
            out.push(code);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn code(text: &str) -> Option<&'static str> {
        resolve(text).map(|c| c.code)
    }

    fn list(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn codes_names_and_aliases() {
        for (text, want) in [
            ("de", "DE"),
            (" IN ", "IN"),
            ("Germany", "DE"),
            ("usa", "US"),
            ("U.S.A.", "US"),
            ("United States", "US"),
            ("the united states of america", "US"),
            ("uk", "GB"),
            ("Deutschland", "DE"),
            ("holland", "NL"),
            ("south korea", "KR"),
            ("Korea", "KR"),
            ("russia", "RU"),
            ("Österreich", "AT"),
            ("hong-kong", "HK"),
            ("czechia", "CZ"),
            ("Ivory Coast", "CI"),
        ] {
            assert_eq!(code(text), Some(want), "{text}");
        }
        assert_eq!(code("atlantis"), None);
        assert_eq!(code(""), None);
        assert_eq!(code("   "), None);
    }

    #[test]
    fn punctuated_official_names_resolve() {
        assert_eq!(code("cote d'ivoire"), Some("CI"));
        assert_eq!(code("Côte d’Ivoire"), Some("CI"));
        assert_eq!(code("GB"), Some("GB"));
    }

    #[test]
    fn every_alias_points_to_a_real_country() {
        for (alias, target) in ALIASES {
            let c = resolve(alias).unwrap_or_else(|| panic!("{alias}"));
            assert_eq!(c.code, *target, "{alias}");
            assert_eq!(fold(alias), *alias, "alias must be stored folded: {alias}");
        }
    }

    #[test]
    fn every_code_in_the_table_resolves_to_itself() {
        let idx = index();
        assert!(idx.candidates.len() > 200);
        for (_, code, _) in &idx.candidates {
            assert!(country::find(code).is_some(), "{code}");
            assert_eq!(resolve(code).map(|c| c.code), Some(code.as_str()));
        }
    }

    #[test]
    fn distances() {
        assert_eq!(edit_distance("", ""), 0);
        assert_eq!(edit_distance("abc", ""), 3);
        assert_eq!(edit_distance("kitten", "sitting"), 3);
        assert_eq!(edit_distance("ab", "ba"), 1);
        assert_eq!(edit_distance("germany", "germany"), 0);
        assert_eq!(edit_distance("münchen", "munchen"), 1);
    }

    #[test]
    fn suggestions_are_close_unique_and_limited() {
        let s = suggest("Germny", 3);
        assert_eq!(s[0], "Germany (DE)");
        assert!(s.len() <= 3);
        let s = suggest("Nethrlands", 3);
        assert_eq!(s[0], "Netherlands (NL)");
        assert!(suggest("qqqqqqqq", 3).is_empty());
        let s = suggest("japn", 5);
        assert_eq!(s.iter().filter(|x| x.contains("(JP)")).count(), 1);
        assert_eq!(suggest("Germny", 0).len(), 0);
    }

    #[test]
    fn codes_accept_unlabeled_marker() {
        assert_eq!(
            resolve_codes(&list(&["zz", "holland", "NL"])).unwrap(),
            ["ZZ", "NL"]
        );
    }
}
