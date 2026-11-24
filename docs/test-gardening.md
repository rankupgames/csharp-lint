# Test profile: prevent, prune, ratchet

Status: proposal for the `tests` profile listed under "Later" in the [README](../README.md).

## Summary

A test is an evidence claim. A test that cannot fail on a wrong result is slop, like a cast that hides a type. This profile adds test rules to the same engine and adds three small loops around them:

- **Prevent:** cheap rules block new junk tests while the agent writes them.
- **Prune:** a scheduled gardener removes old junk tests in small, proven batches.
- **Ratchet:** finding counts can only go down.

All parts are building blocks with one contract each. A team adds the package and an `.editorconfig` section. A new test framework is one data row, not a new rule.

## Reference

User-supplied note (source not found):

> We recently deleted 40k LoC of tests. Added a ton of oxlint rules to prevent the agent from writing them again. And added a control loop that's gardening & pruning the rest of the tests.

The closest public case is OpenClaw. Peter Steinberger reported about 400k deleted test lines with little coverage change. The repo's `test-audit` skill and the "remove low-value tests" PR batches show the method. See [References](#references).

## Intent

The note is that team's account of their own work. Our aim is wider: delete any test or code that does not serve what the project is for. Rule compliance is not the aim. The loop must be one we can repeat and correct, and it must add no bloat (Position 9 and 10).

Intent comes from what the repo already has: public contracts, documented behavior, the `test-audit` risk areas, and issues linked by keep markers. A test that proves none of these is a delete candidate. So is a member that serves none of these.

## Position

1. **Same thesis, new profile.** The rules ask "can this test fail for the right reason?" This is the evidence question from the README. It is not a new product.
2. **Split prevent from prune.** Prevention is a hard gate on new code: fast, syntax-only, inside the agent hook. Pruning is a slow loop on old code: batched, and proven on a runner. The ratchet connects the two loops.
3. **A deletion also needs evidence.** Each delete row names the junk pattern and the proof that remains. A keep marker with a reason is the test form of RUG0012 (suppression needs a reason).
4. **Data, not code, per framework.** xUnit, NUnit, MSTest, and TUnit differ only in attribute and assertion names. One adapter row covers a framework. Other languages use their own linters (oxlint, ruff) and send findings to the same ledger. The C# engine stays C#-only, which agrees with the README non-goals.
5. **Static first, runtime only for proof.** Rules run without a test run. Coverage runs only to accept a deletion batch, on the DEV-3 runner.
6. **Delete the seam with the test.** When only tests use a production member, the member is slop too. RUG1007 removes production code, not only test code. RUG1010 removes members that nothing uses.
7. **Ratchet findings, not LOC.** Do not chase line counts. A campaign can still set a measurable goal, for example "remove 20% of the weakest tests in `Billing` with coverage within 2 points". Agents stop early on vague goals.
8. **Judged rules for the long tail, never as a gate.** Some junk is clear to a reader but not static: "tests the framework", "restates the implementation", "same contract at a weaker boundary". A model can judge these one rule at a time. The result is only a suggested ledger verdict, and T3 proof decides. A judged rule with a stable syntactic form becomes a static rule, and its judged form is deleted.
9. **No test rule can be satisfied by adding code.** The default repair is deletion. A token `Assert.NotNull` added to silence RUG1001 is a RUG1004 finding.
10. **Repeat and correct without bloat.** T0 to T2 are deterministic, and T4 rows store the trait hash and model ID. Each batch is one commit, so one revert undoes it. A wrong deletion gets back one test with a keep marker that names the intent. The ledger is not committed.

## Architecture

```mermaid
flowchart LR
  A[Adapter row<br/>per framework] --> M[Test model<br/>test, asserts, skips]
  M --> R[Rules RUG1xxx]
  R --> F[Findings<br/>SARIF / JSON]
  F --> L[Ledger<br/>R F C D]
  F --> T[Ratchet<br/>counts only fall]
  L --> G[Gardener loop]
  G -->|proven batch| T
  O[oxlint / ruff JSON] --> L
  M --> J[Judged traits<br/>T4, gardener only] --> L
```

