# RugScan.Analyzers prototype

Build with the SDK in [global.json](../global.json) and C# 14. The package places its .NET Standard 2.0 analyzer and code-fix assemblies under the NuGet C# analyzer directory. Consumer compilers must provide Roslyn 4.9 or later. The package runs with .NET SDK 8.0.201.

Restore the preview package from a configured NuGet source. Set `PrivateAssets="all"` to keep the analyzers scoped to the project that installs the package.

```xml
<ItemGroup>
  <PackageReference Include="RugScan.Analyzers" Version="[0.1.0-preview.1]" PrivateAssets="all" />
</ItemGroup>
```

RUG0001 reports a reference cast through object and back to the same reference type. It covers a direct expression and an immediately preceding local declaration followed by a return or a single initializer.

RUG0001 is enabled when the package is installed. Enable additional rules with the Roslyn settings for your source files. For example, set `dotnet_diagnostic.RUG0005.severity = warning` in an `.editorconfig` section for domain sources.

| Rule | Reports |
| --- | --- |
| RUG0002 | A direct cast through object between unrelated reference classes |
| RUG0003 | Dynamic in public or internal signatures, including delegates |
| RUG0004 | A method that declares object and returns values of one known type |
| RUG0005 | Generic string-to-object maps in public or internal member and delegate contracts |
| RUG0006 | A null-forgiving operator where Roslyn flow analysis finds a possibly null value |
| RUG0007 | A direct reflection read or parameterless invocation on an owned type, including a newly created typed delegate to an owned method |
| RUG0008 | A bare or Exception catch that returns true as its only action |
| RUG0009 | A bare statement that discards a Task or ValueTask, including null-conditional calls |
| RUG0010 | A broad catch that returns null, default, or an empty array when a call fails and the try block returns its result directly or through an immediately returned local |
| RUG0011 | A public method with a run of primitive or weak parameters that could use a named request type |
| RUG0012 | A suppression attribute or an active pragma for a package rule with missing or blank reason evidence |
| RUG0014 | Three or more operands joined by `&&` or `||` in an `if` condition |
| RUG1009 | An xUnit equality assertion that uses one captured scalar result as both operands |

RUG0006 recognizes a `Type.IsArray` guard before `GetElementType()!` when the checked variable cannot change before the lookup, including within a returned expression. Review suppressions where a caller contract or a relationship between locals guarantees a non-null value that Roslyn's flow analysis cannot infer.

RUG0003 and RUG0005 include managed operator and conversion signatures. The owned API rules exclude generated code, extern declarations, unmanaged delegates, COM imports, overrides, and interface implementations. RUG0005 accepts named non-generic map types as explicit contracts and recognizes System.Text.Json `[JsonExtensionData]` and Blazor `[Parameter(CaptureUnmatchedValues = true)]`. Use per-file `.editorconfig` sections for other intentional runtime contracts, such as argument maps from method proxies and adapters for open extension properties.

RUG0011 is an opt-in suggestion. It reports four or more consecutive by-value primitive, `object`, `dynamic`, or weak-map inputs by default. Set `dotnet_code_quality.RUG0011.max_weak_parameters` to a positive integer in the relevant `.editorconfig` section to change that limit. Missing or invalid settings use the default limit of three. Typed inputs, `ref` and `out` parameters, and `params` arrays separate runs. The rule excludes constructors, unmanaged entry points, and xUnit tests. General-purpose validation helpers can use a file override when the value, parameter name, and bounds are deliberate parts of the signature.

RUG0009 covers discarded null-conditional calls and synchronous call patterns that CS4014 leaves unreported. It recognizes framework task types, including ValueTask from `System.Threading.Tasks.Extensions` on .NET Standard. Returning, awaiting, passing, or explicitly discarding a task shows how the caller handles it. Its code fix awaits a null-conditional call at the start of an existing async body when the called method proves that it returns a successfully completed Task or ValueTask from the core library.

On C# 8 or later, the RUG0014 code fix can extract a compound condition to a static local predicate. It keeps short-circuit evaluation inside the predicate and verifies that compiler warnings and errors stay the same.

The code fixes preserve source text captured by `CallerArgumentExpression`.

At a reflection or runtime boundary, record why typed access is unavailable in the suppression justification. A narrow exception catch, a rethrow, or translation into a distinguishable failure result can preserve an expected failure. The catch rules report the preview cases in the table when the catch immediately returns without preserving or reporting the failure.
The catch rules treat a filter that the compiler folds to `true` as a broad catch.

For an explicit `#pragma warning disable` of a package rule, give a nonblank reason on the directive or immediately before it. For `SuppressMessage` or `UnconditionalSuppressMessage`, use a nonblank `Justification` and scope the attribute to the affected member. Enable RUG0012 to detect missing reasons. Match a pragma with `#pragma warning restore` after the affected code. The compiler owns pragma and attribute suppression. Its SARIF evidence is available in `rug-scan --show-suppressed`, with justification text when Roslyn supplies it.

Run the local package and MSBuild consumer test from the repository root.

    python3 -B bench/analyzers.py

The test builds the package from the lock files, installs it from a temporary local feed, and checks the diagnostic locations. It also loads the packaged code fixes in a Roslyn workspace and compiles and runs the examples. The code fixes cover redundant casts in a value return or typed initializer, automatic property reads on `this`, and direct calls on `this` to a parameterless method that returns a constant. The reflection fixes require the rewritten member to preserve compiler warnings and errors. Verify live diagnostics and quick fixes in VS Code with the Microsoft C# extension.

For a Windows design-time check, run Visual Studio's `CompileDesignTime` MSBuild target. Set `DesignTimeBuild`, `BuildingInsideVisualStudio`, `SkipCompilerExecution`, and `ProvideCommandLineArgs` to `true`. Capture `@(_CompilerCommandLineArgs)` with `WriteLinesToFile` and replay the arguments with Visual Studio's compiler. MSBuild's JSON export can treat compiler switches as file paths.

