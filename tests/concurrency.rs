use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

#[test]
fn workspace_roots_merge_without_overriding_configured_cwd_or_policy() {
	let base = std::env::temp_dir().join(format!("mcp-cli-cwd-{}", std::process::id()));
	std::fs::create_dir(&base).unwrap();
	let cwd = base.join("cwd");
	let extra = base.join("extra");
	let primary = base.join("primary");
	let additional = base.join("shared, assets");
	for path in [&cwd, &extra, &primary, &additional] {
		std::fs::create_dir(path).unwrap();
	}
	let config = base.join("config.json");
	std::fs::write(&config, json!({"roots": [{"path": extra}]}).to_string()).unwrap();
	let primary_only = json!([{"path": primary, "primary": true}]);
	let multiple = json!([
		{"path": additional, "primary": false},
		{"path": primary, "primary": true},
		{"path": primary.join("."), "primary": false}
	]);
	for (workspace_roots, with_config, explicit_root) in [
		(None, false, false),
		(None, true, false),
		(Some(&primary_only), false, false),
		(Some(&multiple), true, false),
		(Some(&multiple), false, true),
	] {
		let mut command = Command::new(env!("CARGO_BIN_EXE_mcp-cli"));
		command.current_dir(&cwd)
			.arg("--rules").arg(base.join("rules.txt"))
			.env_remove("MCP_ROOT").env_remove("MCP_ALLOWED_ROOTS").env_remove("MCP_CONFIG")
			.env_remove("MCP_RULES_INLINE").env_remove("POLYMR_FILE_ROOTS")
			.env("MCP_ALLOW_ESCAPE", "false")
			.stdin(Stdio::piped()).stdout(Stdio::piped());
		if let Some(roots) = workspace_roots {
			command.env("POLYMR_FILE_ROOTS", roots.to_string());
		}
		if explicit_root {
			command.arg("--root").arg(&extra);
		}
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
			response
		};
		let check_cwd = |send: &mut dyn FnMut(&str, Value) -> Value, requested: Option<&std::path::PathBuf>,
			expected: Option<&std::path::PathBuf>, deny_pwd: bool| {
			let mut arguments = json!({"script": "pwd"});
			if let Some(path) = requested {
				arguments["cwd"] = json!(path);
			}
			let response = send("tools/call", json!({"name": "run_script", "arguments": arguments,
				"_meta": {"allowed_scopes": ["execute:cli:*"],
					"denied_scopes": if deny_pwd { vec!["execute:cli:safe:pwd"] } else { vec![] }}}));
			if deny_pwd {
				assert_eq!(response["error"]["message"], "missing required scopes", "{response}");
				assert_eq!(response["error"]["_meta"]["requested_scopes"], json!([]), "{response}");
			}
			else if let Some(expected) = expected {
				let output = &response["result"]["structuredContent"];
				assert_eq!(output["exitCode"], 0, "{response}");
				assert_eq!(output["stdout"].as_str().unwrap().trim_end(), expected.canonicalize().unwrap().to_str().unwrap());
			}
			else {
				assert_eq!(response["error"]["message"], "cwd must be within allowed roots", "{response}");
			}
		};
		check_cwd(&mut send, None, Some(if explicit_root { &extra } else { &cwd }), false);
		check_cwd(&mut send, Some(&extra), (with_config || explicit_root).then_some(&extra), false);
		check_cwd(&mut send, Some(&primary), workspace_roots.is_some().then_some(&primary), false);
		let has_additional = workspace_roots == Some(&multiple);
		check_cwd(&mut send, Some(&additional), has_additional.then_some(&additional), false);
		if has_additional {
			check_cwd(&mut send, Some(&additional), None, true);
		}
		for (roots, default) in [
			(json!([{"path": extra}, {"path": primary.join("."), "default": true}]), &primary),
			(json!([]), &cwd),
		] {
			let response = send("initialize", json!({"capabilities": {"experimental": {"configuration": {"roots": roots}}}}));
			assert!(response.get("result").is_some(), "{response}");
			for (requested, expected) in [
				(None, Some(default)),
				(Some(&extra), (default == &primary).then_some(&extra)),
				(Some(&primary), (workspace_roots.is_some() || default == &primary).then_some(&primary)),
				(Some(&additional), has_additional.then_some(&additional)),
			] {
				check_cwd(&mut send, requested, expected, false);
			}
		}
		drop(stdin);
		assert!(child.wait().unwrap().success());
	}
	std::fs::remove_dir_all(base).unwrap();
}