Two loops use the same rules:

```mermaid
flowchart TB
  subgraph Prevent [Prevent: every edit]
    E[Agent edits test] --> H[Hook: T0 scan file]
    H -->|finding| B[Block, agent fixes]
    H -->|clean| OK[Continue]
  end
  subgraph Prune [Prune: scheduled]
    S[Scan owner dir] --> P[Pick D/F batch]
    P --> X[Agent applies batch<br/>test-audit prune mode]
    X --> V[DEV-3: tests + coverage]
    V -->|pass, drop <= 2 pts| W[Lower ratchet, draft branch]
    V -->|fail| U[Revert batch, mark R]
  end
```

## Memory tiers

Each rule declares the lowest tier that gives high precision. A run loads only the tiers it needs.

| Tier | Input | Peak memory | Runs in | Rules |
|---|---|---|---|---|
| T0 syntax | One file | One syntax tree | Agent hook, pre-commit, CI | 1001 (by name), 1002, 1003, 1006 |
| T1 semantic | Compilation the build already has | No extra process | `dotnet build`, IDE | 1001, 1004, 1005, 1008, 1009 |
| T2 index | One project per process, sorted text out | One compilation | Nightly gardener | 1007, 1010 |
| T3 proof | Test run with coverage | One test process per shard | DEV-3 runner, per batch, shards in parallel (B12) | Accepts or rejects a batch |
| T4 judged | One test and its subject member | One model call | Gardener only, after T0-T2 | Trait files (B11) |

T4 never runs in the hook, the build, or CI, because a nondeterministic gate fails at random. T0 never builds a compilation. T2 never holds two compilations. Set operations on sorted text files (`sort`, `comm`) replace an in-memory graph.

## Rule catalog (draft)

Verdicts use the `test-audit` ledger codes: R retain, F fold, C convert, D delete.

| ID | Pattern | Tier | Verdict | Must not report |
|---|---|---|---|---|
| RUG1001 | Test has no assertion | T0/T1 | D or C | `Assert.Throws`, `[ExpectedException]`, configured assertion helpers |
| RUG1002 | Skipped or ignored test with no reason or issue link | T0 | D | Skip with a reason. Framework analyzers already report bare skips (for example xUnit1004). Do not duplicate them. |
| RUG1003 | Wall-clock wait: `Thread.Sleep`, constant `Task.Delay` | T0 | C | Code that uses `TimeProvider` or a fake clock |
| RUG1004 | Weak oracle only: not-null, `True(x != null)`, "does not throw" | T1 | C or D | A nullable return where null is the contract |
| RUG1005 | Mock echo: the asserted value comes from the test's own mock setup | T1 | D | Mapping or transform between setup and assert |
| RUG1006 | Same body as another test, only literals differ | T0 | F | Bodies that differ in any identifier |
| RUG1007 | Test-only seam: production member that only tests use | T2 | D (seam and test) | Public API of packable libraries, `PublicAPI.Shipped.txt`, DI or reflection entry points |
| RUG1008 | Reflection into private members of the subject | T1 | C | Test-framework discovery. Shares logic with RUG0007. |
| RUG1009 | Expected value from the subject: `Assert.Equal(x, x)`, `Equal(sut.F(a), sut.F(a))` | T1 | D | None known |
| RUG1010 | Unused owned member: production declares it and nothing references it | T2 | D | Same as RUG1007, plus entry points found by attribute or convention (`Main`, controllers, handlers). Private members stay with IDE0051. |

Keep marker (not a rule): `[Trait("keep", "regression #123")]` or the NUnit/MSTest category form. The ledger marks the test R. An empty reason is a RUG0012 finding.

## Building blocks and proofs of concept

The proofs of concept are sketches. The jq and shell parts were run against small fixtures. The C# parts have not been compiled yet. They need one build on the DEV-3 Linux runner.

