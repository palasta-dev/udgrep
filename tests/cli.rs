//! The `grep` and `count` commands against what `grew grep` and `grew count` print, recorded
//! with bench/make_cli_golden.py.

use serde_json::Value;
use std::process::Command;

const DATA: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data");

#[test]
fn same_output_as_grew_command() {
    let cases: Vec<Value> =
        serde_json::from_str(&std::fs::read_to_string(format!("{DATA}/cli.golden.json")).unwrap())
            .unwrap();
    let mut failures = Vec::new();
    for case in &cases {
        let args: Vec<&str> = case["args"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| a.as_str().unwrap())
            .collect();
        let out = Command::new(env!("CARGO_BIN_EXE_udgrep"))
            .args(&args)
            .current_dir(DATA)
            .output()
            .unwrap();
        let ok = out.status.success();
        match case["stdout"].as_str() {
            Some(want) if !ok || String::from_utf8_lossy(&out.stdout) != want => {
                failures.push(format!(
                    "{args:?}\n  grew:\n{want}\n  udgrep:\n{}{}",
                    String::from_utf8_lossy(&out.stdout),
                    String::from_utf8_lossy(&out.stderr)
                ))
            }
            None if ok => failures.push(format!("{args:?}: grew fails, udgrep doesn't")),
            _ => {}
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
