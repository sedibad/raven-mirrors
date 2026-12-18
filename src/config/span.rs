//! Finds where a dotted key sits in the file text, for error messages.
use toml::de::DeTable;

/// 1-based line and column (in characters) of a byte offset.
pub fn line_column(text: &str, offset: usize) -> (usize, usize) {
    let offset = offset.min(text.len());
    let before = text.get(..offset).unwrap_or("");
    let line = before.matches('\n').count() + 1;
    let start = before.rfind('\n').map_or(0, |i| i + 1);
    (
        line,
        before.get(start..).map_or(0, |s| s.chars().count()) + 1,
    )
}

/// Position of the key named by `path`, or of its deepest existing parent.
pub fn locate(text: &str, path: &str) -> Option<(usize, usize)> {
    let doc = DeTable::parse(text).ok()?;
    let mut table = doc.get_ref();
    let mut found = None;
    let parts: Vec<&str> = path.split('.').collect();
    for (i, part) in parts.iter().enumerate() {
        let Some((key, value)) = table.iter().find(|(k, _)| &**k.get_ref() == *part) else {
            break;
        };
        found = Some(key.span().start);
        match value.get_ref().as_table() {
            Some(inner) if i + 1 < parts.len() => table = inner,
            _ => break,
        }
    }
    found.map(|offset| line_column(text, offset))
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "[defaults]\neps = 1\n\n[target.arch]\n  verify_top = 5\n";

    #[test]
    fn offsets_become_line_and_column() {
        assert_eq!(line_column("ab\ncd", 0), (1, 1));
        assert_eq!(line_column("ab\ncd", 4), (2, 2));
        assert_eq!(line_column("é=1\nx", 5), (2, 1));
        assert_eq!(line_column("é = 1", 3), (1, 3));
        assert_eq!(line_column("abc", 99), (1, 4));
    }

    #[test]
    fn finds_nested_keys() {
        assert_eq!(locate(TEXT, "defaults.eps"), Some((2, 1)));
        assert_eq!(locate(TEXT, "target.arch.verify_top"), Some((5, 3)));
    }

    #[test]
    fn falls_back_to_the_deepest_parent() {
        assert_eq!(locate(TEXT, "target.arch.nothing"), Some((4, 9)));
        assert_eq!(locate(TEXT, "defaults"), Some((1, 2)));
        assert_eq!(locate(TEXT, "nothing"), None);
        assert_eq!(locate("= broken", "a"), None);
    }
}
