# rug-csharp-lint

The Rust scanner ships as `rug-scan` for command-line scans and diagnostics over LSP. The Roslyn scanner serves as the reference for the five shipped syntax rules. Keep their diagnostics byte-identical on the shared fixtures and pinned corpora.

- `rust/src/main.rs` owns CLI dispatch and connects the parsers, scanner, cache, and editor server.
- `rust/src/recovery/` owns malformed-source recovery. Its entry point selects a repair and keeps repair order stable. `rewrite.rs` handles byte-preserving rewrites. `completion.rs` handles incomplete tokens and lists at the end of a buffer.
- `rust/src/lsp.rs` owns open documents, edit versions, UTF-16 positions, and stdio diagnostics. Keep raw trees for incremental edits. Speculative repairs use separate trees.
- `reference/roslyn/` contains `RugScan`, built with the pinned .NET SDK in `global.json`. Release archives contain the standalone Rust executable.
- `fixtures/` owns the diagnostic contract. `bench/` runs CLI parity and cache checks and measures LSP round trips. `scripts/release.py` builds and verifies the installable archives.

RUG1001 recognizes configured assertion calls and direct assertion helpers in the same type declaration. It does not traverse base classes, separate partial declarations, or helper chains. When adding coverage, exercise its observable CLI or LSP result in the shared contract.

## Verify on DEV-3

Run Cargo and .NET on DEV-3. Linux verification uses Python 3.12+, the pinned Rust toolchain, the native C compiler, Git, Bash, and GNU time. Exclude `rust/target`, `reference/roslyn/bin`, `reference/roslyn/obj`, and AppleDouble `._*` files when copying source from macOS.

```sh
python3 scripts/release.py
python3 scripts/release.py --bench --corpora /path/to/pinned-checkouts
```

The first command checks the installed CLI, selective cache invalidation, Unity compiler response files, and editor diagnostics against the reference. The second adds fixture and corpus parity with cold, warm, and disabled scanner caches. The corpus paths and revisions come from `scripts/release.py`. Run `python scripts/release.py` on native Windows x64 when Windows runtime verification is in scope. The existing Linux Jenkins lane cross-builds the Windows archive.

Change expected findings only for intentional behavior changes. Preserve fixture bytes, including BOM and CRLF inputs. Delete task-owned temporary builds after verification. Commit, push, or publish only when asked.

## Jenkins access from DEV-3

Use the native Jenkins build linked from the exact commit's check. Start with the configured WispKey relay and the paired owner project. Check relay enrollment with the MCP server's `WISPKEY_VAULT_PATH`.

For console text or artifacts, use the approved WispKey route that returns the body. On `relay_unconfirmed`, check the Mac tray, Cloud owner presence, or Jenkins before retrying. A stale owner heartbeat can leave the tray empty.

If the public Jenkins endpoint returns an edge error, resolve the `jenkins` connection for `rug-dev-3` in the machine registry. From the Mac, use the connection's WispKey read-only credential for the native Jenkins API. Verify identity at `whoAmI/api/json` before reading the build or its artifacts.

The [README](README.md) covers installation, consumer project setup, and measured benchmarks. Research lives in the C# Lint Linear project. [Competitors and reuse](https://linear.app/rankupgames/document/competitors-and-reuse-129428d0304e) · [Test gardening](https://linear.app/rankupgames/document/test-profile-prevent-prune-ratchet-d098264a46a9)
