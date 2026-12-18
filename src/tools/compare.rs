//! Compares two mirrorlists by their `Server` lines and prints a unified-style diff.
use super::mirrorlist::{canonical, servers};
use super::{ToolResult, invalid};
use std::collections::{HashMap, HashSet};
use std::fmt::Write;

const MAX_SERVERS: usize = 2000;
const CONTEXT: usize = 3;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Moved {
    pub server: String,
    /// 1-based position in the old and the new list.
    pub from: usize,
    pub to: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Comparison {
    pub added: Vec<String>,
    pub removed: Vec<String>,
    pub reordered: Vec<Moved>,
    pub unchanged: Vec<String>,
    /// Unified-style diff of the two server sequences; empty when identical.
    pub diff: String,
}

impl Comparison {
    pub fn is_identical(&self) -> bool {
        self.added.is_empty() && self.removed.is_empty() && self.reordered.is_empty()
    }

    /// One line such as `2 added, 1 removed, 3 reordered, 40 unchanged`.
    pub fn summary(&self) -> String {
        format!(
            "{} added, {} removed, {} reordered, {} unchanged",
            self.added.len(),
            self.removed.len(),
            self.reordered.len(),
            self.unchanged.len()
        )
    }
}

/// A server as listed in one file: its comparison key and its text as written.
struct Entry {
    key: String,
    shown: String,
}

/// Active servers in order; a repeated key keeps its first position only.
fn entries(text: &str) -> Vec<Entry> {
    let mut seen = HashSet::new();
    servers(text)
        .into_iter()
        .filter_map(|(_, value)| {
            let key = canonical(&value);
            seen.insert(key.clone())
                .then_some(Entry { key, shown: value })
        })
        .collect()
}

/// Index pairs of a longest common subsequence of `a` and `b`.
fn lcs(a: &[&str], b: &[&str]) -> Vec<(usize, usize)> {
    let width = b.len() + 1;
    let mut table = vec![0_u32; (a.len() + 1) * width];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            table[i * width + j] = if a[i] == b[j] {
                table[(i + 1) * width + j + 1] + 1
            } else {
                table[(i + 1) * width + j].max(table[i * width + j + 1])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    let mut pairs = Vec::new();
    while i < a.len() && j < b.len() {
        if a[i] == b[j] {
            pairs.push((i, j));
            i += 1;
            j += 1;
        } else if table[(i + 1) * width + j] >= table[i * width + j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    pairs
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Op {
    Keep(usize, usize),
    Del(usize),
    Add(usize),
}

fn edit_script(old: &[&str], new: &[&str]) -> Vec<Op> {
    let mut ops = Vec::new();
    let (mut i, mut j) = (0, 0);
    for (mi, mj) in lcs(old, new).into_iter().chain([(old.len(), new.len())]) {
        ops.extend((i..mi).map(Op::Del));
        ops.extend((j..mj).map(Op::Add));
        if mi < old.len() {
            ops.push(Op::Keep(mi, mj));
        }
        (i, j) = (mi + 1, mj + 1);
    }
    ops
}

/// Hunks of `ops` with `CONTEXT` lines of context, as unified diff text.
fn render_diff(ops: &[Op], old: &[Entry], new: &[Entry]) -> String {
    let changed: Vec<usize> = ops
        .iter()
        .enumerate()
        .filter(|(_, op)| !matches!(op, Op::Keep(..)))
        .map(|(i, _)| i)
        .collect();
    if changed.is_empty() {
        return String::new();
    }
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    for &c in &changed {
        let (lo, hi) = (c.saturating_sub(CONTEXT), (c + CONTEXT + 1).min(ops.len()));
        match ranges.last_mut() {
            Some(r) if lo <= r.1 => r.1 = hi,
            _ => ranges.push((lo, hi)),
        }
    }
    let mut out = String::from("--- old\n+++ new\n");
    for (lo, hi) in ranges {
        let hunk = &ops[lo..hi];
        let old_start = hunk.iter().find_map(|op| match op {
            Op::Keep(i, _) | Op::Del(i) => Some(*i + 1),
            Op::Add(_) => None,
        });
        let new_start = hunk.iter().find_map(|op| match op {
            Op::Keep(_, j) | Op::Add(j) => Some(*j + 1),
            Op::Del(_) => None,
        });
        let old_len = hunk.iter().filter(|o| !matches!(o, Op::Add(_))).count();
        let new_len = hunk.iter().filter(|o| !matches!(o, Op::Del(_))).count();
        let _ = writeln!(
            out,
            "@@ -{},{old_len} +{},{new_len} @@",
            old_start.unwrap_or(0),
            new_start.unwrap_or(0)
        );
        for op in hunk {
            let (sign, text) = match *op {
                Op::Keep(i, _) => (' ', &old[i].shown),
                Op::Del(i) => ('-', &old[i].shown),
                Op::Add(j) => ('+', &new[j].shown),
            };
            let _ = writeln!(out, "{sign}Server = {text}");
        }
    }
    out
}

/// Compares the active `Server` lines of two mirrorlists.
///
/// URLs are matched by `canonical` form. Servers present in both lists are `unchanged`
/// when they stay in the longest common order, and `reordered` otherwise.
pub fn compare(old_text: &str, new_text: &str) -> ToolResult<Comparison> {
    let (old, new) = (entries(old_text), entries(new_text));
    if old.len() > MAX_SERVERS || new.len() > MAX_SERVERS {
        return Err(invalid(
            "mirrorlist",
            format!("more than {MAX_SERVERS} servers"),
        ));
    }
    let old_keys: Vec<&str> = old.iter().map(|e| e.key.as_str()).collect();
    let new_keys: Vec<&str> = new.iter().map(|e| e.key.as_str()).collect();
    let in_new: HashSet<&str> = new_keys.iter().copied().collect();
    let in_old: HashSet<&str> = old_keys.iter().copied().collect();

    let common_old: Vec<usize> = (0..old.len())
        .filter(|&i| in_new.contains(old_keys[i]))
        .collect();
    let new_pos: HashMap<&str, usize> = new_keys.iter().enumerate().map(|(j, k)| (*k, j)).collect();
    let common_new: Vec<usize> = (0..new.len())
        .filter(|&j| in_old.contains(new_keys[j]))
        .collect();
    let a: Vec<&str> = common_old.iter().map(|&i| old_keys[i]).collect();
    let b: Vec<&str> = common_new.iter().map(|&j| new_keys[j]).collect();
    let stable: HashSet<usize> = lcs(&a, &b)
        .into_iter()
        .map(|(i, _)| common_old[i])
        .collect();

    let mut result = Comparison::default();
    for (i, e) in old.iter().enumerate() {
        match new_pos.get(e.key.as_str()) {
            None => result.removed.push(e.shown.clone()),
            Some(_) if stable.contains(&i) => result.unchanged.push(e.shown.clone()),
            Some(&j) => result.reordered.push(Moved {
                server: e.shown.clone(),
                from: i + 1,
                to: j + 1,
            }),
        }
    }
    result.added = new
        .iter()
        .filter(|e| !in_old.contains(e.key.as_str()))
        .map(|e| e.shown.clone())
        .collect();
    let ops = edit_script(&old_keys, &new_keys);
    result.diff = render_diff(&ops, &old, &new);
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(hosts: &[&str]) -> String {
        hosts
            .iter()
            .map(|h| format!("Server = https://{h}.example/$repo/os/$arch\n"))
            .collect()
    }

    #[test]
    fn identical_lists_have_empty_diff() {
        let t = list(&["a", "b", "c"]);
        let c = compare(&t, &t).unwrap();
        assert!(c.is_identical());
        assert_eq!(c.unchanged.len(), 3);
        assert!(c.diff.is_empty());
        assert_eq!(c.summary(), "0 added, 0 removed, 0 reordered, 3 unchanged");
    }

    #[test]
    fn detects_added_and_removed() {
        let c = compare(&list(&["a", "b", "c"]), &list(&["b", "c", "d"])).unwrap();
        assert_eq!(c.removed, ["https://a.example/$repo/os/$arch"]);
        assert_eq!(c.added, ["https://d.example/$repo/os/$arch"]);
        assert_eq!(c.unchanged.len(), 2);
        assert!(c.reordered.is_empty());
        assert!(!c.is_identical());
    }

    #[test]
    fn moving_one_server_reports_only_that_one() {
        let c = compare(&list(&["a", "b", "c", "d"]), &list(&["d", "a", "b", "c"])).unwrap();
        assert_eq!(c.reordered.len(), 1);
        assert_eq!((c.reordered[0].from, c.reordered[0].to), (4, 1));
        assert_eq!(c.unchanged.len(), 3);
    }

    #[test]
    fn matching_ignores_case_port_and_trailing_slash() {
        let old = "Server = https://A.example:443/x/$repo/$arch/\n";
        let new = "Server = https://a.example/x/$repo/$arch\n";
        assert!(compare(old, new).unwrap().is_identical());
    }

    #[test]
    fn repeated_servers_count_once_and_comments_are_ignored() {
        let old = format!(
            "# hi\n#Server = https://z.example/x\n{}{}",
            list(&["a"]),
            list(&["a"])
        );
        let c = compare(&old, &list(&["a"])).unwrap();
        assert!(c.is_identical());
        assert_eq!(c.unchanged.len(), 1);
    }

    #[test]
    fn unified_diff_has_hunk_header_and_signs() {
        let c = compare(&list(&["a", "b", "c"]), &list(&["a", "x", "c"])).unwrap();
        let expected = "--- old\n+++ new\n@@ -1,3 +1,3 @@\n Server = https://a.example/$repo/os/$arch\n-Server = https://b.example/$repo/os/$arch\n+Server = https://x.example/$repo/os/$arch\n Server = https://c.example/$repo/os/$arch\n";
        assert_eq!(c.diff, expected);
    }

    #[test]
    fn distant_changes_make_separate_hunks() {
        let hosts: Vec<String> = (0..30).map(|i| format!("h{i}")).collect();
        let old: Vec<&str> = hosts.iter().map(String::as_str).collect();
        let mut new = old.clone();
        new.remove(25);
        new.remove(2);
        let c = compare(&list(&old), &list(&new)).unwrap();
        assert_eq!(c.diff.matches("@@ -").count(), 2);
        assert_eq!(c.diff.matches("\n-Server").count(), 2);
    }

    #[test]
    fn handles_empty_sides_and_rejects_huge_lists() {
        let c = compare("", &list(&["a"])).unwrap();
        assert_eq!(c.added.len(), 1);
        assert!(c.diff.contains("@@ -0,0 +1,1 @@"));
        let c = compare(&list(&["a"]), "").unwrap();
        assert_eq!(c.removed.len(), 1);
        let hosts: Vec<String> = (0..MAX_SERVERS + 1).map(|i| format!("h{i}")).collect();
        let big = list(&hosts.iter().map(String::as_str).collect::<Vec<_>>());
        assert!(compare(&big, "").is_err());
    }
}
