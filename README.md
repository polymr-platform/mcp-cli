# mcp-cli

Rust-based MCP server for running CLI scripts with strict command safety controls.

## Build

```bash
cargo build
```

## Run

```bash
cargo run
```

## Setup

On startup the server ensures a `rules.txt` file exists in `.mcp-cli`.

## Configuration

Configuration sources are merged in this order (SEP-1596):

1. Environment/CLI defaults
2. `--config` / `MCP_CONFIG` JSON
3. `initialize` params via `capabilities.experimental.configuration`

Supported CLI flags:

- `--root <path>`: default root (default: CWD)
- `--allow-root <path>`: additional root (repeatable)
- `--allow-escape`: allow paths outside configured roots
- `--dynamic-scopes`: allow execution when scopes are only known at runtime
- `--max-output-bytes <n>`: cap combined retained stdout/stderr bytes (default: `65536`)
- `--max-concurrent-commands <n>`: simultaneous scripts per server process (default: `8`, minimum: `1`)
- `--rules <path>`: rules file path (default: `.mcp-cli/rules.txt`)
- `--config <path>`: config JSON file
- `--print-config-schema`: print configuration schema and exit

Configuration fields:

- `roots`: replaces the previous server-configured root list, not the roots supplied through `POLYMR_FILE_ROOTS`. If empty or no entry has `default: true`, commands start in the server's startup working directory unless a `cwd` is supplied. Other configured roots remain available by absolute path.
- `rules`: inline rules in the same DSL format as the rules file
- `dynamic_scopes`: allow execution when scopes are only known at runtime
- `max_output_bytes`: maximum combined raw stdout/stderr bytes retained
- `max_concurrent_commands`: maximum simultaneous scripts per server process (default: `8`)

Example:

```json
{
	"max_output_bytes": 65536,
	"rules": [
		"execute:cli:safe:gh -> gh repo [view,list]",
		"disable execute:cli:safe:gh -> gh repo [view,list]"
	]
}
```

Environment variables:

- `MCP_ROOT`: same as `--root`
- `MCP_ALLOWED_ROOTS`: comma-separated list for `--allow-root`
- `MCP_ALLOW_ESCAPE`: `1|true|yes`
- `MCP_DYNAMIC_SCOPES`: `1|true|yes`
- `MCP_MAX_OUTPUT_BYTES`: same as `--max-output-bytes`
- `MCP_MAX_CONCURRENT_COMMANDS`: same as `--max-concurrent-commands`
- `MCP_RULES`: same as `--rules`
- `MCP_RULES_INLINE`: inline rules in the same DSL format as the rules file
- `MCP_CONFIG`: same as `--config`
- `POLYMR_FILE_ROOTS`: optional JSON array of objects with an absolute `path` string pointing to an existing directory and a `primary` boolean. Unknown fields are rejected, and exactly one entry must have `primary: true`. Invalid values fail startup. These checks do not apply to legacy root configuration.

For example: `POLYMR_FILE_ROOTS='[{"path":"/workspace/main","primary":true},{"path":"/workspace/shared, assets","primary":false}]'`.

Polymr roots are added to the CLI's allowed roots, including after a config file or `initialize` replaces the server-configured list. Duplicate canonical paths are merged without changing the configured default. The `primary` flag identifies the primary workspace folder; it does not set the working directory. Roots are used by the CLI's working-directory and scope checks. They do not grant command permissions or sandbox launched processes.

Calls can execute concurrently within one server process; responses may arrive out of request order and are matched by JSON-RPC ID. Calls exceeding `max_concurrent_commands` receive a `too many concurrent commands` error instead of waiting. Changing that limit via `initialize` requires no active commands.

Commands default to a 15-minute timeout. `timeout_ms` may exceed 15 minutes, but must be a positive integer. Timed-out commands and their process groups are terminated.

Output is drained continuously, retaining at most `max_output_bytes` raw bytes across stdout and stderr combined (half from the start, half from the end). Each stream with omitted content contains an inline `[... N bytes stripped from stdout/stderr ...]` marker between its retained beginning and end; `structuredContent.outputLimit` reports original byte counts and omitted bytes. Markers and UTF-8 replacement characters can make the rendered response slightly larger than the raw-byte limit.

`structuredContent.finalCwd` reports the executing Bash shell's physical working directory on ordinary completion on Unix, even with a nonzero exit code. It is always `null` on Windows and is also `null` when the directory cannot be confirmed, for example after an early `exit`, `exec`, a signal, or with active traps. Reporting uses a separate Unix channel and does not add to stdout or stderr. The appended report step is observable to scripts that inspect their Bash command string or trace execution. Protocol errors such as timeouts still have no structured result.

