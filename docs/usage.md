# Usage

See [Rules](rules.md) for each diagnostic ID. Use a [build from this checkout](development.md#build-and-verify) for structured reports, reviewed baselines, or MSBuild project scans.

## Adopt in a repository

1. Pin the exact release build and its archive checksum in the consuming repository. Keep the archive in storage your CI already reads. Run the [installation commands](../README.md#install) in the lint job.
2. Start with warnings only. Add `rug-scan` to the existing CI job, from the repository root. Findings do not fail the job.
3. Clear the findings. Fix the code, add your assertion names to the configuration, or suppress a test with a reason.
4. Enforce. Change the CI command to `rug-scan --deny-warnings`.

To upgrade, change the pinned version and checksum together. To roll back, restore the previous version and checksum together.

## Command line

```sh
rug-scan                          # scan the current directory
rug-scan src tests                # scan selected paths
rug-scan --cache .rugscan.cache   # reuse results for unchanged files
rug-scan --deny-warnings          # exit 1 when there are findings
```

Run from the project root. Output paths are relative to the current directory, and `.rugscan.json` is read from it. Directory scans skip `.git`, `bin`, `obj`, and symbolic links. Run `rug-scan --help` for all options.

Add the cache file to `.gitignore`. The scanner rechecks a file when its metadata or Unity defines change. Changes to the effective configuration or scanner cache version invalidate the cache.

## Output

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

## Project scan preview

Restore the selected project or solution with its .NET SDK before scanning. The preview runs the optional [Roslyn rules](rules.md#roslyn-package-rules) with the evaluated compiler options and references. Use an archive built from the preview source or install `RugScan.Analyzers` in the selected projects.

```sh
rug-scan --project src/App/App.csproj --framework net10.0 --format json
rug-scan --solution App.slnx --configuration Release --platform "Any CPU" --format sarif
```

Project scans include all target frameworks unless you pass `--framework`. Solution scans accept `.sln` and `.slnx` and honor which projects participate in the selected solution configuration. Roslyn settings come from `.editorconfig` and the project. MSBuild can build project references. The scanner writes its own compiler outputs to temporary storage. Project scans report only the Roslyn package IDs.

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

Roslyn project scans also honor the project's [severity profiles and source policy](../analyzers/README.md#severity-profiles). Use `--show-suppressed` to include suppressed findings and their available reasons. For syntax scans this flag reads source directly. Project scans retain Roslyn's suppression evidence in the semantic cache. Diagnostic output from the editor follows its own host's policy.

## Reviewed baselines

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

## Unity

From the Unity project root, set `RSP_DIR` to the directory of compiler response files from one fresh Editor or Player compile. Scan `Assets` to keep the results to project-owned code.

```sh
rug-scan --unity-rsp-dir "$RSP_DIR" --cache .rugscan.cache Assets
```

The scanner reads the C# file list and the defines of each assembly. Every supplied path must match at least one compiled C# file. Refresh the compile output after you add or move scripts, change assemblies or defines, or switch build targets.

## Editor

Configure the editor to launch `rug-scan --lsp` over stdio with the project root as the working directory. Add `--config FILE` or `--unity-rsp-dir DIR` as for the CLI.

The server publishes the same warnings for open C# files, including unsaved edits. It gives diagnostics only. Run it alongside the C# language server that gives compiler diagnostics, completion, and navigation. Restart it after you change the configuration or the compiler response files.