Use a 50 ms analyzer execution budget per clean build of the Roslyn reference and the test consumer. Build with `--no-incremental -p:ReportAnalyzer=true -v:diag` and read the `RugScan.Analyzers` assembly time. Add `--disable-build-servers` to measure a fresh compiler process. For repeat builds, confirm the same compiler server processes each compilation. Have the C# Lint project lead review precision samples before enabling a preview rule by default.

When measuring the `audit` profile, also pass `-p:ErrorLog=audit.sarif%2Cversion=2.1`. Check that the SARIF report includes the expected suggestion-level diagnostics before recording the timing.

### Severity profiles

To try a [severity profile](profiles/), copy one of the files into the consuming project as `RugScan.Profile.globalconfig` and add it to the project.

```xml
<ItemGroup>
  <GlobalAnalyzerConfigFiles Include="RugScan.Profile.globalconfig" />
</ItemGroup>
```

| Profile | Managed rules |
| --- | --- |
| `recommended` | RUG0002, RUG0003, and RUG0008 are errors. RUG0001, RUG0005, RUG0007, RUG0009, and RUG0012 are warnings. |
| `strict` | The recommended set uses error severity. |
| `audit` | Every packaged rule is a suggestion. Selecting this profile opts in to preview rules. |
| `legacy` | RUG0001 is a warning. Remaining package rules are disabled. |

Add one profile to each project that uses it. A per-file `.editorconfig` can override it. A project-wide global config can opt in to specific rules at a higher `global_level` than the profile's level 10. The native path scanner reads `.rugscan.json` for assertion names. The MSBuild scanner uses the evaluated project's Roslyn policy.

Set an assembly boundary in its project configuration. For an adapter or a namespace in a dedicated directory, use a path-specific `.editorconfig` section. For one member in a mixed file, use a reasoned source suppression. Package rules skip generated code by default. To audit a generated file on disk, explicitly set `generated_code = false` for its path. Generator-produced declarations remain available to semantic analysis.

Use [reviewed baselines](../README.md#reviewed-baselines) to gate only new scanner warnings and errors. The RUG1009 pilot ledger below adds a requirement to prove the rule ran across its xUnit project before comparing reviews.

### Test-gardening pilot

To opt in, create `RugScan.Tests.globalconfig` in the xUnit project.

```ini
is_global = true
global_level = 20
dotnet_diagnostic.RUG1009.severity = warning
```

Add the file to that project's MSBuild items so the rule applies across the compilation.

```xml
<ItemGroup>
  <GlobalAnalyzerConfigFiles Include="RugScan.Tests.globalconfig" />
</ItemGroup>
```

The first framework pilot applies RUG1009 to the `Uplink.Core.Tests` xUnit project. It checks whether both sides of an equality assertion come from the same captured result, including a result captured with `await`. An assertion that compares one result with itself can pass for any value. Keep the existing xUnit analyzers for framework checks. The native scanner provides RUG1001 and RUG1003 across test frameworks.

Set the test project's MSBuild `ErrorLog` property to `oracle.sarif,version=2.1` and run `dotnet build --no-incremental` for that project. The report and reviewed ledger each need one successful compiler invocation with RUG1009 enabled. From the lint checkout, run `python3 -B bench/gardening.py REPORT --root CHECKOUT --baseline REVIEWED` with the path to the generated report, the consumer checkout, and the reviewed ledger.

Omit `--baseline` for the first review. The command writes a SARIF ledger to stdout and keeps the source suppression evidence that Roslyn emits. For each decision to retain a finding, add a separate `external` suppression with status `accepted` and a nonblank `justification` to the reviewed ledger. A review carries forward only when its fingerprint is unique in both ledgers. The check exits 1 for new or ambiguous findings in the current report and 2 for invalid input, including a disabled rule or an ambiguous baseline review.

The v2 fingerprint includes the resolved origin declaration, assembly identity, and bound symbol. Unrelated line moves preserve a review. Changed bindings need a new review even when the assertion text stays the same. An unresolved origin stays new and cannot be accepted in the ledger. To migrate a v1 ledger, rebuild with the updated analyzer, generate a fresh ledger without `--baseline`, and review each finding before adding approvals. Keep the v1 ledger in version history.

#### Pilot review scope

| Proposal | Pilot decision |
| --- | --- |
| RUG1002 | Use [xUnit1004](https://xunit.net/xunit.analyzers/rules/xUnit1004) to surface skipped tests. Review the skip reason when deciding what to keep. |
| RUG1004 | Use [xUnit2002](https://xunit.net/xunit.analyzers/rules/xUnit2002) for null assertions on value types. Review whether an assertion on a reference value protects a real contract. |
| RUG1005 | Review whether the subject transforms the mock's value before treating the assertion as redundant. |
| RUG1006 | Fold repeated assertion bodies after review. Preserve each distinct input as a separate theory case. |
| RUG1007 and RUG1010 | Check production references, public contracts, and entry points before removing a seam or unused member. |
| RUG1008 | Review reflection against the boundary the test protects. RUG0007 covers typed alternatives for a subset of reflection calls. |
| RUG1009 | Run the opt-in analyzer and ratchet new findings with the reviewed SARIF ledger. |

The pilot uses MSBuild and the ledger command as its check. Add a local agent hook only if pilot use shows a gap in that check. A fold passes when every selected case passes and the covered production lines and branch outcomes match the baseline. Keep reviewed ledgers in version history. Record the source revision, retained inputs, test results, and coverage comparison before cleaning up the isolated workspace. [Verification guide](../docs/verification.md)
