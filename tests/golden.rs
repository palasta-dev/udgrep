//! udgrep against outputs recorded from Grew with bench/make_golden.py.

use serde_json::Value;
use udgrep::{json, Config, Corpus, Request};

const DATA: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data");

fn load(name: &str) -> Corpus {
    load_as(name, Config::Ud)
}

fn load_as(name: &str, config: Config) -> Corpus {
    let mut c = Corpus::with_config(config);
    c.add_conllu(&std::fs::read_to_string(format!("{DATA}/{name}")).unwrap())
        .unwrap();
    c
}

fn fnv1a64(data: &[u8]) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for &b in data {
        h = (h ^ b as u64).wrapping_mul(0x100000001b3);
    }
    format!("{h:016x}")
}

fn check_golden(conllu: &str, golden: &str) {
    check_golden_as(conllu, golden, Config::Ud)
}

fn check_golden_as(conllu: &str, golden: &str, config: Config) {
    let corpus = load_as(conllu, config);
    let golden: serde_json::Map<String, Value> =
        serde_json::from_str(&std::fs::read_to_string(format!("{DATA}/{golden}")).unwrap())
            .unwrap();
    let mut failures = Vec::new();
    for (name, case) in &golden {
        let text = case["request"].as_str().unwrap();
        let got = Request::parse(&corpus, text).and_then(|r| {
            r.search(&corpus)
                .map(|ms| json::matches_json(&corpus, &r, &ms))
        });
        let got = match (case.get("error").is_some(), got) {
            (true, Err(_)) => continue,
            (true, Ok(_)) => {
                failures.push(format!("{name}: grew rejects it, udgrep doesn't"));
                continue;
            }
            (false, Err(e)) => {
                failures.push(format!("{name}: udgrep rejects it: {e}"));
                continue;
            }
            (false, Ok(got)) => serde_json::from_str::<Value>(&got).unwrap(),
        };
        if let Some(want) = case.get("matches") {
            if &got != want {
                failures.push(format!("{name}: {text}\n  grew:   {want}\n  udgrep: {got}"));
            }
        } else {
            let count = got.as_array().unwrap().len();
            let hash = fnv1a64(serde_json::to_string(&got).unwrap().as_bytes());
            if count != case["count"] || hash != case["fnv1a64"] {
                failures.push(format!(
                    "{name}: {text}\n  grew: {} matches, udgrep: {count} (compare.py shows the difference)",
                    case["count"]
                ));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} of {} differ:\n{}",
        failures.len(),
        golden.len(),
        failures.join("\n")
    );
}

#[test]
fn same_output_as_grew() {
    check_golden("small.conllu", "small.golden.json");
}

#[test]
fn same_output_as_grew_on_course() {
    check_golden("course.conllu", "course.golden.json");
}

/// Globals, distances, edge positions, pseudo-features, `/.../` regexes, numbers, merged node
/// clauses, empty nodes, raw MISC, labels with two colons and Grew's order of matches.
#[test]
fn same_output_as_grew_on_new_features() {
    check_golden("features.conllu", "features.golden.json");
}

#[test]
fn same_output_as_grew_on_new_features_sud() {
    check_golden_as("features.conllu", "features.sud.golden.json", Config::Sud);
}

#[test]
fn same_labels_as_grew_in_every_config() {
    for (name, config) in [
        ("ud", Config::Ud),
        ("sud", Config::Sud),
        ("sequoia", Config::Sequoia),
        ("basic", Config::Basic),
    ] {
        check_golden_as(
            "labels.conllu",
            &format!("labels.{name}.golden.json"),
            config,
        );
    }
}

#[test]
fn sequoia_and_basic_reject_deps() {
    let text = std::fs::read_to_string(format!("{DATA}/small.conllu")).unwrap();
    for config in [Config::Sequoia, Config::Basic] {
        let mut c = Corpus::with_config(config);
        let err = c.add_conllu(&text).unwrap_err();
        assert!(err.msg.contains("No secondary edges"), "{}", err.msg);
    }
}

#[test]
fn count_agrees_with_search() {
    let corpus = load("small.conllu");
    let req = Request::parse(&corpus, "pattern { X -> Y }").unwrap();
    assert_eq!(
        req.count(&corpus).unwrap(),
        req.search(&corpus).unwrap().len()
    );
}
