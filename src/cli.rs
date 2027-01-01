//! The `udgrep` command, shared by the Rust binary and the Python package's script.

use crate::corpus::Config;
use crate::pretty::{self, J};
use crate::{json, Clustered, Corpus, Request};
use std::io::{Read, Write};

const USAGE: &str = "usage:
  udgrep grep -request <file>|<code> [-i <file/directory>]... [-key <key>]... [-config <config>]
  udgrep count -request <file>|<code>... [-i <file/directory>]... [-key <key>]... [-config <config>]
  udgrep [--count] [--config <config>] REQUEST CORPUS.conllu...

grep and count take the options of `grew grep` and `grew count` and print the same JSON.
-request is a request, or a file holding one. -i reads a CoNLL-U file, or the .conllu, .conll
and .cupt files of a folder (default: standard input). -key clusters the matches. -config is
ud (default), sud, sequoia or basic.

The last form prints the matches as a JSON list on one line, or with --count their number.";

/// Prints a line to standard output. A closed pipe, as with `| head`, isn't an error.
fn print_out(text: &str) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{text}").and_then(|_| out.flush());
}

fn fail(msg: &str) -> u8 {
    eprintln!("Error: {msg}");
    1
}

fn read_inputs(corpus: &mut Corpus, inputs: &[String]) -> Result<(), String> {
    if inputs.is_empty() {
        let mut text = String::new();
        std::io::stdin()
            .read_to_string(&mut text)
            .map_err(|e| format!("can't read standard input: {e}"))?;
        return corpus.add_conllu(&text).map_err(|e| e.to_string());
    }
    for input in inputs {
        let path = std::path::Path::new(input);
        let mut files = Vec::new();
        if path.is_dir() {
            let dir = std::fs::read_dir(path).map_err(|e| format!("{input}: {e}"))?;
            for entry in dir.flatten() {
                let p = entry.path();
                let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("");
                if matches!(ext, "conllu" | "conll" | "cupt") {
                    files.push(p);
                }
            }
            files.sort();
        } else {
            files.push(path.to_path_buf());
        }
        for f in files {
            let text = std::fs::read_to_string(&f).map_err(|e| format!("{}: {e}", f.display()))?;
            corpus
                .add_conllu(&text)
                .map_err(|e| format!("{}: {e}", f.display()))?;
        }
    }
    Ok(())
}

/// The request text for `-request`: a file's contents, or the argument itself.
fn request_text(arg: &str) -> Result<String, String> {
    let p = std::path::Path::new(arg);
    if p.is_file() {
        std::fs::read_to_string(p).map_err(|e| format!("{arg}: {e}"))
    } else {
        Ok(arg.to_string())
    }
}

/// Clusters as Grew orders them: values from greatest to least, `__undefined__` last.
fn sort_clusters(groups: &mut [(String, J)]) {
    groups.sort_by(|(a, _), (b, _)| {
        let key = |s: &String| (s != "__undefined__", s.clone());
        key(b).cmp(&key(a))
    });
}

/// Nests rows of (key values, leaf) into objects, one level per key. `add` merges leaves.
fn nest(rows: Vec<(Vec<String>, J)>, add: &dyn Fn(&mut J, J)) -> J {
    type Rows = Vec<(Vec<String>, J)>;
    let mut groups: Vec<(String, Rows)> = Vec::new();
    let mut leaves: Vec<(String, J)> = Vec::new();
    for (mut values, leaf) in rows {
        let first = values.remove(0);
        if values.is_empty() {
            match leaves.iter_mut().find(|(k, _)| *k == first) {
                Some((_, j)) => add(j, leaf),
                None => leaves.push((first, leaf)),
            }
        } else {
            match groups.iter_mut().find(|(k, _)| *k == first) {
                Some((_, v)) => v.push((values, leaf)),
                None => groups.push((first, vec![(values, leaf)])),
            }
        }
    }
    let mut out: Vec<(String, J)> = if leaves.is_empty() {
        groups.into_iter().map(|(k, v)| (k, nest(v, add))).collect()
    } else {
        leaves
    };
    sort_clusters(&mut out);
    J::Obj(out)
}