### B1. Framework adapter (data)

One row per framework. Rules ask the map. Rules do not contain framework names.

```csharp
public sealed record TestFrameworkMap(
    string Name,
    string[] TestAttributes,     // base types; derived ones (Theory, DataTestMethod) match through inheritance
    string[] SkipAttributes,
    string[] AssertionTypes)
{
    public static readonly TestFrameworkMap[] Known =
    [
        new("xunit",  ["Xunit.FactAttribute"], [], ["Xunit.Assert"]),
        new("nunit",  ["NUnit.Framework.TestAttribute", "NUnit.Framework.TestCaseAttribute",
                       "NUnit.Framework.TestCaseSourceAttribute"],
                      ["NUnit.Framework.IgnoreAttribute"],
                      ["NUnit.Framework.Assert", "NUnit.Framework.Legacy.ClassicAssert"]),
        new("mstest", ["Microsoft.VisualStudio.TestTools.UnitTesting.TestMethodAttribute"],
                      ["Microsoft.VisualStudio.TestTools.UnitTesting.IgnoreAttribute"],
                      ["Microsoft.VisualStudio.TestTools.UnitTesting.Assert",
                       "Microsoft.VisualStudio.TestTools.UnitTesting.CollectionAssert",
                       "Microsoft.VisualStudio.TestTools.UnitTesting.StringAssert"]),
        new("tunit",  ["TUnit.Core.TestAttribute"], ["TUnit.Core.SkipAttribute"], ["TUnit.Assertions.Assert"]),
    ];

    // Assertion libraries match by namespace, so any framework can use them.
    public static readonly string[] AssertionNamespaces = ["FluentAssertions", "AwesomeAssertions", "Shouldly"];
}
```

Plug-and-play extras come from `.editorconfig`. The analyzer reads them through `AnalyzerConfigOptions`:

```ini
[tests/**.cs]
rug.tests.assertion_types = MyCompany.Testing.Expect
rug.tests.keep_traits = regression, security, migration
dotnet_diagnostic.RUG1001.severity = error
dotnet_diagnostic.RUG1005.severity = warning
```

### B2. T0 syntax scanner (no compilation)

This scanner parses one file, checks it, and drops the tree. Peak memory is the largest file. It uses names from B1 without namespaces, so it is a fast pre-filter. T1 confirms with symbols.

```csharp
#:package Microsoft.CodeAnalysis.CSharp@4.14.0
using Microsoft.CodeAnalysis;
using Microsoft.CodeAnalysis.CSharp;
using Microsoft.CodeAnalysis.CSharp.Syntax;

string[] testAttrs = ["Fact", "Theory", "Test", "TestCase", "TestMethod", "DataTestMethod"];
string[] assertHints = ["Assert.", "Should", "Verify", "Received"];

var files = File.Exists(args[0]) ? new[] { args[0] } : Directory.EnumerateFiles(args[0], "*.cs", SearchOption.AllDirectories);
var found = 0;
foreach (var path in files)
{
    var root = CSharpSyntaxTree.ParseText(File.ReadAllText(path), path: path).GetRoot();
    foreach (var m in root.DescendantNodes().OfType<MethodDeclarationSyntax>())
    {
        if (!m.AttributeLists.SelectMany(l => l.Attributes).Any(a => testAttrs.Contains(a.Name.ToString()))) continue;
        var line = m.Identifier.GetLocation().GetLineSpan().StartLinePosition.Line + 1;
        var calls = ((SyntaxNode?)m.Body ?? m.ExpressionBody)?.DescendantNodes()
            .OfType<InvocationExpressionSyntax>().Select(i => i.Expression.ToString()).ToList() ?? [];
        if (!calls.Any(c => assertHints.Any(c.Contains)))
            Report(path, line, "RUG1001", "test has no assertion");
        if (calls.Any(c => c is "Thread.Sleep" or "Task.Delay"))
            Report(path, line, "RUG1003", "test waits on wall clock");
    }
}
return found > 0 ? 1 : 0;

void Report(string file, int line, string rule, string text) { found++; Console.WriteLine($"{file}:{line} {rule} {text}"); }
```