#[cfg(unix)]
#[test]
fn run_script_reports_only_observed_final_cwd() {
	let base = std::env::temp_dir().join(format!("mcp-cli-final-cwd-{}", std::process::id()));
	std::fs::create_dir(&base).unwrap();
	struct Fixture(std::path::PathBuf);
	impl Drop for Fixture {
		fn drop(&mut self) {
			if let Err(err) = std::fs::remove_dir_all(&self.0) {
				eprintln!("failed to remove fixture: {err}");
			}
		}
	}
	let fixture = Fixture(base.canonicalize().unwrap());
	let base = &fixture.0;
	let sub = base.join("space dir");
	std::fs::create_dir(&sub).unwrap();
	let mut child = Command::new(env!("CARGO_BIN_EXE_mcp-cli"))
		.current_dir(base).env_clear().env("HOME", base).env("PATH", "/usr/bin:/bin")
		.arg("--rules").arg(base.join("rules.txt"))
		.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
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
		response
	};
	let tools = send("tools/list", json!({}));
	let tool = &tools["result"]["tools"][0];
	assert_eq!(tool["inputSchema"], json!({
		"type": "object", "required": ["script"], "additionalProperties": false,
		"properties": {
			"script": {"type": "string", "description": "Bash script to run. Multi-line supported."},
			"cwd": {"type": "string", "description": "Working directory for the script."},
			"timeout_ms": {"type": "integer", "minimum": 1, "description": "Execution timeout in milliseconds. Default: 900000 (15 minutes)."}
		}
	}));
	assert_eq!(tool["outputSchema"]["properties"]["finalCwd"]["type"], json!(["string", "null"]));
	let mut call = |arguments: Value| send("tools/call", json!({"name": "run_script", "arguments": arguments,
		"_meta": {"allowed_scopes": ["execute:cli:*"]}}));
	for (script, code, cwd, out, err, text) in [
		(":", Some(0), Some(base), "", "", ""),
		("cd 'space dir'", Some(0), Some(&sub), "", "", ""),
		("cd 'space dir' && false", Some(1), Some(&sub), "", "", ""),
		("(cd 'space dir')", Some(0), Some(base), "", "", ""),
		("set -e; false && true", Some(1), Some(base), "", "", ""),
		("printf out; printf err >&2; false", Some(1), Some(base), "out", "err", "out\n--\nerr"),
		("cd 'space dir'; exit 7", Some(7), None, "", "", ""),
		("cd 'space dir'; exec true", Some(0), None, "", "", ""),
		("set -e; cd 'space dir'; false", Some(1), None, "", "", ""),
		("kill -KILL \"$$\"", None, None, "", "", ""),
		("trap 'printf %s \"$?\"; cd ..' EXIT; cd 'space dir'; false", Some(1), None, "1", "", "1"),
		("printf %s tail\\", Some(0), None, "tail\\", "", "tail\\"),
		("for f in /dev/fd/*; do if [[ -S $f ]]; then n=${f##*/}; exec {n}>&-; fi; done; false", Some(1), None, "", "", ""),
		("for f in /dev/fd/*; do if [[ -S $f ]]; then eval \"exec ${f##*/}>&2\"; fi; done; false", Some(1), None, "", "", ""),
	] {
		let response = call(json!({"script": script}));
		let result = &response["result"];
		assert_eq!(result["structuredContent"], json!({"finalCwd": cwd, "exitCode": code, "stdout": out, "stderr": err}), "{script}: {response}");
		assert_eq!(result["content"], json!([{"type": "text", "text": text}]), "{script}: {response}");
	}
	let response = call(json!({}));
	assert!(response.get("result").is_none());
	assert_eq!(response["error"]["message"], "script is required");
	let response = call(json!({"script": "sleep 1", "timeout_ms": 30}));
	assert!(response.get("result").is_none());
	assert_eq!(response["error"]["message"], "command timeout after 30 ms");
	drop(stdin);
	assert!(child.wait().unwrap().success());
}

