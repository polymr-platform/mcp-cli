use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

#[test]
fn concurrent_calls_are_matched_by_id_and_limit_is_enforced() {
	let rules = std::env::temp_dir().join(format!("mcp-cli-rules-{}", std::process::id()));
	let mut child = Command::new(env!("CARGO_BIN_EXE_mcp-cli"))
		.arg("--rules").arg(&rules)
		.arg("--max-concurrent-commands").arg("2")
		.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
	let (sender, receiver) = mpsc::channel();
	let stdout = child.stdout.take().unwrap();
	std::thread::spawn(move || {
		for line in BufReader::new(stdout).lines() {
			match line {
				Ok(line) => {
					if sender.send(serde_json::from_str::<Value>(&line).unwrap()).is_err() {
						break;
					}
				}
				Err(err) => {
					eprintln!("failed to read server response: {err}");
					break;
				}
			}
		}
	});
	let started = Instant::now();
	let stdin = child.stdin.as_mut().unwrap();
	for (id, script) in [(1, "sleep 1"), (2, "sleep 1"), (3, "pwd")] {
		let request = json!({
			"jsonrpc": "2.0", "id": id, "method": "tools/call",
			"params": {"name": "run_script", "arguments": {"script": script},
				"_meta": {"allowed_scopes": ["execute:cli:*"]}}
		});
		writeln!(stdin, "{request}").unwrap();
	}
	stdin.flush().unwrap();
	let responses: Vec<Value> = (0..3).map(|_| receiver.recv_timeout(Duration::from_secs(4)).unwrap()).collect();
	assert_eq!(responses[0]["id"], 3);
	assert_eq!(responses[0]["error"]["message"], "too many concurrent commands");
	assert!(started.elapsed() < Duration::from_millis(1900));
	assert_eq!(responses[1]["result"]["structuredContent"]["exitCode"], 0);
	assert_eq!(responses[2]["result"]["structuredContent"]["exitCode"], 0);
	assert_eq!(responses[1]["id"].as_i64().unwrap() + responses[2]["id"].as_i64().unwrap(), 3);
	drop(child.stdin.take());
	child.wait().unwrap();
	std::fs::remove_file(rules).unwrap();
}
