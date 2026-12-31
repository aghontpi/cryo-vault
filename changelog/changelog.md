# Changelog

All notable user-facing changes are recorded here. Stable GitHub releases are
cut from reviewed, CI-built artifacts and correspond to a `vX.Y.Z` tag.

## [0.6.1] - 2026-12-31

***Stable release for macOS, Linux, and Windows on x64 and ARM64.***

### Updates

- **Lint gate:** CI and release preparation now run Clippy with warnings treated as errors, including a cognitive complexity limit.

### Fixes

- **Codex capture:** A session that spawned a subagent thread is no longer rejected along with the subagent as a duplicate ID.
- **Claude Code capture:** Subagent transcripts get their own session ID instead of replacing or blocking the parent session.
- **Archive repair:** A parent entry previously written from its subagent is captured again while both transcripts are still on disk.

### Download

Use the [installation instructions](https://github.com/aghontpi/cryo-vault/blob/v0.6.1/README.md#install-a-release) to install or upgrade the CLI and MCP server. The installer defaults to v0.6.1. Download the viewer separately. On macOS or Linux, make the downloaded file executable with `chmod +x`. Run it and open the complete local URL printed in the terminal.

#### CLI

| Platform | x64 | ARM64 |
| --- | --- | --- |
| macOS | `cryo-vault-v0.6.1-macos-x64` | `cryo-vault-v0.6.1-macos-arm64` |
| Linux | `cryo-vault-v0.6.1-linux-x64` | `cryo-vault-v0.6.1-linux-arm64` |
| Windows | `cryo-vault-v0.6.1-windows-x64.exe` | `cryo-vault-v0.6.1-windows-arm64.exe` |

#### MCP server

| Platform | x64 | ARM64 |
| --- | --- | --- |
| macOS | `cryo-vault-mcp-v0.6.1-macos-x64` | `cryo-vault-mcp-v0.6.1-macos-arm64` |
| Linux | `cryo-vault-mcp-v0.6.1-linux-x64` | `cryo-vault-mcp-v0.6.1-linux-arm64` |
| Windows | `cryo-vault-mcp-v0.6.1-windows-x64.exe` | `cryo-vault-mcp-v0.6.1-windows-arm64.exe` |

#### Viewer

| Platform | x64 | ARM64 |
| --- | --- | --- |
| macOS | `cryo-vault-ui-v0.6.1-macos-x64` | `cryo-vault-ui-v0.6.1-macos-arm64` |
| Linux | `cryo-vault-ui-v0.6.1-linux-x64` | `cryo-vault-ui-v0.6.1-linux-arm64` |
| Windows | `cryo-vault-ui-v0.6.1-windows-x64.exe` | `cryo-vault-ui-v0.6.1-windows-arm64.exe` |

### Verification

Regression tests cover both ID collisions and the repair of an overwritten parent. `cargo fmt --check`, `cargo clippy`, `cargo test`, and `./scripts/capture-smoke-test.sh` passed locally. Release CI builds all supported platform targets and smoke-tests packaged viewers.

### Signing Notice

The macOS binaries lack Developer ID signing and notarization. The Windows binaries lack Authenticode signatures.

#### SHA-256

Compare the SHA-256 of your download with its entry in `SHA256SUMS-v0.6.1.txt`.

**Full Changelog**: https://github.com/aghontpi/cryo-vault/compare/v0.6.0...v0.6.1

## [0.6.0] - 2026-12-30

***Stable release for macOS, Linux, and Windows on x64 and ARM64.***

### Added

- **OpenCode capture:** Scanner-only automatic archival of local OpenCode SQLite sessions from `opencode.db` and legacy `opencode-tui-v2.db`. Capture supports current `session_v2` and legacy `session` layouts, reads databases read-only, archives top-level user and model text plus tool calls and results with provenance, stable per-session snapshots, and resumed revisions, and excludes hidden reasoning, system/synthetic/compaction records, delegated child sessions, and binary attachment payloads.

### Updates

- **Capture documentation:** Document OpenCode as a supported `opencode` platform with read-only discovery, visible-content scope, and scanner-only behavior.

### Download

Use the [installation instructions](https://github.com/aghontpi/cryo-vault/blob/v0.6.0/README.md#install-a-release) to install or upgrade the CLI and MCP server. The installer defaults to v0.6.0. Download the viewer separately. On macOS or Linux, make the downloaded file executable with `chmod +x`. Run it and open the complete local URL printed in the terminal.

#### CLI

| Platform | x64 | ARM64 |
| --- | --- | --- |
| macOS | `cryo-vault-v0.6.0-macos-x64` | `cryo-vault-v0.6.0-macos-arm64` |
| Linux | `cryo-vault-v0.6.0-linux-x64` | `cryo-vault-v0.6.0-linux-arm64` |
| Windows | `cryo-vault-v0.6.0-windows-x64.exe` | `cryo-vault-v0.6.0-windows-arm64.exe` |

#### MCP server

| Platform | x64 | ARM64 |
| --- | --- | --- |
| macOS | `cryo-vault-mcp-v0.6.0-macos-x64` | `cryo-vault-mcp-v0.6.0-macos-arm64` |
| Linux | `cryo-vault-mcp-v0.6.0-linux-x64` | `cryo-vault-mcp-v0.6.0-linux-arm64` |
| Windows | `cryo-vault-mcp-v0.6.0-windows-x64.exe` | `cryo-vault-mcp-v0.6.0-windows-arm64.exe` |

#### Viewer

| Platform | x64 | ARM64 |
| --- | --- | --- |
| macOS | `cryo-vault-ui-v0.6.0-macos-x64` | `cryo-vault-ui-v0.6.0-macos-arm64` |
| Linux | `cryo-vault-ui-v0.6.0-linux-x64` | `cryo-vault-ui-v0.6.0-linux-arm64` |
| Windows | `cryo-vault-ui-v0.6.0-windows-x64.exe` | `cryo-vault-ui-v0.6.0-windows-arm64.exe` |

### Verification

The OpenCode capture tests cover SQLite discovery, visible-content normalization, reasoning and attachment exclusion, legacy content fallbacks, scanner-only aliases, idempotency, and resumed revisions. `cargo fmt --check`, `cargo test`, `./scripts/capture-smoke-test.sh`, and `./scripts/docs-validation.sh` passed locally. Release CI builds all supported platform targets and smoke-tests packaged viewers.

### Signing Notice

The macOS binaries lack Developer ID signing and notarization. The Windows binaries lack Authenticode signatures.

#### SHA-256

Compare the SHA-256 of your download with its entry in `SHA256SUMS-v0.6.0.txt`.

**Full Changelog**: https://github.com/aghontpi/cryo-vault/compare/v0.5.3...v0.6.0

## [0.5.3] - 2026-12-28

***Stable release for macOS, Linux, and Windows on x64 and ARM64.***

### Added

- **Installer verification:** Check file and stdin entrypoints, and ensure the installer default matches the crate release version.

### Updates

- **Installer release selection:** Set the default install version to v0.5.3 and validate it against the packaged version.

### Fixes

- **macOS/Linux installer:** Handle Bash invocation from stdin without an unbound `BASH_SOURCE[0]` error.

### Download

Use the [installation instructions](https://github.com/aghontpi/cryo-vault/blob/v0.5.3/README.md#install-a-release) to install or upgrade the CLI and MCP server. The installer defaults to v0.5.3. Download the viewer separately. On macOS or Linux, make the downloaded file executable with `chmod +x`. Run it and open the complete local URL printed in the terminal.

#### CLI

| Platform | x64 | ARM64 |
| --- | --- | --- |
| macOS | `cryo-vault-v0.5.3-macos-x64` | `cryo-vault-v0.5.3-macos-arm64` |
| Linux | `cryo-vault-v0.5.3-linux-x64` | `cryo-vault-v0.5.3-linux-arm64` |
| Windows | `cryo-vault-v0.5.3-windows-x64.exe` | `cryo-vault-v0.5.3-windows-arm64.exe` |

#### MCP server

| Platform | x64 | ARM64 |
| --- | --- | --- |
| macOS | `cryo-vault-mcp-v0.5.3-macos-x64` | `cryo-vault-mcp-v0.5.3-macos-arm64` |
| Linux | `cryo-vault-mcp-v0.5.3-linux-x64` | `cryo-vault-mcp-v0.5.3-linux-arm64` |
| Windows | `cryo-vault-mcp-v0.5.3-windows-x64.exe` | `cryo-vault-mcp-v0.5.3-windows-arm64.exe` |

#### Viewer

| Platform | x64 | ARM64 |
| --- | --- | --- |
| macOS | `cryo-vault-ui-v0.5.3-macos-x64` | `cryo-vault-ui-v0.5.3-macos-arm64` |
| Linux | `cryo-vault-ui-v0.5.3-linux-x64` | `cryo-vault-ui-v0.5.3-linux-arm64` |
| Windows | `cryo-vault-ui-v0.5.3-windows-x64.exe` | `cryo-vault-ui-v0.5.3-windows-arm64.exe` |

### Verification

The installer smoke test covers direct and stdin-based invocation and checks that the installer default matches the crate version. Release CI builds all supported platform targets and smoke-tests packaged viewers.

### Signing Notice

The macOS binaries lack Developer ID signing and notarization. The Windows binaries lack Authenticode signatures.

#### SHA-256

Compare the SHA-256 of your download with its entry in `SHA256SUMS-v0.5.3.txt`.

**Full Changelog**: https://github.com/aghontpi/cryo-vault/compare/v0.5.2...v0.5.3

## [0.5.2] - 2026-12-28

***Stable release for macOS, Linux, and Windows on x64 and ARM64.***

### Fixes

- **macOS capture:** Run the nightly collector through the system shell so launchd can start the unsigned release binary.

### Download

Use the [installation instructions](https://github.com/aghontpi/cryo-vault/blob/v0.5.2/README.md#install-a-release) to install or upgrade the CLI and MCP server. Download the viewer separately. On macOS or Linux, make the downloaded file executable with `chmod +x`. Run it and open the complete local URL printed in the terminal.

#### CLI

| Platform | x64 | ARM64 |
| --- | --- | --- |
| macOS | `cryo-vault-v0.5.2-macos-x64` | `cryo-vault-v0.5.2-macos-arm64` |
| Linux | `cryo-vault-v0.5.2-linux-x64` | `cryo-vault-v0.5.2-linux-arm64` |
| Windows | `cryo-vault-v0.5.2-windows-x64.exe` | `cryo-vault-v0.5.2-windows-arm64.exe` |

#### MCP server

| Platform | x64 | ARM64 |
| --- | --- | --- |
| macOS | `cryo-vault-mcp-v0.5.2-macos-x64` | `cryo-vault-mcp-v0.5.2-macos-arm64` |
| Linux | `cryo-vault-mcp-v0.5.2-linux-x64` | `cryo-vault-mcp-v0.5.2-linux-arm64` |
| Windows | `cryo-vault-mcp-v0.5.2-windows-x64.exe` | `cryo-vault-mcp-v0.5.2-windows-arm64.exe` |

#### Viewer

| Platform | x64 | ARM64 |
| --- | --- | --- |
| macOS | `cryo-vault-ui-v0.5.2-macos-x64` | `cryo-vault-ui-v0.5.2-macos-arm64` |
| Linux | `cryo-vault-ui-v0.5.2-linux-x64` | `cryo-vault-ui-v0.5.2-linux-arm64` |
| Windows | `cryo-vault-ui-v0.5.2-windows-x64.exe` | `cryo-vault-ui-v0.5.2-windows-arm64.exe` |

### Verification

The LaunchAgent command has a regression test for the shell wrapper and its arguments. `cargo fmt --all -- --check` and `cargo test --locked --offline` passed locally. Release CI builds all supported platform targets and smoke-tests packaged viewers.

### Signing Notice

The macOS binaries lack Developer ID signing and notarization. The Windows binaries lack Authenticode signatures.

#### SHA-256

Compare the SHA-256 of your download with its entry in `SHA256SUMS-v0.5.2.txt`.

**Full Changelog**: https://github.com/aghontpi/cryo-vault/compare/v0.5.1...v0.5.2

## [0.5.1] - 2026-12-27

***Stable release for macOS, Linux, and Windows on x64 and ARM64.***

### Fixes

- **Codex capture:** Use each rollout's own session metadata ID when a subagent carries its parent's session ID. Parent and subagent transcripts no longer collide.
- **DeepSeek Harness capture:** Accept sequence-named replacement bounds (`startSeq` and `endSeq`) while continuing to exclude replacement-origin messages.

### Download

Use the [installation instructions](https://github.com/aghontpi/cryo-vault/blob/v0.5.1/README.md#install-a-release) to install or upgrade the CLI and MCP server. Download the viewer separately. On macOS or Linux, make the downloaded file executable with `chmod +x`. Run it and open the complete local URL printed in the terminal.

#### CLI

| Platform | x64 | ARM64 |
| --- | --- | --- |
| macOS | `cryo-vault-v0.5.1-macos-x64` | `cryo-vault-v0.5.1-macos-arm64` |
| Linux | `cryo-vault-v0.5.1-linux-x64` | `cryo-vault-v0.5.1-linux-arm64` |
| Windows | `cryo-vault-v0.5.1-windows-x64.exe` | `cryo-vault-v0.5.1-windows-arm64.exe` |

#### MCP server

| Platform | x64 | ARM64 |
| --- | --- | --- |
| macOS | `cryo-vault-mcp-v0.5.1-macos-x64` | `cryo-vault-mcp-v0.5.1-macos-arm64` |
| Linux | `cryo-vault-mcp-v0.5.1-linux-x64` | `cryo-vault-mcp-v0.5.1-linux-arm64` |
| Windows | `cryo-vault-mcp-v0.5.1-windows-x64.exe` | `cryo-vault-mcp-v0.5.1-windows-arm64.exe` |

#### Viewer

| Platform | x64 | ARM64 |
| --- | --- | --- |
| macOS | `cryo-vault-ui-v0.5.1-macos-x64` | `cryo-vault-ui-v0.5.1-macos-arm64` |
| Linux | `cryo-vault-ui-v0.5.1-linux-x64` | `cryo-vault-ui-v0.5.1-linux-arm64` |
| Windows | `cryo-vault-ui-v0.5.1-windows-x64.exe` | `cryo-vault-ui-v0.5.1-windows-arm64.exe` |

### Verification

Regression tests cover Codex parent and subagent identity and DeepSeek replacement bounds. The release workflow runs the test suite and packaged viewer smoke tests.

### Signing Notice

The macOS binaries lack Developer ID signing and notarization. The Windows binaries lack Authenticode signatures.

#### SHA-256

Compare the SHA-256 of your download with its entry in `SHA256SUMS-v0.5.1.txt`.

**Full Changelog**: https://github.com/aghontpi/cryo-vault/compare/v0.5.0...v0.5.1

## [0.5.0] - 2026-12-20

***Stable release for macOS, Linux, and Windows on x64 and ARM64.***

### Added

- **DeepSeek Harness capture:** Scanner-only automatic archival of local DeepSeek Harness v4 session logs in plain or compressed form. Capture selects the highest canonical generation, keeps append-origin human user, model, and tool turns with provenance, revisions resumed sessions, and excludes hidden reasoning, request and provider replay state, system/developer prompts, injected context, replacement-origin surface records, partial streams, and delegated subagent trees. Legacy v0–v3 logs are reported as unsupported without modification.

### Download

Use the [installation instructions](https://github.com/aghontpi/cryo-vault/blob/v0.5.0/README.md#install-a-release) to install or upgrade the CLI and MCP server. Download the viewer separately. On macOS or Linux, make the downloaded file executable with `chmod +x`. Run it and open the complete local URL printed in the terminal.

#### CLI

| Platform | x64 | ARM64 |
| --- | --- | --- |
| macOS | `cryo-vault-v0.5.0-macos-x64` | `cryo-vault-v0.5.0-macos-arm64` |
| Linux | `cryo-vault-v0.5.0-linux-x64` | `cryo-vault-v0.5.0-linux-arm64` |
| Windows | `cryo-vault-v0.5.0-windows-x64.exe` | `cryo-vault-v0.5.0-windows-arm64.exe` |

#### MCP server

| Platform | x64 | ARM64 |
| --- | --- | --- |
| macOS | `cryo-vault-mcp-v0.5.0-macos-x64` | `cryo-vault-mcp-v0.5.0-macos-arm64` |
| Linux | `cryo-vault-mcp-v0.5.0-linux-x64` | `cryo-vault-mcp-v0.5.0-linux-arm64` |
| Windows | `cryo-vault-mcp-v0.5.0-windows-x64.exe` | `cryo-vault-mcp-v0.5.0-windows-arm64.exe` |

#### Viewer

| Platform | x64 | ARM64 |
| --- | --- | --- |
| macOS | `cryo-vault-ui-v0.5.0-macos-x64` | `cryo-vault-ui-v0.5.0-macos-arm64` |
| Linux | `cryo-vault-ui-v0.5.0-linux-x64` | `cryo-vault-ui-v0.5.0-linux-arm64` |
| Windows | `cryo-vault-ui-v0.5.0-windows-x64.exe` | `cryo-vault-ui-v0.5.0-windows-arm64.exe` |

### Verification

Local validation passed: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test` (130 passed), `node --test tests/ui_search.test.mjs` (2 passed), `./scripts/capture-smoke-test.sh`, and `./scripts/docs-validation.sh`. The packaged Linux and Windows x64 viewers are smoke-tested in the release workflow. Runtime verification on native Intel Macs, Linux ARM64, and Windows ARM64 is pending.

### Signing Notice

The macOS binaries lack Developer ID signing and notarization. The Windows binaries lack Authenticode signatures.

#### SHA-256

Compare the SHA-256 of your download with its entry in `SHA256SUMS-v0.5.0.txt`.

**Full Changelog**: https://github.com/aghontpi/cryo-vault/compare/v0.4.1...v0.5.0

## [0.4.1] - 2026-12-09

***Stable release for macOS, Linux, and Windows on x64 and ARM64.***

### Fixes

- **Capture dry runs:** Preview which sessions would be written and which files still need an unchanged observation. Repeated previews leave the archive and capture state untouched.

### Download

Use the [installation instructions](https://github.com/aghontpi/cryo-vault/blob/v0.4.1/README.md#install-a-release) to install or upgrade the CLI and MCP server. Download the viewer separately. On macOS or Linux, make the downloaded file executable with `chmod +x`. Run it and open the complete local URL printed in the terminal.

| Platform | x64 viewer | ARM64 viewer |
| --- | --- | --- |
| macOS | `cryo-vault-ui-v0.4.1-macos-x64` | `cryo-vault-ui-v0.4.1-macos-arm64` |
| Linux | `cryo-vault-ui-v0.4.1-linux-x64` | `cryo-vault-ui-v0.4.1-linux-arm64` |
| Windows | `cryo-vault-ui-v0.4.1-windows-x64.exe` | `cryo-vault-ui-v0.4.1-windows-arm64.exe` |

### Verification

The packaged Linux and Windows x64 viewers are smoke-tested in the release workflow. Runtime verification on native Intel Macs, Linux ARM64, and Windows ARM64 is pending.

### Signing Notice

The macOS binaries lack Developer ID signing and notarization. The Windows binaries lack Authenticode signatures.

#### SHA-256

Compare the SHA-256 of your download with its entry in `SHA256SUMS-v0.4.1.txt`.

**Full Changelog**: https://github.com/aghontpi/cryo-vault/compare/v0.4.0...v0.4.1

## [0.4.0] - 2026-12-09

***Stable release for macOS, Linux, and Windows on x64 and ARM64.***

### Added

- **Local conversation viewer:** Browse and search archived conversations, filter by source and date, inspect session details, and find text within an open conversation.

### Updates

- **Builds:** Use supported macOS runners and pin the cross-compilation tools for Linux and Windows.
- **Release bundles:** Include standalone viewer binaries for macOS, Linux, and Windows on x64 and ARM64.

### Fixes

- **Cursor capture:** Import transcripts whose message roles are stored outside the nested message content.

### Download

Use the [installation instructions](https://github.com/aghontpi/cryo-vault/blob/v0.4.0/README.md#install-a-release) to install or upgrade the CLI and MCP server. Download the viewer separately. On macOS or Linux, make the downloaded file executable with `chmod +x`. Run it and open the complete local URL printed in the terminal.

| Platform | x64 viewer | ARM64 viewer |
| --- | --- | --- |
| macOS | `cryo-vault-ui-v0.4.0-macos-x64` | `cryo-vault-ui-v0.4.0-macos-arm64` |
| Linux | `cryo-vault-ui-v0.4.0-linux-x64` | `cryo-vault-ui-v0.4.0-linux-arm64` |
| Windows | `cryo-vault-ui-v0.4.0-windows-x64.exe` | `cryo-vault-ui-v0.4.0-windows-arm64.exe` |

### Verification

Local macOS ARM64 and x64 builds passed viewer startup and search smoke tests, with the x64 test running under Rosetta. The packaged Linux and Windows x64 viewers are smoke-tested in the release workflow. Runtime verification on native Intel Macs, Linux ARM64, and Windows ARM64 is pending.

### Signing Notice

The macOS binaries lack Developer ID signing and notarization. The Windows binaries lack Authenticode signatures.

#### SHA-256

Compare the SHA-256 of your download with its entry in `SHA256SUMS-v0.4.0.txt`.

**Full Changelog**: https://github.com/aghontpi/cryo-vault/compare/v0.3.0...v0.4.0

## [0.3.0] - 2026-09-04

### Added

- Automatic capture of local coding-agent transcripts for Codex, Claude Code,
  GitHub Copilot CLI, Cursor, Gemini CLI, and Google Antigravity.
- Native hooks and a default-on nightly scheduler to queue and capture eligible
  transcripts without recording transcript content in diagnostics.
- `cryo capture run`, `status`, `install`, `uninstall`, and `hint` commands,
  including platform filters, dry-run mode, verbose output, JSON diagnostics,
  and settle-time support.
- Provenance metadata and `cryo audit provenance` for inspecting archive origin
  and extraction quality.

### Updates

- Capture now uses stable-file gating, source fingerprints, resumable sessions,
  content-based deduplication, and latest-revision semantics.
- The installer enables a 23:00 local capture job by default, with explicit
  `--no-capture` / `-NoCapture` opt-outs.
- Capture support and operational guidance are documented in the README, with
  an end-to-end smoke test for the supported workflow.

### Fixes

- Recovered visible Antigravity event transcripts, including tool context.
- Corrected changed-transcript revision behavior and protected replay
  idempotency across storage and indexed search paths.
- Hardened transcript discovery, state recovery, malformed-input handling, and
  cross-segment search behavior.

### Verification

- `cargo fmt --check`
- `cargo test`
- `./scripts/capture-smoke-test.sh`

**Full Changelog**: https://github.com/aghontpi/cryo-vault/compare/v0.2.0...v0.3.0
