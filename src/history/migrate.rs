//! Upgrades older file layouts to the current one.
use super::model::{Entry, key};
use serde::Deserialize;
use std::collections::BTreeMap;

pub type Mirrors = BTreeMap<String, Vec<Entry>>;

/// Version 1 kept one flat list of runs.
#[derive(Deserialize)]
struct V1 {
    runs: Vec<V1Run>,
}

#[derive(Deserialize)]
struct V1Run {
    url: String,
    ok: bool,
    #[serde(default)]
    speed: Option<f64>,
    at: u64,
}

#[derive(Deserialize)]
struct V2 {
    mirrors: BTreeMap<String, Vec<Entry>>,
}

pub enum Outcome {
    Mirrors(Mirrors),
    /// Written by a newer program than this one.
    Newer(u32),
    Invalid(String),
}

fn v1(value: serde_json::Value) -> Result<Mirrors, String> {
    let old: V1 = serde_json::from_value(value).map_err(|e| e.to_string())?;
    let mut out = Mirrors::new();
    for run in old.runs {
        if let Some(k) = key(&run.url) {
            out.entry(k).or_default().push(Entry {
                at: run.at,
                ok: run.ok,
                bps: run.speed.filter(|_| run.ok),
            });
        }
    }
    Ok(out)
}

fn v2(value: serde_json::Value) -> Result<Mirrors, String> {
    let current: V2 = serde_json::from_value(value).map_err(|e| e.to_string())?;
    Ok(current.mirrors)
}

/// Parses file contents of any known version into the current layout.
pub fn parse(text: &str, current: u32) -> Outcome {
    let value: serde_json::Value = match serde_json::from_str(text) {
        Ok(v) => v,
        Err(e) => return Outcome::Invalid(e.to_string()),
    };
    let Some(version) = value
        .get("version")
        .and_then(serde_json::Value::as_u64)
        .and_then(|v| u32::try_from(v).ok())
    else {
        return Outcome::Invalid("missing format version".into());
    };
    if version > current {
        return Outcome::Newer(version);
    }
    let parsed = match version {
        1 => v1(value),
        2 => v2(value),
        other => Err(format!("unknown format version {other}")),
    };
    parsed.map_or_else(Outcome::Invalid, Outcome::Mirrors)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upgrades_version_one() {
        let text = r#"{"version":1,"runs":[
            {"url":"https://A.example/x","ok":true,"speed":5.0,"at":10},
            {"url":"https://a.example/x/","ok":false,"speed":3.0,"at":20},
            {"url":"javascript:alert(1)","ok":true,"at":30}]}"#;
        let Outcome::Mirrors(m) = parse(text, 2) else {
            panic!("expected mirrors");
        };
        assert_eq!(m.len(), 1);
        let e = &m["https://a.example/x/"];
        assert_eq!(e.len(), 2);
        assert_eq!(e[0].bps, Some(5.0));
        assert_eq!(e[1].bps, None);
    }

    #[test]
    fn reads_version_two() {
        let text =
            r#"{"version":2,"mirrors":{"https://a.example/":[{"at":1,"ok":true,"bps":2.5}]}}"#;
        let Outcome::Mirrors(m) = parse(text, 2) else {
            panic!("expected mirrors");
        };
        assert_eq!(m["https://a.example/"][0].bps, Some(2.5));
    }

    #[test]
    fn flags_newer_and_broken_files() {
        assert!(matches!(parse(r#"{"version":9}"#, 2), Outcome::Newer(9)));
        assert!(matches!(parse("{", 2), Outcome::Invalid(_)));
        assert!(matches!(parse("{}", 2), Outcome::Invalid(_)));
        assert!(matches!(parse(r#"{"version":0}"#, 2), Outcome::Invalid(_)));
        assert!(matches!(
            parse(r#"{"version":2,"mirrors":[]}"#, 2),
            Outcome::Invalid(_)
        ));
        assert!(matches!(parse(r#"{"version":-1}"#, 2), Outcome::Invalid(_)));
    }
}