#[test]
fn malformed_workspace_roots_fail_startup() {
	for input in [
		"", "[", "{}", "[]",
		r#"[{"path":"/workspace"}]"#,
		r#"[{"path":42,"primary":true}]"#,
		r#"[{"path":"/workspace","primary":"true"}]"#,
		r#"[{"path":"relative","primary":true}]"#,
		r#"[{"path":"/workspace","primary":false}]"#,
		r#"[{"path":"/workspace","primary":true},{"path":"/other","primary":true}]"#,
	] {
		let output = Command::new(env!("CARGO_BIN_EXE_mcp-cli"))
			.env_clear().env("POLYMR_FILE_ROOTS", input)
			.output().unwrap();
		let stderr = String::from_utf8_lossy(&output.stderr);
		assert!(!output.status.success() && stderr.contains("POLYMR_FILE_ROOTS"), "{input:?}: {stderr}");
	}
}

#[test]
fn workspace_root_entries_require_existing_directories_and_known_fields() {
	let base = std::env::temp_dir().join(format!("mcp-cli-root-validation-{}", std::process::id()));
	std::fs::create_dir(&base).unwrap();
	let directory = base.join("workspace, main");
	std::fs::create_dir(&directory).unwrap();
	let file = base.join("file");
	std::fs::write(&file, "not a directory").unwrap();
	let missing = base.join("missing");
	let legacy_config = base.join("config.json");
	std::fs::write(&legacy_config, json!({"roots": [
		{"path": file, "default": true, "ignored": true}, {"path": missing}
	]}).to_string()).unwrap();
	for (entry, expected_error) in [
		(json!({"path": file, "primary": true}), Some("path is not a directory")),
		(json!({"path": missing, "primary": true}), Some("cannot resolve")),
		(json!({"path": file.join("child"), "primary": true}), Some("cannot resolve")),
		(json!({"path": directory, "primary": true, "default": true}), Some("unknown field `default`")),
		(json!({"path": directory, "primary": true}), None),
	] {
		let output = Command::new(env!("CARGO_BIN_EXE_mcp-cli"))
			.current_dir(&base).env_clear()
			.arg("--config").arg(&legacy_config)
			.env("POLYMR_FILE_ROOTS", json!([entry]).to_string())
			.output().unwrap();
		let stderr = String::from_utf8_lossy(&output.stderr);
		if let Some(expected_error) = expected_error {
			assert!(!output.status.success(), "{entry}");
			assert!(stderr.contains("POLYMR_FILE_ROOTS") && stderr.contains(expected_error), "{entry}: {stderr}");
		}
		else {
			assert!(output.status.success(), "{entry}: {stderr}");
		}
	}
	std::fs::remove_dir_all(base).unwrap();
}

#[test]
fn concurrent_calls_are_matched_by_id_and_limit_is_enforced() {
	let rules = std::env::temp_dir().join(format!("mcp-cli-rules-{}", std::process::id()));
	let mut child = Command::new(env!("CARGO_BIN_EXE_mcp-cli"))
		.arg("--rules").arg(&rules)
		.arg("--max-concurrent-commands").arg("2")
		.env_remove("POLYMR_FILE_ROOTS")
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
