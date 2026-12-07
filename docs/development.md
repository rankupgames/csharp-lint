# Development

## Build and verify

See the [verification guide](verification.md) for the release, editor, project-scan, and consumer checks.

```sh
python3 scripts/release.py --bench --build-windows   # Linux: checks, corpus benchmarks, both archives
python scripts/release.py                            # Windows: checks and the Windows archive
python scripts/release.py --verify-archive dist/rug-scan-1.1.0-win-x64.tar.gz
```

The script builds the scanner, installs the archive in a temporary directory, and compares it with the Roslyn reference in `reference/roslyn`. The checks cover fixtures, malformed-source recovery, Unity, the cache, exit codes, and editor diagnostics. Archive verification also checks JSON and SARIF when the installed scanner advertises `--format`. The archives and checksum files go to `dist/`.

Requirements: Python 3.12 or later, Rust from `rust-toolchain.toml`, and a native C toolchain. Benchmarks also need Git, Bash, and GNU time. The script uses the .NET SDK in `global.json`, or downloads and checks that exact SDK in temporary storage.

To measure editor latency: `python3 bench/lsp.py /path/to/rug-scan fixtures/cases/Style.cs`.

For the Roslyn package, see the [analyzer README](../analyzers/README.md).

## Benchmarks

Measured on 2026-11-28 on DEV-3 (WSL), version 1.0.0-rc.1.

Median wall time in seconds, three runs per corpus:

| Corpus | Files | Roslyn reference | Native, no cache | Native, cold cache | Native, warm cache |
|---|---:|---:|---:|---:|---:|
| dotnet/roslyn | 18,251 | 17.02 | 7.17 | 8.15 | 0.15 |
| dotnet/aspnetcore | 10,688 | 3.76 | 3.29 | 3.04 | 0.08 |
| abpframework/abp | 8,092 | 1.20 | 0.82 | 0.80 | 0.09 |
| bitwarden/server | 5,724 | 5.66 | 1.87 | 1.58 | 0.05 |

Editor latency from edit to diagnostics, 95th percentile in milliseconds:

| Edit | Native before optimization | Native after optimization | Roslyn reference |
|---|---|---|---|
| Clean | 2.97 | 2.74 | 8.80 |
| Malformed | 29.75 | 23.48 | 8.68 |

- Sample: 12 files of 8 KB to 52 KB, three from each corpus, in six runs. 1,404 clean edits and 2,016 malformed edits.
- Clean edit: one comment line added or removed as an incremental range change. Malformed edit: a full-document change that truncates the file or deletes one punctuation character.
- Native timings use LSP stdio from `didChange` to `publishDiagnostics`. The warm Roslyn reference receives source buffers over JSON lines.
- Load: one edit at a time. The order of the three processes rotates for each edit.

Both scanners produced the same 53,693 warnings over 42,755 files with each scanner cache mode. Diagnostics also matched for all 3,420 timed edits. The fixture contract at that revision recorded 136 warnings in 24 files.

Corpus revisions: dotnet/roslyn `98b902d2`, dotnet/aspnetcore `77e4202b`, abpframework/abp `365c1b49`, bitwarden/server `8730608c`.

## Grammar

The scanner tries the pinned Tree-sitter C# grammar first. It retries parse errors with [local grammar changes](../rust/grammar/upstream.patch) on revision `e3971fcb53bf5573a7e0d4ff6db46d2a77a4bf71`. These changes add C# 15 union declarations.

To regenerate the extended grammar:

1. Apply the patch to that revision.
2. Run `tree-sitter generate --abi 15` with Tree-sitter CLI 0.27.0.
3. Compress `src/parser.c` with zlib at level 9.
4. Replace `rust/grammar/parser.c.zlib` and `rust/grammar/scanner.c` together.
5. Run the release checks.

## History

The [original design proposal](https://github.com/rankupgames/csharp-lint/blob/v1.1.0/docs/design-proposal.md) lives in the v1.1.0 source tree.