Run: `dotnet run t0.cs -- tests/` (a .NET 10 file-based app).

### B3. T1 analyzer (symbols, inside the build)

This analyzer adds no extra process and no extra memory, because Roslyn already holds the compilation. It does nothing when the project references no test framework.

```csharp
[DiagnosticAnalyzer(LanguageNames.CSharp)]
public sealed class TestWithoutAssertionAnalyzer : DiagnosticAnalyzer
{
    static readonly DiagnosticDescriptor Rule = new(
        "RUG1001", "Test has no assertion",
        "Test '{0}' cannot fail on a wrong result. Add an assertion or delete the test.",
        "Rug.Tests", DiagnosticSeverity.Warning, isEnabledByDefault: true);

    public override ImmutableArray<DiagnosticDescriptor> SupportedDiagnostics => [Rule];

    public override void Initialize(AnalysisContext context)
    {
        context.ConfigureGeneratedCodeAnalysis(GeneratedCodeAnalysisFlags.None);
        context.EnableConcurrentExecution();
        context.RegisterCompilationStartAction(start =>
        {
            var tests = TestSymbols.Resolve(start.Compilation, start.Options); // B1 rows resolved to INamedTypeSymbol
            if (tests is null) return;                                         // no test framework referenced

            start.RegisterOperationBlockStartAction(block =>
            {
                if (block.OwningSymbol is not IMethodSymbol method || !tests.IsTest(method)) return;
                var asserted = tests.ExpectsException(method);
                block.RegisterOperationAction(
                    op => asserted |= tests.IsAssertion(((IInvocationOperation)op.Operation).TargetMethod),
                    OperationKind.Invocation);
                block.RegisterOperationBlockEndAction(end =>
                {
                    if (!asserted) end.ReportDiagnostic(Diagnostic.Create(Rule, method.Locations[0], method.Name));
                });
            });
        });
    }
}
```

`TestSymbols` is about 40 lines. It turns each B1 name into a symbol with `GetTypeByMetadataName` and checks attributes through the base-type chain.

### B4. Fold candidates (RUG1006)

The scanner hashes the body tokens with literals replaced by their kind. Two tests with the same hash differ only in data. Fold them into one `[Theory]` or `[TestCase]` table.

```csharp
static string Shape(MethodDeclarationSyntax m) =>
    Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(string.Join(' ',
        ((SyntaxNode?)m.Body ?? m.ExpressionBody!).DescendantTokens().Select(t =>
            t.IsKind(SyntaxKind.NumericLiteralToken) || t.IsKind(SyntaxKind.StringLiteralToken)
                ? t.Kind().ToString()
                : t.Text)))))[..16];
```

Group by `(file, Shape)`. A group with two or more tests is one F row.

### B5. Test-only seams (RUG1007, T2)

This step runs the collector once per project. The process exits after each run, so memory never holds two compilations. Each run writes symbol IDs, one per line:

```csharp
// collect <project> <kind: prod|test> -> index/<project>.<kind>.refs, index/<project>.decl
foreach (var tree in compilation.SyntaxTrees)
{
    var model = compilation.GetSemanticModel(tree);
    foreach (var id in tree.GetRoot().DescendantNodes().OfType<IdentifierNameSyntax>())
        if (model.GetSymbolInfo(id).Symbol?.OriginalDefinition is { } s && owned.Contains(s.ContainingAssembly?.Name))
            refs.WriteLine(s.GetDocumentationCommentId());
}
```

The script finds members that production declares, tests use, and production never uses:

```bash
sort -u index/*.decl      > decl.txt
sort -u index/*.prod.refs > prod.txt
sort -u index/*.test.refs > test.txt
comm -23 <(comm -12 decl.txt test.txt) prod.txt    # RUG1007 candidates
comm -23 decl.txt <(sort -mu prod.txt test.txt)     # RUG1010 candidates
```

