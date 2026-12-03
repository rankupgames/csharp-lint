# rug-csharp-lint

The native scanner reports five C# warnings about nested conditions, wrapped lists, and weak tests. The command-line and editor syntax scans run without .NET.

| Rule | Warning |
|---|---|
| RUG0013 | An `if` nests more than two levels deep. |
| RUG0015 | A final `if` can become a guard clause. |
| RUG0016 | A wrapped argument or parameter list fits on one line. |
| RUG1001 | A test has no recognized assertion. |
| RUG1003 | A test waits on a fixed delay. |

## Install

Each release has one archive and one checksum file per platform.

| Platform | Archive |
|---|---|
| Linux x64 (glibc) | `rug-scan-<version>-linux-x64.tar.gz` |
| Windows x64 | `rug-scan-<version>-win-x64.tar.gz` |

Get the archive and its checksum from [GitHub Releases](https://github.com/rankupgames/csharp-lint/releases). You can also build both files with the release script below.

```sh
set -eu
sha256sum -c rug-scan-1.0.0-linux-x64.tar.gz.sha256
tar -xzf rug-scan-1.0.0-linux-x64.tar.gz
export PATH="$PWD/rug-scan-1.0.0-linux-x64:$PATH"
rug-scan --version
```

```powershell
$archive = 'rug-scan-1.0.0-win-x64.tar.gz'
$expected = (Get-Content "$archive.sha256" -Raw).Trim() -split '\s+' | Select-Object -First 1
if ((Get-FileHash $archive -Algorithm SHA256).Hash -ne $expected) { throw "Checksum mismatch for $archive" }
tar -xzf $archive
if ($LASTEXITCODE -ne 0) { throw "Extraction failed for $archive" }
$installDir = Join-Path (Get-Location) 'rug-scan-1.0.0-win-x64'
$env:Path = "$installDir;$env:Path"
rug-scan --version
```

## Adopt in a repository

1. Pin the exact release build and its archive checksum in the consuming repository. Keep the archive in storage your CI already reads. Run the installation commands above in the lint job.
2. Start with warnings only. Add `rug-scan` to the existing CI job, from the repository root. Findings do not fail the job.
3. Clear the findings. Fix the code, add your assertion names to the configuration, or suppress a test with a reason.
4. Enforce. Change the CI command to `rug-scan --deny-warnings`.

To upgrade, change the pinned version and checksum together. To roll back, restore the previous version and checksum together.

```sh
rug-scan                          # scan the current directory
rug-scan src tests                # scan selected paths
rug-scan --cache .rugscan.cache   # reuse results for unchanged files
rug-scan --deny-warnings          # exit 1 when there are findings
```

Run from the project root. Output paths are relative to the current directory, and `.rugscan.json` is read from it. Directory scans skip `.git`, `bin`, `obj`, and symbolic links.

Findings go to stdout as `path(line,col): warning RULE: message`. The summary goes to stderr.

Use `rug-scan --format json` for JSON schema v1 or `rug-scan --format sarif` for SARIF 2.1.0.
Both formats write a single report to stdout, with findings in the same order as text output.
Reports include rule help, a source line, a 1-based UTF-16 position, and a fingerprint.
Structured reports fail if a finding's source path cannot be represented as Unicode.
The fingerprint uses the relative path, rule, message, trimmed source line, and occurrence among identical findings.
On Windows, structured reports use the resolved file spelling for source paths and Unity source filters, so path case aliases share the same fingerprint.
Unrelated line edits preserve a finding's fingerprint. Inserting or removing an identical finding can shift the occurrence numbers. Reports contain source text.

| Exit code | Meaning |
|---|---|
| 0 | The scan completed. |
| 1 | `--deny-warnings` is set and an active warning or error remains. |
| 2 | The scan failed. No partial findings are printed. |

Add the cache file to `.gitignore`. The scanner rechecks a file when its metadata or Unity defines change. Changes to the effective configuration or scanner cache version invalidate the cache.

## Project scan preview

Restore the selected project or solution with its .NET SDK before scanning. The preview runs the optional Roslyn rules with the evaluated compiler options and references. Use an archive built from the preview source or install `RugScan.Analyzers` in the selected projects.

```sh
rug-scan --project src/App/App.csproj --framework net10.0 --format json
rug-scan --solution App.slnx --configuration Release --platform "Any CPU" --format sarif
```

Project scans include all target frameworks unless you pass `--framework`. Solution scans accept `.sln` and `.slnx` and honor which projects participate in the selected solution configuration. Roslyn settings come from `.editorconfig` and the project. MSBuild can build project references. The scanner writes its own compiler outputs to temporary storage.

JSON v2 lists build contexts and links each finding to its context. SARIF 2.1 carries the same information. A context identifies the project, configuration, platform, and target framework. The fingerprint includes that context. With `--deny-warnings`, an active Roslyn warning or error returns exit code 1. Build and scan failures return exit code 2.
Project reports include evidence from source files passed to the compiler. If a mapped location names another document, the report preserves the location and leaves its evidence empty.

The semantic cache uses the per-user cache directory. Use `--no-cache` to bypass it, or `--clear-cache` to discard entries for the selected project or solution before scanning. Compilations with external analyzers or generators bypass the cache because those components can read inputs outside the build graph. The summary on stderr lists cache hits, misses, bypasses, MSBuild time, and Roslyn time.

## Configuration

To add assertion names for RUG1001, create `.rugscan.json` in the project root or pass `--config FILE`. `assertions` is the only key. An unknown key is an error.

```json
{
  "assertions": ["Browser.Equal", "EnsureSuccessStatusCode"]
}
```

Names match case exactly. A bare name matches the called method with any receiver. A dotted name matches the complete written receiver and method name. Generic method calls match by name.

## Suppression

For a test that passes by completing without throwing, put the comment directly above the test declaration, before its first attribute. The reason is mandatory. Only RUG1001 has a suppression.

```csharp
// rug-ignore RUG1001: Loading an empty configuration must succeed.
[Fact]
public void LoadsEmptyConfiguration() => LoadEmptyConfiguration();
```

Roslyn project scans also honor the project's [severity profiles and source policy](analyzers/README.md#severity-profiles). Use `--show-suppressed` to include suppressed findings and their available reasons. For syntax scans this flag reads source directly. Project scans retain Roslyn's suppression evidence in the semantic cache. Diagnostic output from the editor follows its own host's policy.

### Reviewed baselines

Run the scan with `--format json`, then copy each individually reviewed `fingerprint` and `ruleId` into a baseline file. SARIF reports carry the same fingerprint under `partialFingerprints.primaryLocationLineHash`.

```json
{
  "schemaVersion": 1,
  "fingerprintVersion": 1,
  "entries": [
    {
      "fingerprint": "e7a107350fbb428b:1",
      "ruleId": "RUG1001",
      "firstSeenVersion": "1.0.0",
      "reason": "Completion without throwing is the test contract.",
      "owner": "test maintainers",
      "expiresOn": "2027-06-30"
    }
  ]
}
```

```sh
rug-scan --baseline .rug-baseline.json --deny-warnings src tests
rug-scan --project tests/App.Tests.csproj --baseline .rug-baseline.json --show-suppressed --format sarif
```

Run from the same repository root for review and enforcement. A review applies to a unique fingerprint and rule with source evidence. A second occurrence of the same anchor makes both findings active. When multiple occurrences share an anchor, resolve the ambiguity before recording a review. Line moves preserve matches. File moves and changes to the rule, message, evidence, or build context require a fresh review. A finding with an identical anchor that replaces a removed finding can still match version 1.

The review reason and first-seen version are required. The owner and expiry are optional. A review expires at the start of `expiresOn` in UTC. An invalid file, duplicate entry, or unsupported version returns exit code 2. To migrate fingerprints, regenerate the report and review each match before creating a baseline with the new version. Keep the prior file in version history.

With a baseline, reports omit accepted findings by default. `--show-suppressed` includes them as accepted external suppressions with their review metadata. JSON and SARIF mark active results as `new` and accepted baseline results as `unchanged`. Source waivers stay separate. The gate applies to active warnings and errors. Baselines affect scanner reports and exit codes.

## Rule details

- RUG0013: lambdas, anonymous methods, and local functions start again at depth zero. An `if` that has an `else` does not add depth.
- RUG0015: checks a block-bodied `if` at the end of a function, including before a fallback return such as `return false;`.
- RUG0016: reports at the opening parenthesis when the joined line stays within 120 columns. Tabs count as four columns. Comments and directives between items keep the list multiline.
- RUG1001: test attributes are `Fact`, `Theory`, `Test`, `TestCase`, `TestCaseSource`, `TestMethod`, `DataTestMethod`, and `UnityTest`. The rule recognizes assertion-like identifiers, configured calls, and direct calls to asserting helpers in the same type declaration. `[ExpectedException]` also counts.
- RUG1003: `Thread.Sleep(...)`, or `Task.Delay` with a numeric literal or `TimeSpan.FromX(literal)`.

## Unity

From the Unity project root, set `RSP_DIR` to the directory of compiler response files from one fresh Editor or Player compile. Scan `Assets` to keep the results to project-owned code.

```sh
rug-scan --unity-rsp-dir "$RSP_DIR" --cache .rugscan.cache Assets
```

The scanner reads the C# file list and the defines of each assembly. Every supplied path must match at least one compiled C# file. Refresh the compile output after you add or move scripts, change assemblies or defines, or switch build targets.

## Editor

Configure the editor to launch `rug-scan --lsp` over stdio with the project root as the working directory. Add `--config FILE` or `--unity-rsp-dir DIR` as for the CLI.

The server publishes the same warnings for open C# files, including unsaved edits. It gives diagnostics only. Run it alongside the C# language server that gives compiler diagnostics, completion, and navigation. Restart it after you change the configuration or the compiler response files.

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

Both scanners produced the same 53,693 warnings over 42,755 files with each scanner cache mode. Diagnostics also matched for all 3,420 timed edits. The shared contract records 136 warnings in 24 fixture files.

Corpus revisions: dotnet/roslyn `98b902d2`, dotnet/aspnetcore `77e4202b`, abpframework/abp `365c1b49`, bitwarden/server `8730608c`.

## Build and verify

See the [verification guide](docs/verification.md) for the release, editor, project-scan, and consumer checks.

```sh
python3 scripts/release.py --bench --build-windows   # Linux: checks, corpus benchmarks, both archives
python scripts/release.py                            # Windows: checks and the Windows archive
python scripts/release.py --verify-archive dist/rug-scan-1.0.0-win-x64.tar.gz
```

The script builds the scanner, installs the archive in a temporary directory, and compares it with the Roslyn reference in `reference/roslyn`. The checks cover fixtures, malformed-source recovery, Unity, the cache, exit codes, and editor diagnostics. Archive verification also checks JSON and SARIF when the installed scanner advertises `--format`. The archives and checksum files go to `dist/`.

Requirements: Python 3.12 or later, Rust from `rust-toolchain.toml`, and a native C toolchain. Benchmarks also need Git, Bash, and GNU time. The script uses the .NET SDK in `global.json`, or downloads and checks that exact SDK in temporary storage.

To measure editor latency: `python3 bench/lsp.py /path/to/rug-scan fixtures/cases/Style.cs`.

### Roslyn analyzer preview

See the [optional analyzer package](analyzers/README.md) for rule coverage, settings, and local verification.

### Grammar

The scanner tries the pinned Tree-sitter C# grammar first. It retries parse errors with [local grammar changes](rust/grammar/upstream.patch) on revision `e3971fcb53bf5573a7e0d4ff6db46d2a77a4bf71`. These changes add C# 15 union declarations.

To regenerate the extended grammar:

1. Apply the patch to that revision.
2. Run `tree-sitter generate --abi 15` with Tree-sitter CLI 0.27.0.
3. Compress `src/parser.c` with zlib at level 9.
4. Replace `rust/grammar/parser.c.zlib` and `rust/grammar/scanner.c` together.
5. Run the release checks.

The first product proposal is in [docs/design-proposal.md](docs/design-proposal.md). It is historical and does not describe the released scanner.
