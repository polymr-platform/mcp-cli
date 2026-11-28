use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

#[test]
fn working_directory_is_the_fallback_default_root() {
	let base = std::env::temp_dir().join(format!("mcp-cli-cwd-{}", std::process::id()));
	std::fs::create_dir(&base).unwrap();
	let cwd = base.join("cwd");
	let extra = base.join("extra");
	std::fs::create_dir(&cwd).unwrap();
	std::fs::create_dir(&extra).unwrap();
	let config = base.join("config.json");
	std::fs::write(&config, json!({"roots": [{"path": extra}]}).to_string()).unwrap();
	for with_config in [false, true] {
		let mut command = Command::new(env!("CARGO_BIN_EXE_mcp-cli"));
		command.current_dir(&cwd)
			.arg("--rules").arg(base.join("rules.txt"))
			.env_remove("MCP_ROOT").env_remove("MCP_ALLOWED_ROOTS").env_remove("MCP_CONFIG")
			.env_remove("MCP_RULES_INLINE").env("MCP_ALLOW_ESCAPE", "false")
			.stdin(Stdio::piped()).stdout(Stdio::piped());
		if with_config {
			command.arg("--config").arg(&config);
		}
		let mut child = command.spawn().unwrap();
		let mut stdin = child.stdin.take().unwrap();
		let mut stdout = BufReader::new(child.stdout.take().unwrap());
		let mut id = 0;
		let mut send = |method: &str, params: Value| {
			id += 1;
			writeln!(stdin, "{}", json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})).unwrap();
			let mut line = String::new();
			assert_ne!(stdout.read_line(&mut line).unwrap(), 0);
			let response: Value = serde_json::from_str(&line).unwrap();
			assert_eq!(response["id"], id);
			assert!(response.get("result").is_some(), "{response}");
			response
		};
		for (configuration, requested, expected) in [
			(None, None, &cwd),
			(None, with_config.then_some(&extra), if with_config { &extra } else { &cwd }),
			(Some(json!({"roots": [{"path": extra, "default": true}]})), None, &extra),
			(Some(json!({"roots": []})), None, &cwd)
		] {
			if let Some(configuration) = configuration {
				send("initialize", json!({"capabilities": {"experimental": {"configuration": configuration}}}));
			}
			let mut arguments = json!({"script": "pwd"});
			if let Some(path) = requested {
				arguments["cwd"] = json!(path);
			}
			let response = send("tools/call", json!({"name": "run_script", "arguments": arguments,
				"_meta": {"allowed_scopes": ["execute:cli:*"]}}));
			let output = &response["result"]["structuredContent"];
			assert_eq!(output["exitCode"], 0, "{response}");
			assert_eq!(output["stdout"].as_str().unwrap().trim_end(), expected.canonicalize().unwrap().to_str().unwrap());
		}
		drop(stdin);
		assert!(child.wait().unwrap().success());
	}
	std::fs::remove_dir_all(base).unwrap();
}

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