fn grew_mode(mode: &str, args: &[String]) -> u8 {
    let (mut requests, mut inputs, mut keys) = (Vec::new(), Vec::new(), Vec::new());
    let mut config = Config::Ud;
    let mut i = 0;
    while i < args.len() {
        let Some(value) = args.get(i + 1) else {
            return fail(&format!("option `{}` needs a value\n{USAGE}", args[i]));
        };
        match args[i].as_str() {
            "-request" => requests.push(value.clone()),
            "-i" => inputs.push(value.clone()),
            "-key" => keys.push(value.clone()),
            "-config" => match Config::from_name(value) {
                Some(c) => config = c,
                None => return fail(&format!("unknown config `{value}`")),
            },
            other => return fail(&format!("Invalid option: `{other}`\n{USAGE}")),
        }
        i += 2;
    }
    if mode == "grep" && requests.len() != 1 {
        return fail(&format!(
            "exactly one request required for grep mode ({} given)\n{USAGE}",
            requests.len()
        ));
    }
    if requests.is_empty() {
        return fail(&format!("at least one request is required\n{USAGE}"));
    }
    let mut corpus = Corpus::with_config(config);
    if let Err(e) = read_inputs(&mut corpus, &inputs) {
        return fail(&e);
    }
    let mut per_request = Vec::new();
    for arg in &requests {
        let text = match request_text(arg) {
            Ok(t) => t,
            Err(e) => return fail(&e),
        };
        let c = match Clustered::parse(&corpus, &text, &keys) {
            Ok(c) => c,
            Err(e) => {
                return fail(&format!(
                    "Cannot parse the request string `{text}`:\n - {e}"
                ))
            }
        };
        let out = if mode == "grep" {
            c.search_as(&corpus, None, None, false).map(|rows| {
                let rows: Vec<(Vec<String>, J)> = rows
                    .into_iter()
                    .map(|(v, m)| (v, pretty::match_value(&corpus, &c.request, &m)))
                    .collect();
                if keys.is_empty() {
                    J::Arr(rows.into_iter().map(|(_, j)| j).collect())
                } else {
                    let rows = rows
                        .into_iter()
                        .map(|(v, j)| (v, J::Arr(vec![j])))
                        .collect();
                    nest(rows, &|acc, j| {
                        if let (J::Arr(a), J::Arr(b)) = (acc, j) {
                            a.extend(b);
                        }
                    })
                }
            })
        } else if keys.is_empty() {
            c.request.count(&corpus).map(J::Num)
        } else {
            c.count(&corpus).map(|groups| {
                let rows = groups.into_iter().map(|(v, n)| (v, J::Num(n))).collect();
                nest(rows, &|acc, j| {
                    if let (J::Num(a), J::Num(b)) = (acc, j) {
                        *a += b;
                    }
                })
            })
        };
        match out {
            Ok(j) => per_request.push((arg.clone(), j)),
            Err(e) => return fail(&e.0),
        }
    }
    let out = if mode == "grep" {
        per_request.pop().unwrap().1
    } else {
        // Grew lists the requests from greatest to least, as it does clusters.
        per_request.sort_by(|a, b| b.0.cmp(&a.0));
        J::Obj(per_request)
    };
    print_out(&pretty::to_string(&out));
    0
}

/// Runs the command with `args` (without the program name) and returns its exit code.
pub fn run(mut args: Vec<String>) -> u8 {
    if matches!(args.first().map(String::as_str), Some("grep" | "count")) {
        let mode = args.remove(0);
        return grew_mode(&mode, &args);
    }
    let count = args.iter().any(|a| a == "--count");
    args.retain(|a| a != "--count");
    let mut config = Config::Ud;
    if let Some(i) = args.iter().position(|a| a == "--config") {
        match args.get(i + 1).and_then(|n| Config::from_name(n)) {
            Some(c) => config = c,
            None => {
                eprintln!("udgrep: --config needs ud, sud, sequoia or basic");
                return 2;
            }
        }
        args.drain(i..i + 2);
    }
    if args.len() < 2 || args.iter().any(|a| a == "-h" || a == "--help") {
        eprintln!("{USAGE}");
        return 2;
    }
    let request = match args[0].strip_prefix('@') {
        Some(path) => match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) => {
                eprintln!("udgrep: can't read {path}: {e}");
                return 2;
            }
        },
        None => args[0].clone(),
    };
    let mut corpus = Corpus::with_config(config);
    for path in &args[1..] {
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) => {
                eprintln!("udgrep: can't read {path}: {e}");
                return 2;
            }
        };
        if let Err(e) = corpus.add_conllu(&text) {
            eprintln!("udgrep: {path}: {e}");
            return 1;
        }
    }
    let req = match Request::parse(&corpus, &request) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("udgrep: {e}");
            return 1;
        }
    };
    let out = if count {
        req.count(&corpus).map(|n| n.to_string())
    } else {
        req.search(&corpus)
            .map(|ms| json::matches_json(&corpus, &req, &ms))
    };
    match out {
        Ok(text) => print_out(&text),
        Err(e) => {
            eprintln!("udgrep: {e}");
            return 1;
        }
    }
    0
}
