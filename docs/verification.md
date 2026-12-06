# C# Lint verification

```mermaid
flowchart TD
    A[Build and checksum archive] --> B[Install rug-scan]
    B --> C[Syntax scan]
    B --> D[MSBuild scan]
    B --> E[Language server]
    C --> F[Roslyn parity and Unity inputs]
    C --> G[Uplink Core, Uplink Rapture, DarkRift]
    C --> H[JSON, SARIF, and CI reports]
    D --> I[Project and solution contexts]
    D --> J[Semantic cache and generated code]
    D --> H
    H --> R[Reviewed baseline and new findings gate]
    E --> K[Unsaved buffers and versioned edits]
    L[Install Roslyn package] --> M[Diagnostic rules and severity profiles]
    L --> N[Code fixes and IDE check]
    M --> O[xUnit test review and proof]
    M --> S[Consumer precision review]
    M --> T[Analyzer execution budget]
    O --> P[Isolated .NET run]
    P --> Q[Validated TRX and process cleanup]
```

## Release and analyzer checks

| Check | Evidence |
| --- | --- |
| Archive | Verify the SHA-256 checksum, platform, file layout, and installed command. |
| Syntax | Match all five native rules against the Roslyn reference. Compare default, configured, suppressed, cold, warm, and uncached findings where applicable. |
| Unity | Verify `.rsp` source selection, assembly defines, and selective cache invalidation. |
| Editor diagnostics | Compare CLI and stdio LSP findings. Exercise unsaved documents, edit versions, UTF-16 positions, malformed buffers, and Unity defines. |
| Structured output | Compare text, JSON, and SARIF. Check ordering across worker counts, mapped source positions, compiler-source evidence, and fingerprints after unrelated line edits. Validate staged SARIF against the OASIS schema. Download both reports from the Uplink Core Jenkins check and compare finding counts by rule. |
| Baseline and suppressions | Accept one reviewed occurrence after a line move. Reject a new identical occurrence, changed build context, expired review, and malformed baseline. Verify source and baseline evidence in reports. |
| MSBuild | Scan `.csproj`, `.sln`, and `.slnx` selections. Verify configuration, platform, target framework, JSON v2, and SARIF build contexts. |
| Semantic cache | Compare cold, warm, and uncached results. Exercise source changes, target-specific options, referenced internal declarations, generated code, and selection-scoped clearing. Record repeated scan times and managed allocations from the MSBuild and compiler processes. |
| Roslyn package | Install from a local feed and check diagnostic locations, per-file severity, the four profiles, and the opt-in xUnit rule. |
| Analyzer execution budget | Use Roslyn's `ReportAnalyzer` output to compare the package assembly time with the 50 ms budget on clean reference and test consumer builds. Measure the default package and the opt-in audit profile separately. |
| Consumer precision | Run the opt-in `audit` profile against isolated Uplink Core, Uplink Rapture, and DarkRift projects. Include production and test projects. Label actionable findings, deliberate test inputs, and runtime contracts before changing default severity. |
| Code fixes | Compile and run before and after each packaged fix. In VS Code with the Microsoft C# extension, match live diagnostic IDs and locations against MSBuild, apply the quick fixes, and check that unsafe cases offer no fix. |
| Test gardening | Review findings with a stable ledger. Preserve reviews across line moves. Catch changed bindings and reject v1 review carryover, unresolved-origin approvals, and malformed input. Verify a proposed cleanup with isolated tests and coverage. |

Run the installed release checks with `python3 scripts/release.py`. Run the packaged analyzer checks with `python3 -B bench/analyzers.py`. The release checks include `bench/projects.py` and `bench/reports.py`. [Release verification](../scripts/release.py) · [Analyzer verification](../analyzers/README.md)

## Consumer lint checks

| Checkout | Syntax scan | MSBuild scan |
| --- | --- | --- |
| `uplink-core` | `Uplink.Core` and `Uplink.Core.Tests` | `Uplink.Core.Tests.csproj` |
| `uplink-rapture` | Uplink Master Service and Match Runtime hosts and their tests | Managed Uplink SDK |
| `DarkRift` | DarkRift shared, client, server, and contract-test projects | `DarkRift.ContractTests.csproj` in core-only mode |

Run the consumer checks on DEV-3 WSL. Pass the installed Linux scanner, the built Roslyn reference, and the parent of the three checkouts.

```sh
python3 -B bench/consumers.py /path/to/rug-scan /path/to/RugScan /mnt/g/GithubProjects
```

The command prints each local `origin/main` revision and copies its selected committed files into a temporary directory. It checks byte-for-byte syntax parity in cold, warm, and uncached scans, plus stable JSON and SARIF output with different worker counts. The checks treat findings as warnings. Uplink Core's existing CI lane runs the pinned stable scanner and stores its reports in that repository. [Consumer runner](../bench/consumers.py)

Add `--dotnet /path/to/dotnet` to scan the MSBuild projects with the SDK pinned by C# Lint. The runner builds DarkRift packages into a temporary feed for Uplink Core. It compares build contexts and findings across cold, repeat, and uncached scans. Application test execution belongs to each consumer's own test lane.

## Isolated .NET test proof

Run the local runner on DEV-3 WSL with the selected repository's SDK. Give it the commit, one test project, and the full name of each xUnit case. Use a local package feed if the project needs packages that are unavailable from its configured sources.

```sh
python3 -B bench/test_proof.py /path/to/uplink-core \
  --revision "$commit" --project Uplink.Core.Tests/Uplink.Core.Tests.csproj \
  --case "$fully_qualified_test" --local-feed "$local_feed" > proof.trx
```

The runner writes validated TRX to stdout after every selected case passes and the owned process group exits. It sends build logs to stderr. Exit 1 indicates a runner failure. Exit 2 indicates invalid input, missing or invalid evidence, or a cleanup failure. Cancellation returns 130 for SIGINT and 143 for SIGTERM.

Run `python3 -B bench/test_proof_check.py` to verify rejection, child process cleanup, and isolation across concurrent runs. [Isolated test runner](../bench/test_proof.py)