## Rules file

Rules live in `.mcp-cli/rules.txt`. The file is additive: when the bundled defaults expand, new rules are appended without removing or rewriting user edits.
You can also supply inline rules through configuration (`rules`) or `MCP_RULES_INLINE`.
Rule precedence is first match wins, ordered as: inline config rules, then rules in the file, then appended defaults.

Scope decisions use `_meta.allowed_scopes` and `_meta.denied_scopes` on each tool call.
If a scope is missing or denied, the call is rejected (unless `dynamic_scopes` is true), and the response includes `_meta.requested_scopes`.
Denied scopes are compounded: denying `execute:cli:safe` denies any `execute:cli:safe:*` scope.

To disable a default rule, prefix it with `disable`:

```
disable execute:cli:safe:gh -> gh repo [view,list]
```

### Rule format

```
<scope> -> <pattern>
```

- `scope` is typically `execute:cli:safe:<tool>` or `execute:cli:unsafe:<tool>`.
- `pattern` starts with the tool name and may include extra tokens.
- Token matching is order-insensitive by default.
- Lists: `[a,b]` means allow-list, `[!a,!b]` means deny-list.
- Wildcard: `*` means any token.
- Subcommand inheritance: use `execute:cli:inherit` with `{subcommand}` to inherit scope from a wrapped command.

Examples:

```
execute:cli:safe:gh -> gh repo [view,list]
execute:cli:unsafe:gh -> gh repo [create,delete]
execute:cli:inherit -> xargs {subcommand}
execute:cli:unsafe:xargs -> xargs
```

Token order matters when you include explicit lists. For example, given `gh repo [view,list]`:

```
gh repo view file.txt   # allowed
gh repo file.txt view   # denied
```

## Default rules

Safe defaults (read-only commands):

Note: output/input redirects (`>`, `>>`, `<`, `<<`, etc.) are always treated as unsafe, even for safe commands.

- `execute:cli:safe:ls` -> list directory contents
- `execute:cli:safe:pwd` -> print working directory
- `execute:cli:safe:whoami` -> show current user
- `execute:cli:safe:id` -> show user/group ids
- `execute:cli:safe:uname` -> system info
- `execute:cli:safe:date` -> current date/time
- `execute:cli:safe:time` -> timing wrapper
- `execute:cli:safe:env` -> environment listing
- `execute:cli:safe:printenv` -> environment listing
- `execute:cli:safe:echo` -> print text
- `execute:cli:safe:printf` -> print formatted text
- `execute:cli:safe:which` -> locate binaries
- `execute:cli:safe:type` -> shell type lookup
- `execute:cli:safe:command` -> shell command lookup
- `execute:cli:safe:test` -> test expression
- `execute:cli:safe:stat` -> file metadata
- `execute:cli:safe:file` -> file type detection
- `execute:cli:safe:head` -> read file head
- `execute:cli:safe:tail` -> read file tail
- `execute:cli:safe:less` -> pager
- `execute:cli:safe:more` -> pager
- `execute:cli:safe:du` -> disk usage
- `execute:cli:safe:df` -> filesystem usage
- `execute:cli:safe:lsblk` -> list block devices
- `execute:cli:safe:mount` -> list mounts
- `execute:cli:safe:ps` -> process listing
- `execute:cli:safe:top` -> process monitor
- `execute:cli:safe:wc` -> count lines/words
- `execute:cli:safe:cut` -> select columns
- `execute:cli:safe:sort` -> sort text
- `execute:cli:safe:uniq` -> unique filtering
- `execute:cli:safe:tr` -> translate characters
- `execute:cli:safe:grep` -> search text
- `execute:cli:safe:find` -> search files (read-only flags)
- `execute:cli:safe:sed` -> stream edit (no in-place)
- `execute:cli:safe:awk` -> text processing
- `execute:cli:safe:rg` -> ripgrep search
- `execute:cli:safe:jar` -> list jar contents
- `execute:cli:safe:javap` -> inspect Java classfiles
- `execute:cli:safe:tar` -> list tar contents
- `execute:cli:safe:unzip` -> list zip contents
- `execute:cli:safe:fd` -> file finder
- `execute:cli:safe:cat` -> read files
- `execute:cli:safe:basename` -> path basename
- `execute:cli:safe:dirname` -> path dirname
- `execute:cli:safe:realpath` -> resolve absolute path
- `execute:cli:safe:readlink` -> resolve symlink
- `execute:cli:safe:sha256sum` -> hash
- `execute:cli:safe:shasum` -> hash
- `execute:cli:safe:md5sum` -> hash
- `execute:cli:safe:cksum` -> checksum
- `execute:cli:safe:diff` -> compare files
- `execute:cli:safe:cmp` -> compare files
- `execute:cli:safe:comm` -> compare sorted files
- `execute:cli:safe:nl` -> number lines
- `execute:cli:safe:fmt` -> format text
- `execute:cli:safe:column` -> format columns
- `execute:cli:safe:od` -> octal dump
- `execute:cli:safe:hexdump` -> hex dump
- `execute:cli:safe:strings` -> extract strings
- `execute:cli:safe:jq` -> JSON processing
- `execute:cli:safe:yq` -> YAML processing
- `execute:cli:safe:cd` -> change directory
- `execute:cli:safe:set` -> shell options
- `execute:cli:safe:git` -> read-only git commands
- `execute:cli:safe:gh` -> read-only GitHub CLI commands
- `execute:cli:safe:docker` -> read-only Docker queries
- `execute:cli:safe:kubectl` -> read-only Kubernetes queries
- `execute:cli:safe:terraform` -> read-only Terraform queries
- `execute:cli:safe:helm` -> read-only Helm queries
- `execute:cli:safe:npm` -> read-only npm queries
- `execute:cli:safe:yarn` -> read-only Yarn queries
- `execute:cli:safe:pnpm` -> read-only pnpm queries
- `execute:cli:safe:pip` -> read-only pip queries

