use super::*;

fn paths() -> Paths {
    Paths {
        test: "t.files".into(),
        verify: Some("t.db".into()),
    }
}

fn codes(list: &[Mirror]) -> Vec<Option<&str>> {
    list.iter().map(|m| m.country.map(|c| c.code)).collect()
}

#[test]
fn server_lines() {
    assert_eq!(
        server_value("Server = https://a/", false),
        Some("https://a/")
    );
    assert_eq!(server_value("#Server = https://a/", false), None);
    assert_eq!(
        server_value("## Global Server = https://a/", true),
        Some("https://a/")
    );
}

#[test]
fn blackarch_both_formats() {
    let text = "# c\nIN|https://a.example/blackarch/$repo/os/$arch|a\n#Server = https://b.example/$repo/os/$arch\n";
    let list = blackarch::parse(text, &paths()).unwrap();
    assert_eq!(codes(&list), [Some("IN"), None]);
    assert_eq!(
        list[0].test_url.as_str(),
        "https://a.example/blackarch/t.files"
    );
}

#[test]
fn cachyos_json_and_list() {
    let json = r#"{"mirrors":[{"url":"https://a.example/","country_code":"DE","delay_seconds":1},
        {"url":"https://b.example/","overall_status":"error"}]}"#;
    assert_eq!(
        codes(&cachyos::parse(json, &paths(), 10).unwrap()),
        [Some("DE")]
    );
    let list = "## tier=1 code=DE\nServer = https://a.example/$arch/$repo\n";
    assert_eq!(
        codes(&cachyos::parse(list, &paths(), 10).unwrap()),
        [Some("DE")]
    );
}

#[test]
fn heading_countries() {
    let chaotic = "# Australia (AU)\nServer = https://a.example/$repo/$arch\n";
    assert_eq!(
        codes(&chaotic::parse(chaotic, &paths()).unwrap()),
        [Some("AU")]
    );
    let eos = "## Germany\nServer = https://a.example/$repo/$arch\n";
    assert_eq!(
        codes(&endeavouros::parse(eos, &paths()).unwrap()),
        [Some("DE")]
    );
    let bsd = "https://a.example/pub  Amsterdam, The Netherlands\n";
    assert_eq!(codes(&openbsd::parse(bsd, &paths()).unwrap()), [Some("NL")]);
}

#[test]
fn manjaro_branch_and_delay() {
    let text = r#"[{"url":"https://a.example/","country":"Germany","branches":[1,0,0],
        "protocols":["https"],"last_sync":"01:00"}]"#;
    let stable = manjaro::parse(text, &paths(), manjaro::Branch::Stable, 7200).unwrap();
    assert_eq!(
        stable[0].test_url.as_str(),
        "https://a.example/stable/t.files"
    );
    assert!(
        manjaro::parse(text, &paths(), manjaro::Branch::Testing, 7200)
            .unwrap()
            .is_empty()
    );
    assert!(
        manjaro::parse(text, &paths(), manjaro::Branch::Stable, 60)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn stdin_orders() {
    let text = "https://a.example/x\tIN\nDE\thttps://b.example/y\nnonsense\n";
    let paths = Paths {
        test: String::new(),
        verify: None,
    };
    let list = stdin::parse(text, &paths, "\t").unwrap();
    assert_eq!(codes(&list), [Some("IN"), Some("DE")]);
}