The script then removes the B1 exclusions: packable public API and DI or reflection entry points.

### B6. Ledger row (JSONL)

One row per test. The fingerprint is the README fingerprint, so baselines and the ledger share keys.

```json
{"fp":"rug1:9f2c1e0a","test":"OrderTests.Create_ReturnsOrder","file":"tests/OrderTests.cs","line":41,"rule":"RUG1005","verdict":"D","evidence":"asserted 42 comes from mock setup at line 37","remaining_proof":"OrderApiTests.Create_PersistsOrder"}
```

A D row without `remaining_proof` is not applied.

### B7. Ratchet (CI gate)

The ratchet file stores the allowed count per rule. CI fails when a count goes up. The gardener lowers the file in the same change that removes findings.

```bash
dotnet rug scan tests --profile tests --format json > now.json
jq 'group_by(.rule) | map({(.[0].rule): length}) | add // {}' now.json > counts.json
jq -e -r -n --slurpfile now counts.json --slurpfile max .rug-ratchet.json '
  [$now[0] | to_entries[] | select(.value > ($max[0][.key] // 0))] as $up
  | ($up[] | "\(.key) rose to \(.value)"), ($up | length == 0)'
```

Exit code 1 and `RUG1003 rose to 1` when a count rises. Exit code 0 when no count rises.

### B8. Agent hook (prevent)

The hook runs T0 on the edited test file only. Exit code 2 sends the findings back to the agent, which then fixes the test. The same command works in pre-commit and CI. It can also serve Codex hooks, which Ultracite v8 uses for the same lint feedback.

```json
{
  "hooks": {
    "PostToolUse": [
      { "matcher": "Edit|Write", "hooks": [{ "type": "command", "command": "rug-test-hook" }] }
    ]
  }
}
```

```bash
#!/usr/bin/env bash
# rug-test-hook: read the hook JSON on stdin, scan one test file
f=$(jq -r '.tool_input.file_path // empty')
case "$f" in *Tests/*.cs|*Tests.cs|*.test.ts|*.spec.ts) ;; *) exit 0 ;; esac
case "$f" in
  *.cs) out=$(dotnet rug scan "$f" --tier syntax --profile tests 2>&1) ;;
  *)    out=$(npx --no-install oxlint "$f" 2>&1) ;;
esac || { echo "$out" >&2; exit 2; }
```

### B9. Gardener loop (prune)

The gardener processes one owner directory per run and stops at a small batch. It uses the `test-audit` skill in prune mode. It makes a draft branch only. A person merges.

```bash
# garden <owner-dir>
dotnet rug ledger "$1" --profile tests > ledger.jsonl    # B6 rows
jq -c 'select(.verdict=="D" or .verdict=="F") | select(.remaining_proof)' ledger.jsonl | head -n 20 > batch.jsonl
# agent: apply batch.jsonl, delete the RUG1007 seams in the same change
# DEV-3 runner: dotnet test "$1" --collect:"XPlat Code Coverage"
# accept when: tests pass, line coverage drop <= 2 points, ratchet does not rise
# then: write counts.json to .rug-ratchet.json in the same commit
```

Correction: the gardener keeps no "rejected" list. When a person rejects a row, they add a keep marker that names the intent. The next run reads the marker and marks the test R.

### B10. Other languages (same ledger)

The C# engine does not parse other languages. Their linters supply findings, and an adapter maps their JSON output to B6 rows.

```jsonc
// .oxlintrc.json
{
  "plugins": ["jest"],
  "jsPlugins": ["./lint/test-slop.js"],
  "overrides": [{
    "files": ["**/*.test.ts", "**/*.spec.ts"],
    "rules": {
      "jest/expect-expect": "error",
      "jest/no-disabled-tests": "error",
      "jest/no-focused-tests": "error",
      "jest/no-standalone-expect": "error",
      "jest/no-commented-out-tests": "error",
      "test-slop/no-wall-clock": "error"
    }
  }]
}
```

