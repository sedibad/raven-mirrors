//! Turns data/countries.tsv into static tables: for every country its name, aliases and
//! the distances to its nearest neighbours, so nothing is parsed or computed at runtime.
#![allow(clippy::expect_used)]
use std::{collections::BTreeMap, env, fmt::Write, fs, path::Path};

/// Neighbours kept per country, nearest first.
const NEAREST: usize = 100;
const EARTH_RADIUS_M: f64 = 6_371_000.0;

struct Row {
    code: String,
    name: String,
    lat: f64,
    lon: f64,
    aliases: Vec<String>,
}

fn haversine(a: &Row, b: &Row) -> f64 {
    let (p1, p2) = (a.lat.to_radians(), b.lat.to_radians());
    let dlat = p2 - p1;
    let dlon = (b.lon - a.lon).to_radians();
    let h = (dlat / 2.0).sin().powi(2) + p1.cos() * p2.cos() * (dlon / 2.0).sin().powi(2);
    2.0 * EARTH_RADIUS_M * h.sqrt().asin()
}

fn parse(source: &str) -> Vec<Row> {
    let mut rows = Vec::new();
    for line in source
        .lines()
        .filter(|l| !l.starts_with('#') && !l.is_empty())
    {
        let f: Vec<&str> = line.split('\t').collect();
        assert!(f.len() >= 4, "bad line in countries.tsv: {line}");
        rows.push(Row {
            code: f[0].to_string(),
            name: f[1].to_string(),
            lat: f[2].parse().expect("latitude"),
            lon: f[3].parse().expect("longitude"),
            aliases: f
                .get(4)
                .map(|a| {
                    a.split(',')
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default(),
        });
    }
    rows
}

fn main() {
    println!("cargo:rerun-if-changed=data/countries.tsv");
    let source = fs::read_to_string("data/countries.tsv").expect("read countries.tsv");
    let rows = parse(&source);
    let mut lookup: BTreeMap<String, usize> = BTreeMap::new();
    let mut out = String::from("static COUNTRIES: &[Country] = &[\n");
    for (index, row) in rows.iter().enumerate() {
        for key in [&row.code, &row.name].into_iter().chain(&row.aliases) {
            let key = key.to_lowercase();
            if let Some(&other) = lookup.get(&key) {
                assert_eq!(other, index, "{key:?} names two countries");
            }
            lookup.insert(key, index);
        }
        let mut near: Vec<(&str, f64)> = rows
            .iter()
            .filter(|o| o.code != row.code)
            .map(|o| (o.code.as_str(), haversine(row, o).round()))
            .collect();
        near.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(b.0)));
        near.truncate(NEAREST);
        write!(
            out,
            "Country {{ code: {:?}, name: {:?}, aliases: &{:?}, links: &[",
            row.code, row.name, row.aliases
        )
        .expect("write");
        for (code, distance) in near {
            write!(out, "({code:?}, {distance:?}_f64),").expect("write");
        }
        out.push_str("] },\n");
    }
    out.push_str("];\nstatic LOOKUP: &[(&str, usize)] = &[\n");
    for (key, index) in lookup {
        writeln!(out, "({key:?}, {index}),").expect("write");
    }
    out.push_str("];\n");
    let dir = env::var("OUT_DIR").expect("OUT_DIR");
    fs::write(Path::new(&dir).join("countries.rs"), out).expect("write table");
}
