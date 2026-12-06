# rug-csharp-lint design proposal

This historical proposal records the initial rule catalog, connectors, and architecture. The [README](../README.md) lists the implemented rules and options.

The C# Lint project in Linear holds the related research. [Competitors and reuse](https://linear.app/rankupgames/document/competitors-and-reuse-129428d0304e) · [Test gardening](https://linear.app/rankupgames/document/test-profile-prevent-prune-ratchet-d098264a46a9)

## Summary

rug-csharp-lint is a high-precision static analysis system for C# code. It detects code that compiles but hides weak evidence, escapes the type system, or makes future changes harder to verify.

The product has three forms that use one rule engine:

- Roslyn analyzers for builds and IDE feedback.
- Roslyn code fixes for changes that are safe and clear.
- A standalone .NET tool for repository scans, CI, and SARIF output.

The first goal is universal C# support. The core rules must apply to services, libraries, desktop applications, command-line tools, and other normal .NET projects. Framework-specific policy stays in optional profiles. A Unity profile can come later.

## Reference and position

The direct TypeScript reference is [dmmulroy/anti-slop](https://github.com/dmmulroy/anti-slop). Its useful idea is to reject low-evidence code patterns that make types less precise or hide unsafe operations. Examples include chained assertions, known values widened to weak types, `unknown` in owned contracts, unsafe dictionaries, reflection, and assertions without a safety explanation.

Cloudflare is a different reference point. Its TypeScript work shows the value of strict compiler settings, Oxlint policy, and a separate type-checking gate at scale. Cloudflare did not create the direct anti-slop project that this brief adapts. rug-csharp-lint uses Roslyn because Roslyn gives C# syntax, symbols, control flow, nullability, and compiler diagnostics in one platform.

This project will not copy TypeScript syntax into C#. It will translate the rule philosophy into C# patterns that have the same risk.

## Problem

Modern C# code can pass the compiler and still be difficult to trust. Common examples are:

- A value becomes `object` or `dynamic` before a cast restores the expected type.
- Reflection bypasses a normal typed API.
- A broad catch block converts an unknown failure into a false success.
- Null-forgiving operators hide missing proof.
- Dictionaries replace a stable domain type.
- Public methods use weak types even when the application owns both sides of the contract.
- Suppressions state that a warning is harmless but give no reason or evidence.
- Generated changes add wrappers, conversions, or branches that do not improve behavior.

These patterns create extra search and review work. A reviewer must reconstruct facts that the type system no longer carries. An agent must inspect more files and call more tools before it can make a safe change.

Existing C# analyzers cover style, correctness, security, or one framework. This project focuses on evidence quality: does the code preserve what is known, and does an escape have a clear boundary and reason?

## Thesis

Code is easier to maintain and scan when it preserves evidence.

A rule should report a diagnostic when all of these statements are true:

1. The code discards useful compile-time facts or bypasses a normal typed operation.
2. A clearer typed form exists in normal C#.
3. The analyzer can identify the pattern with high confidence.
4. The diagnostic can explain the risk and the expected repair.

This is not a style linter. It is a guard against type escapes and low-evidence code.

## Target users

- Teams that review a large amount of generated or agent-written C#.
- Maintainers of libraries with stable public contracts.
- Backend teams that use nullable reference types and dependency injection.
- Organizations that need one policy across many .NET repositories.
- IDE users who want immediate feedback and safe code fixes.
- CI and security teams that need SARIF for code scanning systems.

## Rule philosophy

The default profile favors precision over finding count.

- Report only patterns with a strong semantic signal.
- Use Roslyn symbols and operations when syntax alone is not enough.
- Treat application boundaries differently from owned code.
- Permit reflection, weak values, and suppression when a real boundary requires them.
- Ask for evidence at an escape point instead of banning every escape.
- Provide a code fix only when the change preserves behavior.
- Keep framework rules out of the universal core.
- Do not report a diagnostic only because code is long, unfamiliar, or generated.

Every rule must define:

- The exact unsafe or low-evidence pattern.
- Cases that must not report.
- The minimum language and framework assumptions.
- Whether a safe automatic fix exists.
- How a developer can provide explicit evidence.
- Expected performance cost.

## Initial rule catalog

Rule IDs use the temporary prefix `RUG`. Names and IDs are open for revision before release.

### RUG0001: Do not widen and then cast

Report when a known value is widened to `object` or another weak type and then cast back without a real boundary.

```csharp
// Report
object value = customer;
var restored = (Customer)value;

// Prefer
Customer value = customer;
var restored = value;
```

This is the C# form of known-value widening and widen-then-assert behavior.

### RUG0002: Do not use chained casts to force a type

Report suspicious cast chains that use a broad intermediate type to avoid a direct type relationship.

```csharp
// Report
var request = (PaymentRequest)(object)input;
```

Do not report normal numeric conversions, explicit user-defined conversions, or casts required by a documented interop boundary.

### RUG0003: Restrict `dynamic` in owned contracts

Report `dynamic` in public or internal APIs when the source and consumer are both owned C# code.

```csharp
// Report
public dynamic LoadCustomer(string id) => repository.Load(id);

// Prefer
public Customer LoadCustomer(string id) => repository.Load(id);
```

Allow configured boundary namespaces for COM, scripting, serializers, and other dynamic systems.

### RUG0004: Do not use `object` as an owned return contract

Report methods that return `object` when all return paths have one stable type or a small closed set that can use a named contract.

```csharp
// Report
public object GetState() => new OrderState(Id, Status);

// Prefer
public OrderState GetState() => new(Id, Status);
```

The first version should limit this rule to high-confidence cases. It must not guess a common type across unrelated return values.

### RUG0005: Do not use string-object dictionaries as domain models

Report owned API parameters, returns, and fields that use `Dictionary<string, object?>` or equivalent weak maps as stable domain data.

```csharp
// Report
public Task SaveAsync(Dictionary<string, object?> order);

// Prefer
public Task SaveAsync(Order order);
```

Allow serialization bags, telemetry attributes, protocol adapters, and other configured boundaries.

### RUG0006: Require evidence for the null-forgiving operator

Report `!` when local flow, a recognized guard, or a documented boundary does not supply clear evidence that the value is not null.

```csharp
// Report
return cache.Find(id)!.Name;

// Prefer
var customer = cache.Find(id)
    ?? throw new CustomerNotFoundException(id);
return customer.Name;
```

This rule must use nullable flow state. A syntax-only version would create too much noise.

### RUG0007: Require evidence for reflection

Report reflection that reads or invokes owned members when a typed operation is available. Reflection at a valid boundary needs a short reason or an approved wrapper.

```csharp
// Report
var value = typeof(Customer).GetProperty("Email")!.GetValue(customer);

// Prefer
var value = customer.Email;
```

Initial coverage includes `Type.GetProperty`, `Type.GetMethod`, `PropertyInfo.GetValue`, `MethodInfo.Invoke`, and `Delegate.DynamicInvoke`. The rule must not reject normal framework discovery, serializers, dependency injection infrastructure, or test frameworks without proof.

### RUG0008: Do not catch every failure and return success

Report catch blocks that catch `Exception` or use a bare catch and then return a success-like value without rethrowing, logging, or preserving the failure.

```csharp
// Report
try
{
    await SendAsync(message);
    return true;
}
catch
{
    return true;
}
```

This rule targets hidden failure, not normal exception translation.

### RUG0009: Do not discard `Task` results without intent

Report unobserved tasks unless the code uses an approved fire-and-forget helper that records failure behavior.

```csharp
// Report
SendAuditAsync(entry);

// Prefer
await SendAuditAsync(entry);
```

The analyzer should coordinate with compiler diagnostics and common framework analyzers to avoid duplicate reports.

### RUG0010: Do not use default values as error recovery without evidence

Report broad error handling that converts a failed parse, lookup, or external call into `default`, `null`, an empty collection, or a new empty object when the caller cannot distinguish failure from valid empty data.

```csharp
// Report
try
{
    return ParseInvoice(json);
}
catch (Exception)
{
    return new Invoice();
}
```

This rule needs data-flow limits and a narrow first release. It must not report explicit `Try...` APIs or documented fallback policy.

### RUG0011: Use named request types for complex public parameters

Report public methods with a configurable number of related primitive or weak parameters when a named request type would preserve meaning.

```csharp
// Report
public Task CreateUser(string name, string email, string role, bool enabled);

// Prefer
public Task CreateUser(CreateUserRequest request);
```

This rule is advisory by default because API design needs context.

### RUG0012: Suppressions must contain a reason

Report analyzer suppressions for this package that do not include a meaningful reason.

```csharp
// Report: no evidence
#pragma warning disable RUG0007

// Accepted form; exact syntax is an open decision
#pragma warning disable RUG0007 // boundary: serializer contract requires reflection
```

The tool should also inspect `.editorconfig`, `GlobalSuppressions.cs`, and `SuppressMessage` use where Roslyn exposes enough information.

### RUG0013: Return early instead of nesting `if` statements

Report an `if` statement that is nested more than `rug.max_if_depth` levels (default 2) inside other `if` statements of the same member. Also report an `if` without `else` that is the last statement of a method or loop body and holds the rest of the work. Each level hides one decision inside another. An early return states each precondition at the top.

```csharp
// Report
if (order is not null)
{
    if (order.IsPaid)
    {
        if (!order.IsShipped)
            Ship(order);
    }
}

// Prefer (with RUG0014)
if (!CanShip(order))
    return;
Ship(order);
```

An `else if` chain counts as one level. Do not report a nested `if` whose outer `if` has an `else` branch. A code fix inverts the condition and returns early (or uses `continue` in a loop) when the `if` is the last statement. This change preserves behavior.

### RUG0014: Name compound decisions

Report a condition that joins more than `rug.max_condition_terms` operands (default 2) with `&&` or `||`. Also report the same condition in two or more members. Move the decision into a named `static` member that returns `bool`, or that returns the result type with a `switch` expression. A named decision is one test boundary, so it replaces path tests through each branch.

```csharp
// Report
if (order is not null && order.IsPaid && !order.IsShipped)

// Prefer
protected static bool CanShip(Order? order) => order is { IsPaid: true, IsShipped: false };

static Discount DiscountFor(Customer c) => c switch
{
    { IsEmployee: true } => Discount.Staff,
    { Orders: > 10 }     => Discount.Loyal,
    _                    => Discount.None,
};
```

Do not report the body of a member that contains only the condition, because that member is the named decision. A code fix extracts the condition to a `static` predicate only when every operand is a local, parameter, constant, or property read.

## Severity profiles

The [Roslyn profile examples](../analyzers/profiles/) use an explicitly selected `.globalconfig` with `global_level = 10`. A project can override severity per path with `.editorconfig`. The standalone `.rugscan.json` configures assertion recognition for the native scanner.

| Profile | Severity |
| --- | --- |
| `recommended` | Errors for RUG0002, RUG0003, and RUG0008. Warnings for RUG0001, RUG0005, RUG0007, RUG0009, and RUG0012. |
| `strict` | Errors for the eight rules enabled by `recommended`. |
| `audit` | Suggestions for every rule in the analyzer package, including preview rules. |
| `legacy` | Warning for RUG0001 only, matching the package default. |

Use the proposed version 0.1 core rules in `recommended` and `strict`. Keep the remaining rules in `audit` or enable them explicitly in `.editorconfig` until they pass the precision and performance gates. Use SDK rules CA1050 and IDE0130 for namespace policy. IDE0130 needs `EnforceCodeStyleInBuild=true` to run during the build.

The xUnit project can select the test-gardening configuration at `global_level = 20` to enable RUG1009 over the chosen severity profile. The ratchet requires that rule at warning or error throughout the selected compilation, including any per-path overrides.

## Architecture

The solution can use these logical components:

```text
Rug.Analyzers
  Roslyn DiagnosticAnalyzer implementations
  Shared operation, symbol, and flow helpers

Rug.CodeFixes
  Safe and behavior-preserving CodeFixProvider implementations

Rug.Core
  Rule metadata, profiles, configuration, finding model, fingerprints
  No dependency on an IDE host

Rug.Tool
  dotnet tool command line, MSBuild loading, cache, baseline, SARIF

Rug.Tests
  Analyzer tests, code-fix tests, corpus tests, performance tests
```

Analyzer packages run during normal Roslyn compilation. The standalone tool loads solutions and projects through MSBuild, runs the same analyzers, and converts diagnostics to console, JSON, or SARIF output.

Each finding has a stable fingerprint based on rule ID, symbol identity, normalized source location, and a small semantic signature. A stable fingerprint supports baselines without hiding new findings.

## Integration surfaces

### Command line

Proposed commands:

```bash
dotnet rug scan MySolution.sln
dotnet rug scan src/App/App.csproj --profile strict
dotnet rug scan . --format sarif --output artifacts/rug.sarif
dotnet rug baseline create MySolution.sln --output .rug-baseline.json
dotnet rug explain RUG0007
```

The scan command returns a nonzero exit code only when findings meet the configured gate.

### MSBuild

Teams add the analyzer package to `Directory.Build.props` or a project file. Rules use `.editorconfig` severity and options. The build reports normal compiler diagnostics and requires no separate service.

### IDE

Visual Studio, Rider, and other Roslyn-compatible hosts show diagnostics as a developer edits code. Code fixes appear only for repairs that do not need product decisions.

### CI

The standalone tool supports deterministic console, JSON, and SARIF output. SARIF contains rule help, severity, source region, fingerprint, and evidence text. CI can upload the file to a compatible code-scanning service.

### Connectors

A connector lets the tool run a tool like it, or get an isolated resource for a test run. A connector is an executable on `PATH` named `rug-connector-<name>`, like git and kubectl plugins. There is no plugin SDK and no manifest.

The code selects the connectors. `rug.connector.<name> = <assembly names>` runs a connector for each project that references one of the assemblies. `*` runs it for every project. Path sections in `.editorconfig` also work, for example `[Server/**]`. A selected connector that is missing is an error, not a skip.

```ini
[*.cs]
rug.connector.pg          = Npgsql
rug.connector.spacetimedb = SpacetimeDB.Runtime, SpacetimeDB.ClientSDK
rug.connector.unity       = UnityEngine.TestRunner

[*.py]
rug.connector.ruff = *
```

```mermaid
flowchart LR
  P[Test project] --> R{References}
  R -->|Npgsql| PG[pg: own database]
  R -->|SpacetimeDB.*| ST[spacetimedb: own database]
  R -->|UnityEngine.TestRunner| U[unity: batch-mode run]
  R -->|none| D[dotnet test only]
```

| Verb | Output | Used by |
|---|---|---|
| `findings <paths>` | SARIF 2.1 on stdout | scan, ledger, agent hook |
| `test <path>` | Results file path on stdout, nonzero exit when a test fails | Runners that `dotnet test` cannot drive, for example Unity |
| `env create <id>` | One connection string on stdout | Parallel proof runs |
| `env destroy <id>` | Exit 0, also when the resource is already gone | Parallel proof runs |

Exit 0 means the selected operation completed. A findings command can return diagnostics on success. Use stderr for logs and return a nonzero exit on invalid input, missing tools, or failed operations. A failed environment creation must release any partial allocation it owns. Each adapter must check ownership before destroying an environment.

SARIF is the only findings format, so the tool needs no parser for each tool. Third-party Roslyn analyzers that a project references (Roslynator, Meziantou, xunit.analyzers) run in the same compilation, so they need no connector.

The examples show provider commands. Apply the ownership and cleanup rules before adopting a provider.

```bash
#!/usr/bin/env bash
# rug-connector-ruff: findings only
[ "$1" = findings ] || exit 64
shift; exec ruff check --output-format sarif --exit-zero "$@"
```

```bash
#!/usr/bin/env bash
# rug-connector-pg: one database per shard on a Postgres server that you already have
set -euo pipefail
: "${RUG_PG_ADMIN_URL:?set RUG_PG_ADMIN_URL}"    # postgres://user:pass@host:5432/postgres, no query string
[ "$1" = env ] || exit 64
db="rug_${3//[^a-zA-Z0-9_]/_}"
case "$2" in
  create)  psql "$RUG_PG_ADMIN_URL" -qc "create database $db" && echo "${RUG_PG_ADMIN_URL%/*}/$db" ;;
  destroy) psql "$RUG_PG_ADMIN_URL" -qc "drop database if exists $db with (force)" ;;
  *) exit 64 ;;
esac
```

```bash
#!/usr/bin/env bash
# rug-connector-spacetimedb: one SpacetimeDB database per shard, module published fresh
set -euo pipefail
: "${RUG_STDB_SERVER:?server nickname or URL}" "${RUG_STDB_MODULE:?module project path}"
[ "$1" = env ] || exit 64
db=$(echo "rug-$3" | tr 'A-Z._' 'a-z--')
case "$2" in
  create)  spacetime publish -s "$RUG_STDB_SERVER" -p "$RUG_STDB_MODULE" -y "$db" >&2 && echo "$db" ;;
  destroy) spacetime delete -s "$RUG_STDB_SERVER" -y "$db" >&2 ;;
  *) exit 64 ;;
esac
```

```bash
#!/usr/bin/env bash
# rug-connector-unity: Unity tests run in the editor in batch mode, not in `dotnet test`
set -euo pipefail
: "${UNITY_EDITOR:?path to the Unity editor binary}"
[ "$1" = test ] || exit 64
out="$PWD/out/unity-$(basename "$2").xml"
"$UNITY_EDITOR" -batchmode -nographics -projectPath "$2" -runTests \
  -testPlatform "${RUG_UNITY_PLATFORM:-EditMode}" -testResults "$out" -logFile - >&2
echo "$out"
```

For Unity, the path is the Unity project root (the folder with `Assets/`). Unity locks a project while it runs, so Unity shards run one per project. The SpacetimeDB connector prints the database name. The tests read the server address from their own configuration.

A hosted branch service, for example pgrun or Neon branching, is one more `env` connector that wraps the provider's CLI or API. The tool selects no provider by default.

#### Local .NET test proof

The xUnit pilot uses `dotnet test` with one explicit project and the SDK selected by the repository. Pass a VSTest filter for a partial batch. Give each run its own working copy, NuGet scratch directory, test temporary directory, and fresh `--results-directory`. Enable the TRX logger with `--logger trx`. Keep compiler findings in SARIF.

Record the test cases required for proof before the run. Set `RunConfiguration.TreatNoTestsAsError` to `true` in the run settings. VSTest can return exit code 0 with zero tests when the filter matches nothing.

Require exit code 0, a readable TRX from the current run, at least one passing test, and zero failures. Require exactly one matching TRX result for every required case, with outcome `Passed`. VSTest can report `NotExecuted` for a skipped case even when the summary counter is zero. Report other skipped cases separately.

Treat a missing runner as a startup error. Reject invalid settings even if a results file exists. Track cancellation separately because `dotnet test` can return exit code 0 after cancellation. Reject canceled runs regardless of their exit code or results.

Collect the selected results before cleanup. On Linux, start the runner in a process group owned by the run. On cancellation, signal that group, then stop any survivors after a bounded grace period. Wait for the runner, test host, and their child processes to exit before removing the run directory. Remove that directory after successful runs and startup or test failures too. Leave concurrent runs running in their own groups and directories. Adapters whose children start independent sessions need their own process supervision.

A Unity adapter needs a selected editor and an isolated project copy, with batch results checked against its XML test counts. A database adapter needs an owned resource identifier, idempotent teardown, and an approved provider. A cross-language findings adapter needs SARIF 2.1 output and an explicit project or path selection.

## Incremental scanning and cache

Fast scans are a product requirement.

- In the IDE, rely on Roslyn incremental analysis and register the narrowest syntax, operation, or symbol actions for each rule.
- In the CLI, hash the effective rule configuration, analyzer version, compiler options, source content, and generated-source policy. Include the reference assemblies and reference metadata that MSBuild passes to the compiler, including aliases.
- Cache per-project diagnostics and semantic inputs under an operating-system cache directory by default.
- Invalidate a project when its compiler-visible inputs change. Include internal API changes visible to a friend assembly through `InternalsVisibleTo`.
- Reuse unchanged project results across scans.
- Run independent project analysis in parallel with a bounded worker count.
- Stream findings as projects finish, but sort machine output for deterministic results.
- Provide `--no-cache`, `--clear-cache`, and cache statistics.
- Never place hidden cache files in a repository unless the user selects a path.

The first implementation should prefer correct invalidation over maximum cache reuse. A stale clean result is worse than a slower scan.

Treat each inner build of a multi-target project as a separate compilation. Track the project, target framework, and evaluated build context with each result. Compare compiler-visible inputs separately for each target so a conditional property change invalidates only the targets it affects.

Capture fresh compiler arguments and resolved inputs for every selected compilation. An up-to-date MSBuild build can skip `CoreCompile` and leave `CscCommandLineArgs` empty, even with `ProvideCommandLineArgs` and `SkipCompilerExecution` enabled. For the pinned SDK, set `NonExistentFile` to a run-owned path that remains absent to force the argument-producing target. Fail the project scan when a target with C# sources has no compiler arguments.

Compare the sorted findings from cold and warm scans with a forced compilation when verifying cache correctness. Include a multi-target fixture where a setting changes findings for only one target. Track MSBuild input evaluation and compiler execution separately in timing measurements.

Include additional-file contents and the generated analyzer configuration in the fingerprint, including compiler-visible item metadata used by source generators. Keep generated declarations in the semantic analysis because they can change findings in handwritten files even when generated files are excluded from diagnostic reporting. Require a fresh scan when a generator depends on environment or other inputs outside the fingerprint.

Hash the analyzer and source-generator binaries by content. Include their resolved dependencies when those dependencies can change generated declarations or diagnostics. A generator rebuild can change findings under the same path, assembly version, and compiler arguments.

## Suppressions and evidence

A suppression is an explicit claim. It must be reviewable.

Supported mechanisms should include:

- Normal `.editorconfig` severity for repository policy.
- `SuppressMessage` for a narrow symbol or member.
- A source pragma for a narrow region when the host supports it.
- A baseline file for accepted existing findings.
- Boundary configuration for namespaces, assemblies, generated code, and known adapters.

Requirements:

- Local suppressions need a non-empty reason for rug rules.
- Baseline entries store a stable fingerprint, rule ID, first-seen version, and reason.
- A baseline hides only the matching old finding. It does not hide new findings of the same rule.
- Expiration and owner fields are optional in version 0.1 but the format must allow them.
- `rug-scan --show-suppressed` reports source and baseline suppressions with their available reasons.
- Generated code is excluded by default and can be included for audits.

The scanner's [reviewed baseline](../README.md#reviewed-baselines) records the fingerprint version separately from the file schema. Review only unique occurrences with source evidence. The project scan includes the build context in the fingerprint.

RUG1009 fingerprint v2 adds the origin's resolved declaration ID, assembly identity, and bound symbol to the existing test symbol, path, and normalized evidence. This keeps approvals stable across line moves and requires review when the binding changes. Unresolved origins remain new. Rebuild with the updated analyzer and review each finding to migrate a v1 ledger. Keep the original ledger for audit.

The tool must not create a suppression as an automatic fix. A developer or repository owner must state the evidence.

## Version 0.1 scope

Version 0.1 includes:

- A Roslyn analyzer package.
- A standalone local or global .NET tool.
- Console, JSON, and SARIF output.
- `.editorconfig` configuration.
- `recommended`, `strict`, `audit`, and `legacy` profiles.
- Stable fingerprints and baseline comparison.
- Incremental project caching.
- A small set of high-confidence rules: RUG0001, RUG0002, RUG0003, RUG0005, RUG0007, RUG0008, RUG0009, and RUG0012.
- Safe code fixes for direct typed access, removable widen-and-cast sequences, and awaited tasks when Roslyn can prove the change.
- Documentation with correct and incorrect examples for every released rule.

## Non-goals for version 0.1

- A general style formatter.
- A replacement for compiler warnings, security analyzers, or nullable reference types.
- Automatic large refactors of public APIs.
- A machine-learning classifier for code quality.
- A hosted scanning service.
- Cross-language analysis.
- A Unity-only rule set.
- Rules based only on line count, naming taste, comment density, or a claim that code "looks generated."
- Automatic edits for reflection boundaries, exception policy, or domain-model design.

An optional Unity profile can follow the universal core. It can cover Unity serialization, lifecycle methods, allocations in hot paths, and engine-specific null behavior without changing default rules for other C# users.

## Milestones

### M0: Rule specification

- Confirm the product name and diagnostic prefix.
- Write the rule template and precision standard.
- Specify five high-confidence rules with negative examples.
- Select supported .NET SDK and C# language versions.

### M1: Analyzer foundation

- Build shared analyzer infrastructure.
- Implement RUG0001, RUG0002, RUG0003, RUG0005, and RUG0007.
- Add unit tests and package metadata.
- Measure analyzer time on representative solutions.

### M2: Repository scanner

- Load solutions and projects through MSBuild.
- Add console, JSON, and SARIF output.
- Add profiles, stable fingerprints, and baseline comparison.
- Add bounded parallel scans and a correct first cache.

### M3: Adoption and precision

- Test against a diverse public C# corpus.
- Triage every reported finding in the sample.
- Tune boundary detection and document false-positive classes.
- Add RUG0008, RUG0009, and RUG0012 after precision review.

### M4: Release candidate

- Add safe code fixes.
- Test Visual Studio and command-line integration.
- Publish migration and CI guides.
- Freeze rule semantics for the first stable release.

### Later

- Add deeper flow rules after performance proof.
- Add opt-in ASP.NET, Unity, interop, and test profiles.
- Add organization policy bundles if users need them.

## Test and precision strategy

Each rule needs more tests for code that must not report than for the obvious bad example.

- Unit tests cover syntax variations, nullability, generics, inheritance, records, partial types, top-level code, and new language syntax.
- Code-fix tests compile before and after the fix and compare behavior-relevant structure.
- Corpus tests scan different application types and framework styles.
- Precision review labels each corpus result as true positive, acceptable policy finding, false positive, or unclear.
- Release rules need an agreed precision threshold. A proposed threshold is at least 95% true or accepted findings in the maintained corpus, with no known common false-positive pattern.
- Performance tests record analyzer wall time, allocations, and incremental edit cost.
- SARIF golden tests verify stable IDs, locations, fingerprints, and help text.
- Determinism tests run the same scan with different worker counts.
- Compatibility tests cover the supported SDK, language, and MSBuild versions.

Preview rules stay out of the default profile until they meet the precision and performance gates.

## Success measures

- At least 95% precision for rules in the recommended profile on the maintained corpus.
- No material IDE typing delay from the default rule set.
- An unchanged repository scan is at least five times faster with a warm cache than with a cold cache on the reference solution.
- SARIF findings keep stable fingerprints across unrelated line movement.
- New users can enable the analyzer through standard NuGet and `.editorconfig` steps.
- Teams reduce unexplained `dynamic`, reflection, weak dictionaries, and rug suppressions in owned code.
- Code review findings identify missing evidence instead of subjective style.
- Agent workflows need fewer follow-up searches to determine the real type and failure behavior of changed code.

## Open decisions

- Rule-number groups. The working prefix is `RUG`.
- Minimum supported .NET SDK and C# language version.
- Whether the analyzer and CLI ship as separate packages.
- Exact reason syntax for pragmas and suppression attributes.
- Baseline schema and fingerprint migration policy.
- Default severity for weak owned contracts.
- How users declare owned code and valid boundary namespaces.
- Whether `dynamic` and `object` rules inspect internal APIs by default.
- How the tool identifies generated files beyond Roslyn conventions.
- Which code scanning systems must be verified for SARIF compatibility.
- The reference corpus and the owner of precision decisions.
- Whether to add optional Unity, ASP.NET Core, or interop profiles after the [xUnit pilot](../analyzers/README.md#test-gardening-pilot).

## Product principle

The tool must make evidence easier to see. It must not replace weak code with a different hidden escape. If a safe repair needs domain knowledge, the diagnostic should explain the missing proof and leave the decision to the developer.

Write less code. Reuse a rule, analyzer, or tool that already exists before adding one. A rule, connector, or profile is added only when it removes more code or review work than it adds. The architecture and the tests must still prove the intended behavior.

## Technical references

- [dmmulroy/anti-slop](https://github.com/dmmulroy/anti-slop), the direct TypeScript and Oxlint rule reference for low-evidence patterns.
- [Cloudflare Agents repository guidance](https://github.com/cloudflare/agents/blob/main/AGENTS.md), a public example of strict TypeScript, Oxlint, formatting, type-checking, and CI gates used together.
- [Microsoft Roslyn analyzer and code-fix tutorial](https://learn.microsoft.com/en-us/dotnet/csharp/roslyn-sdk/tutorials/how-to-write-csharp-analyzer-code-fix), the primary implementation reference for diagnostics and safe fixes.
- [OpenClaw `test-audit` skill](https://github.com/openclaw/openclaw/blob/main/.agents/skills/test-audit/SKILL.md), the reference for batched deletion of low-value tests and test-only seams.
- [Ultracite](https://github.com/haydenbleasel/ultracite), a linter and formatter preset for agent work. Version 8 adds Codex hooks with lint feedback, shared `AGENTS.md` rules, and git hooks that fix staged files.
- [pgrun](https://pgrun.dev/), isolated and disposable Postgres branches for each agent, CI job, or pull request. This is the model for `env` connectors.
- [Oxlint Jest rules](https://oxc.rs/docs/guide/usage/linter/rules/jest/expect-expect) and [Oxlint JS plugins](https://oxc.rs/docs/guide/usage/linter/js-plugins), the reference for lint rules that stop agents from adding weak tests.