```js
// lint/test-slop.js: ESLint v9 rule shape (oxlint JS plugins are alpha)
const WAITS = new Set(["setTimeout", "sleep", "delay"]);
export default {
  meta: { name: "test-slop" },
  rules: {
    "no-wall-clock": {
      create(context) {
        return {
          CallExpression(node) {
            if (node.callee.type === "Identifier" && WAITS.has(node.callee.name))
              context.report({ node, message: "Test waits on wall clock. Use fake timers or await the event." });
          },
        };
      },
    },
  },
};
```

For Vitest, set `assertFunctionNames` on `expect-expect`. Python can use ruff's `PT` (flake8-pytest-style) rules through the same adapter. Rule coverage for Python has not been checked.

### B11. Judged trait (T4)

A trait file holds one rule. It has one sentence with the bad form, the preferred form, and a retain clause. The retain clause is the "must not report" column for judged rules.

```markdown
---
id: RUGT001
verdict: D
---
Delete tests whose only assertion restates the implementation, such as a getter that returns its field
or an enum that lists its values: not `Assert.Equal(4, Enum.GetValues<Status>().Length)`.
Retain tests that pin a stored or wire value: `Assert.Equal(2, (int)Status.Shipped)` when the number is persisted.
```

The gardener runs each trait on the current owner batch only. It sends one test and the member under test per call. The ledger row stores the trait ID, the trait file hash, and the model ID. The gardener applies a row only when two runs agree and the T3 proof passes.

```json
{"fp":"rug1:41b07d2e","test":"StatusTests.HasFourValues","rule":"RUGT001","trait_sha":"3c9a…","model":"<id>","verdict":"D","agree":2,"remaining_proof":"OrderApiTests.Ship_StoresStatus"}
```

Promotion: when a trait gives the same verdict on a syntactic shape every time, write that shape as a T0 or T1 rule, then delete the trait.

### B12. Parallel proof (T3)

T3 is the slow tier. Two things cut its time: run fewer tests, and run the rest at the same time.

- **Fewer:** run only the test projects that the batch changed, not the full suite.
- **Same time:** one shard is one test project. Shards share no files. Each shard gets its own database from an `env` connector (see the README Connectors section), so shards share no state. This is the pgrun model: each agent gets its own Postgres.

```mermaid
flowchart LR
  B[Batch] --> P1[Shard 1] & P2[Shard 2] & P3[Shard 3]
  P1 --> D1[(db 1)]
  P2 --> D2[(db 2)]
  P3 --> D3[(db 3)]
  P1 & P2 & P3 --> C[Merge coverage, accept or revert]
```

```bash
# prove <connector>: projects.txt lists the test projects that the batch changed
: "${RUG_ENV_VAR:?name of the connection string variable the tests read}"
prove_one() {
  local id url rc
  id=$(basename "$1" .csproj)
  url=$("rug-connector-$RUG_ENV" env create "$id") || return 1
  env "$RUG_ENV_VAR=$url" dotnet test "$1" --collect:"XPlat Code Coverage" --results-directory "out/$id"; rc=$?
  "rug-connector-$RUG_ENV" env destroy "$id"
  return $rc
}
export -f prove_one; export RUG_ENV="$1" RUG_ENV_VAR
xargs -P "${RUG_JOBS:-4}" -n 1 bash -c 'prove_one "$1"' _ < projects.txt
```

The proof of concept takes one connector name. The tool picks the connectors for each project from `rug.connector.*`, and calls a matching `test` connector (for example Unity) instead of `dotnet test`. `xargs` exits nonzero when one shard fails, so the batch is reverted. Inside one project, the framework's own parallel settings do not change. ReportGenerator merges the shard coverage files before the 2-point check.

Parallel runs must not make the proof weaker:

