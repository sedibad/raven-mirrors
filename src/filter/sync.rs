//! Status JSON shared by Arch Linux and Artix: filter by sync state, then sort.
use crate::country;
use crate::mirror::{Mirror, parse_base};
use crate::targets::Paths;
use clap::ValueEnum;
use serde::Deserialize;

#[derive(Clone, Copy, Debug, ValueEnum)]
#[value(rename_all = "snake_case")]
pub enum Sort {
    ScoreAsc,
    ScoreDesc,
    DelayAsc,
    DelayDesc,
    Random,
}

#[derive(Deserialize)]
struct Status {
    urls: Vec<Entry>,
}

#[derive(Deserialize)]
struct Entry {
    url: String,
    score: Option<f64>,
    delay: Option<i64>,
    completion_pct: Option<f64>,
    #[serde(default)]
    country_code: String,
}

pub fn parse(
    text: &str,
    paths: &Paths,
    completion: f64,
    max_delay: i64,
    sort: Sort,
) -> Result<Vec<Mirror>, String> {
    let mut list: Vec<Entry> = serde_json::from_str::<Status>(text)
        .map_err(|e| e.to_string())?
        .urls;
    list.retain(|e| {
        e.completion_pct.is_some_and(|c| c >= completion)
            && e.delay.is_some_and(|d| (0..=max_delay).contains(&d))
    });
    let score = |e: &Entry| e.score.unwrap_or(f64::MAX);
    match sort {
        Sort::ScoreAsc => list.sort_by(|a, b| score(a).total_cmp(&score(b))),
        Sort::ScoreDesc => list.sort_by(|a, b| score(b).total_cmp(&score(a))),
        Sort::DelayAsc => list.sort_by_key(|e| e.delay),
        Sort::DelayDesc => list.sort_by_key(|e| std::cmp::Reverse(e.delay)),
        Sort::Random => fastrand::shuffle(&mut list),
    }
    Ok(list
        .into_iter()
        .filter_map(|e| paths.mirror(parse_base(&e.url)?, country::find(&e.country_code)))
        .collect())
}
