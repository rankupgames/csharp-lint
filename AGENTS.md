# rug-csharp-lint: agent context

Read this first. It records the state, decisions and evidence from the first build session (2026-10-12). The product proposal is in `README.md`, `docs/test-gardening.md` and `docs/competitors.md`. Edits to those three files must be additive: insert new text, do not rewrite or reorganize existing text.

## State

- `.git` exists with no commits. Miguel will make the first commit. Do not commit, push or publish unless he asks.
- Two scanners exist for the same rules. They must give byte-identical output.
  - `csharp/` RugScan: Roslyn `Microsoft.CodeAnalysis.CSharp` 5.9.0, net8.0, server GC. This is the reference for correctness.
  - `rust/` rug-scan: tree-sitter 0.27.0, tree-sitter-c-sharp pinned to git rev `8c0abe0b84a3681d3e6852ce2e2a1eecb4f731c5`, rayon. This is the fast scanner.
- `fixtures/cases/*.cs` with `fixtures/expected.txt` (80 lines) is the shared contract for both scanners.
- `bench/compare.sh` checks fixtures, parity, cache identity and timing.

## Rules implemented

| Rule | Meaning |
|---|---|
| RUG0013 | `if` nesting depth > 2. Lambdas, anonymous methods and local functions reset the depth. An `if` with an `else` does not add depth. |
| RUG1001 | Test method has no assertion. Test attributes: Fact, Theory, Test, TestCase, TestCaseSource, TestMethod, DataTestMethod. `[ExpectedException]` counts as an assertion. |
| RUG1003 | Test waits on a fixed delay: `Thread.Sleep(...)`, or `Task.Delay` with a numeric literal or `TimeSpan.FromX(literal)`. |