- No automatic retry. A retry can hide a failure. A flaky test is a finding, not a pass.
- Before a repository uses parallel shards, run the suite once in series and once in parallel. Both runs must discover the same tests and give the same results.
- `RUG_JOBS` limits the total number of workers. The test framework can start its own workers in each shard, so CPU and memory must hold `RUG_JOBS` times those workers.
- Projects that share state that a connector cannot isolate (a fixed port, a file path, the Unity `Library` folder) run in series.

A GPU does not help here. GPU work needs many inputs with the same computation. These tests are mostly I/O and different control paths.

## Version scope

- 0.2: B1, B2, B3, B7, B8 with RUG1001, RUG1002, RUG1003. These give the full prevent loop.
- 0.3: B4, B6, B9 with RUG1006 and RUG1009. These give the prune loop.
- 0.4: B5 with RUG1007 and RUG1010, and RUG1004, RUG1005, RUG1008 after a precision review on the corpus.
- 0.4: B12 parallel proof with one `env` connector.
- 0.5: B11 judged traits in the gardener, after the static rules have a precision baseline.

## Open decisions

- Rule ID range (`RUG1xxx`) and the profile name.
- Keep marker form for each framework.
- Coverage drop limit per batch (2 points is the OpenClaw example).
- Whether mutation testing (Stryker.NET) runs on retained tests in the T3 batch, or stays out.
- Where the gardener runs on a schedule, and who merges its draft branches.
- Which intent sources count in each repo, and how a member links to a documented behavior.
- Model and agreement policy for judged traits (two runs, or two models).

## References

- [OpenClaw `test-audit` skill](https://github.com/openclaw/openclaw/blob/main/.agents/skills/test-audit/SKILL.md): authoring gate, junk patterns, retention bar, seam deletion.
- [OpenClaw PR #160205, "remove low-value tests" batch](https://github.com/openclaw/openclaw/pull/160205): one of the batched deletion PRs with coverage deltas.
- [Write-up of the OpenClaw deletion and the measurable-goal prompt](https://explainx.ai/blog/openclaw-test-audit-skill-deleted-400k-lines-tests-2026).
- [Oxlint `jest/expect-expect`](https://oxc.rs/docs/guide/usage/linter/rules/jest/expect-expect), [`jest/no-disabled-tests`](https://oxc.rs/docs/guide/usage/linter/rules/jest/no-disabled-tests), [`jest/no-standalone-expect`](https://oxc.rs/docs/guide/usage/linter/rules/jest/no-standalone-expect), [`jest/no-commented-out-tests`](https://oxc.rs/docs/guide/usage/linter/rules/jest/no-commented-out-tests).
- [Oxlint JS plugins](https://oxc.rs/docs/guide/usage/linter/js-plugins): ESLint v9 compatible custom rules, alpha.
- [Factory: using linters to direct agents](https://www.factory.ai/using-linters-to-direct-agents): lint rules as agent instructions that can be checked.
- [Ultracite v8 (Hayden Bleasel, 2026-10-12)](https://x.com/haydenbleasel/status/2109691326229053710): Codex hooks with lint feedback, shared `AGENTS.md` rules, git hooks that fix staged files. The hook form for B8.
- [pgrun](https://pgrun.dev/): disposable Postgres branches for agents, CI, and pull requests. The model for B12.
- [Harry Solovay on decision-model rules (2026-10-08)](https://x.com/harrysolovay/status/2108209780628348962): one-sentence trait files with a preferred form and a retain clause, judged by a model. This is the source of T4 and B11.
- [hallucinot](https://github.com/jayj221/hallucinot): diff-based check for deleted assertions. File linters cannot see deletions.
- [Over-mocking in agent-generated tests](https://codex.danielvaughan.com/2026/07/03/over-mocking-problem-agent-generated-test-quality-codex-cli-agents-md-mutation-testing-defence/) and [weak oracle signals in agent tests](https://codex.danielvaughan.com/2026/08/15/all-smoke-no-alarm-oracle-signals-agent-authored-tests-codex-cli-posttooluse-assertion-quality-verification/): data for RUG1004 and RUG1005.