Unsafe defaults (explicit scope required):

- `execute:cli:unsafe:xargs` -> command wrapper
- `execute:cli:unsafe:rm` -> remove files/directories
- `execute:cli:unsafe:mv` -> move/rename
- `execute:cli:unsafe:cp` -> copy
- `execute:cli:unsafe:mkdir` -> create directories
- `execute:cli:unsafe:rmdir` -> remove directories
- `execute:cli:unsafe:touch` -> update timestamps/create
- `execute:cli:unsafe:chmod` -> change permissions
- `execute:cli:unsafe:chown` -> change ownership
- `execute:cli:unsafe:ln` -> link files
- `execute:cli:unsafe:sudo` -> privilege escalation
- `execute:cli:unsafe:bash` -> shell execution
- `execute:cli:unsafe:sh` -> shell execution
- `execute:cli:unsafe:zsh` -> shell execution
- `execute:cli:unsafe:fish` -> shell execution
- `execute:cli:unsafe:python` -> scripting
- `execute:cli:unsafe:python3` -> scripting
- `execute:cli:unsafe:perl` -> scripting
- `execute:cli:unsafe:ruby` -> scripting
- `execute:cli:unsafe:node` -> scripting
- `execute:cli:unsafe:npm` -> package manager
- `execute:cli:unsafe:yarn` -> package manager
- `execute:cli:unsafe:pnpm` -> package manager
- `execute:cli:unsafe:cargo` -> build tool
- `execute:cli:unsafe:go` -> build tool
- `execute:cli:unsafe:dotnet` -> build tool
- `execute:cli:unsafe:mvn` -> build tool
- `execute:cli:unsafe:mvnw` -> build tool
- `execute:cli:unsafe:gradle` -> build tool
- `execute:cli:unsafe:gradlew` -> build tool
- `execute:cli:unsafe:git` -> VCS
- `execute:cli:unsafe:gh` -> GitHub CLI
- `execute:cli:unsafe:docker` -> container management
- `execute:cli:unsafe:kubectl` -> cluster management
- `execute:cli:unsafe:terraform` -> infrastructure management
- `execute:cli:unsafe:helm` -> Kubernetes package manager
- `execute:cli:unsafe:aws` -> cloud CLI
- `execute:cli:unsafe:gcloud` -> cloud CLI
- `execute:cli:unsafe:az` -> cloud CLI
- `execute:cli:unsafe:psql` -> database client
- `execute:cli:unsafe:mysql` -> database client
- `execute:cli:unsafe:sqlite3` -> database client
- `execute:cli:unsafe:curl` -> network access
- `execute:cli:unsafe:wget` -> network access
- `execute:cli:unsafe:ssh` -> network access
- `execute:cli:unsafe:scp` -> network access
- `execute:cli:unsafe:rsync` -> network access
- `execute:cli:unsafe:tar` -> archive handling
- `execute:cli:unsafe:zip` -> archive handling
- `execute:cli:unsafe:unzip` -> archive handling
- `execute:cli:unsafe:make` -> build tool