RUG1001 assertion detection (C# `IsAssertion` in `csharp/Program.cs`, Rust in `rust/src/traversal.rs`):

- An identifier token in the body ends with `Assert`, or starts with `Should`, `Verify` or `Assert`.
- Exact NSubstitute names: `Received`, `DidNotReceive`, `ReceivedWithAnyArgs`, `DidNotReceiveWithAnyArgs`.
- One-level helpers: the test calls `Helper()`, `Helper<T>()` or `this.Helper()` (also with `await` or an expression body), and a method with that name in the same type declaration asserts directly. Any overload counts.
- Not counted, by design: helpers two levels deep, helpers in other types, files, partial declarations or base classes. A nested type is a separate scope.

## Output format

`path(line,col): warning RULE: message`. Paths are relative to the current directory. Summary lines go to stderr. Exit 2 on errors.

## Rust scanner design

- `rust/src/main.rs`: CLI, file walk, prefilter `may_have_findings`, parse, hybrid mode, output.
- `rust/src/traversal.rs`: one cursor walk per file with `kind_id` and field ids. A scope stack holds method and reset scopes. RUG1001 is decided when the type declaration closes.
- `rust/src/cache.rs`: per-file cache.
  - Key is size, mtime (i128) and file identity (inode on Unix, creation time on Windows).
  - Racy-mtime rule: a file is only trusted if its mtime is older than the cache write time minus 1 s.
  - Atomic save. Save is skipped when nothing changed.
  - The build id includes the crate version, the grammar rev, and the mode (pure, or hybrid plus the RugScan path and metadata).
- CLI: `rug-scan [--cache FILE] [--roslyn RUGSCAN] <path>...`.
- Hybrid mode `--roslyn`: files whose tree has `has_error()` go in one batch to RugScan. The paths go NUL-separated on stdin with the argument `-`. If RugScan fails, the run fails (exit 2). It never returns partial results. The prefilter stays on in hybrid mode.
- RugScan stdin mode: strict UTF-8, input must end with NUL, no empty paths, else exit 2.

## Evidence (DEV-3 WSL, 8 cores, medians)

Corpora (shallow fetch at exact SHA):

| Repo | SHA |
|---|---|
| dotnet/roslyn | 98b902d22362d3fe1eb01b492328d605f1ceeb05 |
| bitwarden/server | 8730608ccf14daaabb1e4117f374adaeabefc712 |
| abpframework/abp | 365c1b49118348a3684882f728e8ba5fca45293e |
| dotnet/aspnetcore | 77e4202bed594e8c1063e697b289221e57858bd5 |

Parity after the RUG1001 helper fix:

- Hybrid against C#: 0/0 on all 4 repos.
- Pure Rust against C#: 34 only in C# and 1 only in Rust on roslyn, from files that tree-sitter cannot parse. 0/0 on the other 3 repos.
- Cache cold, warm and no-cache outputs are byte-identical.

Roslyn corpus (18,251 files), before the RUG1001 fix:

| Scanner | CPU s | Wall s | RSS MB |
|---|---|---|---|
| C# | 46.4 | 10.9 | 857 |
| Rust | 42.3 | 6.6 | 403 |
| Hybrid | 44.1 | 7.8 | 389 |
| Hybrid warm cache | 0.10 | 0.18 | 29 |

RUG1001 counts (fix 1 = NSubstitute names, fix 2 = same-type helpers):

| Repo | Before | Fix 1 | Fix 1+2 |
|---|---|---|---|
| roslyn | 28,658 | 28,658 | 23,986 |
| bitwarden | 1,388 | 139 | 118 |
| abp | 92 | 43 | 40 |
| aspnetcore | 1,635 | 1,635 | 1,209 |

Totals after both fixes, all rules: roslyn 26,278, bitwarden 196 (RUG0013 76, RUG1003 2), abp 170 (RUG0013 114, RUG1003 16), aspnetcore 2,125 (RUG0013 803, RUG1003 113).

What remains in RUG1001 (sample of 10 per repo):

- "Must not throw" tests with no assertion by design. This is the largest group.
- Helpers in base classes, other files or other partial declarations. These are most of the roslyn findings.
- Assertion names the rule does not know: `Browser.Equal`, `Browser.Exists`, `Browser.True`, `Browser.DoesNotExist` in aspnetcore; `EnsureSuccessStatusCode` in bitwarden.
- A small number of true missing assertions. Examples: bitwarden `ProviderServiceTests.cs:171`, abp `PostAppService_Tests.cs:101`.

## Decisions already made (do not reopen without new evidence)

- CPU: Rust CPU is about equal to Roslyn, because parsing takes most of the time. Rust wins on wall time, memory, startup and the cache. More CPU tuning is not worth it.
- Warm-run profile: walk + sort is about 110 ms, cache load about 26 ms, stat + lookup about 18 ms, output about 16 ms. mmap would save at most about 26 ms; not done. A rayon parallel sort was slower; removed.
- File list from `git ls-files` or the editor would remove the walk cost. Do it only if the tool runs on each keystroke.
- Pure-Rust gap on unparseable files: solved by hybrid mode, not by grammar work.
- LSP: the tool is a one-shot CLI. A daemon with in-memory trees and incremental reparse would be the LSP form. Another option is to ship the rules as Roslyn analyzers (IDE warnings and `#pragma` suppression come free, but no Rust speed). Choose the ship form before building suppression.

## Next work (approved direction, details open)

1. First commit. Miguel does `git init`/first commit himself.
2. Extra assertion names supplied by the user, for example `Browser.Equal` and `EnsureSuccessStatusCode`. Open: CLI flag or config file, exact match or prefix, and member-qualified names. This changes the public CLI or adds a config format, so confirm the format with Miguel first.
3. Per-test suppression comment, for example `// rug-ignore RUG1001`. Open: exact syntax and placement (line above the method, or attribute). Confirm with Miguel first.
4. Later, only if target codebases look like roslyn: cross-file and base-class helper lookup. This needs a project index, and the cache must then track links between files.

For each change: add fixture cases to `fixtures/cases` and lines to `fixtures/expected.txt`, keep C# and Rust byte-identical, then prove on the 4 corpora that hybrid parity is 0/0 and that other rules do not change. When a change should only remove findings, prove it with `comm` on sorted outputs.

## Build and verify

Never run cargo or dotnet on the Mac. Use the DEV-3 runners.

- `ssh dev-3-wsl`: WSL2 Ubuntu, 8 cores, `~/.cargo/bin/cargo`, dotnet 8. This is the main runner.
- `ssh dev-3`: Windows 10. cargo is in `C:\Users\dudet\.cargo\bin` and dotnet in Program Files. Use `powershell -NoProfile`.

Steps on dev-3-wsl:

1. Copy the source to a new dir `/home/dudet/rug-verify-<UTC timestamp>`. On the Mac use `COPYFILE_DISABLE=1 tar --no-xattrs --exclude=rust/target --exclude=csharp/bin --exclude=csharp/obj --exclude='._*' -czf - . | ssh dev-3-wsl "mkdir -p DIR && tar -xzf - -C DIR"`. AppleDouble `._*` files break the C# build (CS2015).
2. Rust: `cd rust && ~/.cargo/bin/cargo build --release`.
3. C#: `cd csharp && rm -rf bin obj && dotnet publish -c Release -r linux-x64 -p:PublishReadyToRun=true --self-contained false -o bin/Release/net8.0/linux-x64/publish`. Check that `"System.GC.Server": true` is in `RugScan.runtimeconfig.json`. The CS9057 warnings are harmless.
4. Corpus: `git init X; git -C X fetch --depth 1 https://github.com/<repo> <sha>; git -C X checkout FETCH_HEAD`.
5. Compare: `R=$PWD/csharp/bin/Release/net8.0/linux-x64/publish/RugScan; bash bench/compare.sh "$R" rust/target/release/rug-scan --runs 3 --roslyn "$R" <corpus>`.
6. Delete the verify dir by exact path when done.

## Constraints

- Dependencies: only versions published at least 7 days ago. No new dependencies without a current need.
- Minimum change. Delete code that a change makes unused. No backup files and no status notes in the repo.
- No AI or tool attribution in commits, docs or code.
