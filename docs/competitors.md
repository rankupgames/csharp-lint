# Competitors and reuse

Checked on 2026-10-12. A research pass read primary sources (repositories, release pages, rule docs) for 47 tools. We checked the closest matches again with the GitHub API. No tool was installed or run.

## Result

Most building blocks already exist. No checked tool does the full plan: semantic C# evidence rules, low-memory tiers, and a deletion batch that is accepted only when the proof stays green. This result applies only to the tools that we checked. It does not prove that no other tool does this.

```mermaid
flowchart LR
  subgraph Exists[Already exists: reuse]
    A[Analyzer packs<br/>CA, IDE, Roslynator, Meziantou]
    T[Test analyzers<br/>xunit, NUnit, MSTest, TUnit]
    H[Agent hooks<br/>Ultracite v8, aislop]
    L[R/F/C/D method<br/>OpenClaw test-audit]
    P[Isolated state<br/>pgrun, Neon, Testcontainers]
  end
  subgraph Ours[Candidate gap: build]
    E[Semantic C# evidence rules]
    M[T0-T4 memory tiers]
    B[Batch accepted only if proof stays green]
  end
  Exists --> Ours
```

Overlap: **strong** means that the tool covers a central part of the plan. **partial** means that it covers one building block. **none** means that it covers only a related concern.

## Closest matches

| Tool | Overlap | Same approach as ours? | License | Last activity |
|---|---|---|---|---|
| [aislop](https://github.com/scanaislop/aislop) | strong | No, but it is the closest wrapper. It has 50+ rules on 10 languages (C# too), runs Roslynator, InspectCode, oxlint, and ruff, and writes JSON or SARIF with a baseline. Its C# checks are text-based, not semantic. Its `baseline prune` deletes finding entries, not tests. | MIT | 2026-10-11 |
| [OpenClaw test-audit](https://github.com/openclaw/openclaw/blob/main/.agents/skills/test-audit/SKILL.md) | strong | It uses the same method: R/F/C/D ledger, keeper tests, seam deletion. It is agent instructions, not an analyzer or a tool. In it, `F` means repair and `C` means consolidate. | MIT | 2026-10-12 |
| [dmmulroy/anti-slop](https://github.com/dmmulroy/anti-slop) | strong | It has the same evidence focus, but for JS/TS on Oxlint. Some of its repairs add code or comments. | MIT | 2026-09-10 |
| [Ultracite](https://github.com/haydenbleasel/ultracite) | strong | It has the same feedback loop (v8 adds Codex hooks, `AGENTS.md`, and git hooks). It is a lint and format preset for JS/TS, with no test pruning. | MIT | 2026-10-11 (v8.0.0) |
| [xNose](https://github.com/Partha-SUST16/xNose) | strong | It finds 16 xUnit smells with Roslyn. It has no ledger and no proof step. | Unlicense | 2025-04-24 |
| [TestMap](https://github.com/consulthunter/TestMap) | strong | It maps source to tests with smell, coverage, and mutation records. Its aim is to add generated tests, not to delete tests. | MIT | 2026-10-11 |
| [Stryker.NET](https://github.com/stryker-mutator/stryker-net) | strong | Mutation evidence that a test detects a change. It does not prune tests. | Apache-2.0 | 2026-09-11 (5.0.0) |
| [Roslynator](https://github.com/dotnet/roslynator) | strong | It has the same analyzer and CLI shape, and `roslynator analyze` writes SARIF. Its policy is broad quality and style. | Apache-2.0 | 2026-10-04 (5.0.1) |
| [hallucinot](https://github.com/jayj221/hallucinot) | strong | It reads the git diff for weakened assertions and deleted tests. It is a small project (2 stars). | MIT | 2026-08-22 |
| [TUnit](https://github.com/thomhurst/TUnit) | strong | It has parallel runs with isolation for each test (web factory, resource names). It does not decide which tests to delete. | MIT | 2026-10-12 (v1.74.0) |

## Other tools

| Tool | Category | Overlap | Note | License | Last activity |
|---|---|---|---|---|---|
| [.NET CA rules](https://learn.microsoft.com/en-us/dotnet/fundamentals/code-analysis/overview) | Roslyn pack | partial | Same engine. It has no deletion policy. | MIT | 2026-09-08 |
| [.NET IDE rules](https://learn.microsoft.com/en-us/dotnet/fundamentals/code-analysis/style-rules/) | Roslyn pack | partial | Several fixes delete code (IDE0051, IDE0059). | MIT | unknown |
| [Meziantou.Analyzer](https://github.com/meziantou/Meziantou.Analyzer) | Roslyn pack | partial | MA0181 bans all casts. MA0191 checks only `null!` and `default!`. | MIT | 2026-10-11 |
| [SonarAnalyzer.CSharp](https://github.com/SonarSource/sonar-dotnet) | Roslyn pack | partial | S2699 (no assertion), S2925 (sleep), and S3011 (reflection) overlap. The license restricts competing use. | Source-available | 2026-09-28 |
| [StyleCop.Analyzers](https://github.com/DotNetAnalyzers/StyleCopAnalyzers) | Roslyn pack | none | Style only. | MIT / Apache-2.0 | 2023-12-20 |
| [ErrorProne.NET](https://github.com/SergeyTeplyakov/ErrorProne.NET) | Roslyn pack | partial | Ignored results and exception mistakes. | MIT | 2025-07-08 |
| [IDisposableAnalyzers](https://github.com/DotNetAnalyzers/IDisposableAnalyzers) | Roslyn pack | partial | Ownership of disposables. | MIT | 2024-06-19 |
| [VS Threading Analyzers](https://github.com/microsoft/vs-threading) | Roslyn pack | partial | VSTHRD110 covers an ignored `Task`. | MIT | 2026-06-22 |
| [xunit.analyzers](https://xunit.net/xunit.analyzers/rules/) | Test analyzer | partial | Skips, blocking calls, and assertion use. | Apache-2.0 | 2026-10-09 |
| [NUnit.Analyzers](https://docs.nunit.org/articles/nunit-analyzers/NUnit-Analyzers.html) | Test analyzer | partial | NUnit2009 is the same check as part of RUG1009. | MIT | 2026-09-12 |
| [MSTest.Analyzers](https://learn.microsoft.com/en-us/dotnet/core/testing/mstest-analyzers/overview) | Test analyzer | partial | MSTEST0032 finds assertions that are always true. | MIT | 2026-10-07 |
| [FluentAssertions.Analyzers](https://www.nuget.org/packages/FluentAssertions.Analyzers/) | Test analyzer | partial | It rewrites assertions to make them clearer. It does not judge if a test has value. | MIT | 2024-10-07 |
| [InspectCode](https://www.jetbrains.com/help/rider/InspectCode.html) | Unused code | partial | Command line, writes SARIF. | Proprietary, free CLI | 2026-10-01 |
| [NDepend](https://www.ndepend.com/docs/detect-and-remove-dead-code) | Unused code | partial | Transitive dead code, baselines. | Proprietary | 2026-06-01 |
| [dotnet-unused](https://github.com/mkokkerametla/dotnet-unused) | Unused code | partial | Roslyn, JSON output. It fixes imports only. | MIT | 2026-10-08 |
| [endjin/deadcode](https://github.com/endjin/deadcode) | Unused code | partial | Runtime traces. Code that a trace does not show is not proven unused. | Apache-2.0 | 2026-06-25 |
| [CodeAnalysisMCP](https://github.com/trite/CodeAnalysisMCP) | Unused code | partial | Unused members, exposed to agents. | MIT | 2025-11-20 |
| [NDepend.MCP.Server](https://github.com/ndepend/NDepend.MCP.Server) | Unused code | partial | Needs the NDepend license. | MIT / proprietary | 2026-02-26 |
| [Oxlint Jest/Vitest rules](https://oxc.rs/docs/guide/usage/linter/rules.html) | Other language | partial | `expect-expect`, disabled and focused tests. | MIT | 2026-10-05 |
| [Ruff pytest rules](https://docs.astral.sh/ruff/rules/pytest-raises-too-broad/) | Other language | partial | PT010, PT011, PT012, PT015. | MIT | 2026-10-09 |
| [Factory linter article](https://factory.com/news/using-linters-to-direct-agents) | Agent lint | partial | Lint feedback for agents. It also asks for more structure. | Article | 2025-09-05 |
| [agent-slop-lint](https://github.com/JordanGunn/agent-slop-lint) | Agent lint | partial | Metric thresholds, C# included. Not semantic. | Apache-2.0 | 2026-05-05 |
| [AgentLint](https://github.com/mauhpr/agentlint) | Agent lint | partial | Pre-write hook, finds weakened tests. | MIT | 2026-10-08 |
| [NoSlop](https://github.com/Blakeolson21/no-slop) | Agent lint | partial | Model review of diffs. Not deterministic. | MIT | 2026-09-05 |
| [tsDetect](https://github.com/TestSmells/TestSmellDetector) | Research | partial | Labeled corpus and a precision method that we can reuse. | GPL-3.0 | 2022-06-14 |
| [JNose](https://github.com/arieslab/jnose) | Research | partial | Smells plus coverage. The license file and the README do not agree. | GPL-3.0 | 2026-06-27 |
| [PyNose](https://github.com/JetBrains-Research/PyNose) | Research | partial | Fixes that delete redundant assertions. | Apache-2.0 | 2021-12-13 |
| [pgrun CLI](https://github.com/pgrundev/pgrun-cli) | Isolated state | partial | `pgrun branch create <project> --name <n> --wait` prints `DATABASE_URL`. A future `env` connector can wrap this command. | MIT CLI, hosted service | 2026-09-17 |
| [Neon branching](https://neon.com/blog/test-your-database-without-mocks) | Isolated state | partial | One branch per test run. | Hosted | unknown |
| [Supabase branching](https://supabase.com/docs/guides/deployment/branching) | Isolated state | partial | One environment per branch. | Hosted | unknown |
| [Testcontainers .NET](https://github.com/testcontainers/testcontainers-dotnet) | Isolated state | partial | Disposable containers. | MIT | 2026-10-09 |
| [dotnet test / MTP](https://learn.microsoft.com/en-us/dotnet/core/tools/dotnet-test-mtp) | Runner | partial | `--max-parallel-test-modules`. It does not isolate the database or the files. | MIT | 2026-10-07 |
| [dotnet-affected](https://github.com/leonardochaia/dotnet-affected) | Runner | partial | Selects the projects that a change affects. B12 can use it to make `projects.txt`. | MIT | 2026-10-07 |
| [dotnet-test-shard](https://github.com/WonderForgeLabs/dotnet-test-shard) | Runner | partial | Divides the tests across CI jobs. | MIT | 2026-04-20 |
| [NCrunch](https://www.ncrunch.net/documentation/concepts_engine-modes) | Runner | partial | Runs only the tests that a change affects. Distributed workers. | Proprietary | 2026-08-19 |
| [Coverlet](https://github.com/coverlet-coverage/coverlet) | Runner | partial | Coverage input for T3. | MIT | 2026-09-27 |

## Reuse, do not rebuild

A profile turns these rules on. We do not write them again. When two tools find the same problem, the ratchet counts it once.

- Unused code: IDE0004, IDE0005, IDE0051, IDE0052, IDE0059, IDE0060, IDE0079, IDE0080, CA1812, MA0182.
- Tasks and disposal: CS4014, VSTHRD110, IDISP001/004/005/007/011/016. RUG0009 covers only cases that these rules miss.
- Exceptions and reflection: CA1031, S3011, S2221, S2486.
- Test smells: S2699, S2701, xUnit1004/1025/1031/2001/2021, NUnit2007/2009, MSTEST0032, TUnitAssertions0002/0005/0006. xUnit1004 also reports skips that have a reason, so it is not the same as RUG1002.
- Namespaces: IDE0130 and CA1050 (already in the `recommended` profile).
- `if` nesting: Roslynator RCS1208 is near RUG0013. If a project already uses Roslynator, turn RUG0013 off.
- Proof: Coverlet, Stryker.NET (optional T4 evidence), dotnet-affected for project selection.
- JS/TS and Python: oxlint and ruff, through `findings` connectors.

## Gaps that no checked tool covers

1. Semantic C# evidence at owned boundaries: mock-echo provenance (RUG1005) and an expected value that comes from the subject (RUG1009, beyond NUnit2009).
2. The T0-T4 memory contract.
3. A batch that is accepted only when the proof stays green. OpenClaw documents this as agent instructions. It is not a tool.
4. Each parallel shard result bound to its exact deletion batch (B12).
5. Connectors activated by the references that a project already has (`rug.connector.*`).

Agent hook feedback (Ultracite, aislop), aggregation across languages (aislop), and isolated parallel state (pgrun, TUnit, Testcontainers) already exist. We do not claim these as new.

## Position

A process alone is not an advantage. OpenClaw publishes its R/F/C/D process as a free skill, and an agent can skip any step of it. Our advantage is that the tool enforces the process.

```mermaid
quadrantChart
  title Where each tool sits
  x-axis One language --> Many languages
  y-axis Advice to agent --> Enforced gate
  quadrant-1 Broad and enforced
  quadrant-2 Our target
  quadrant-3 Advice only
  quadrant-4 Broad, shallow
  OpenClaw test-audit: [0.35, 0.15]
  Ultracite: [0.45, 0.55]
  aislop: [0.85, 0.5]
  Roslynator: [0.15, 0.6]
  rug-csharp-lint: [0.12, 0.9]
```

1. **Enforced, not advised.** A finding is a build error. The ratchet blocks a new finding. A deletion batch is accepted only when the proof stays green.
2. **Deep in one language.** Roslyn symbols find what text checks cannot, for example a mock that returns its own setup (RUG1005).
3. **Fit to our stack.** Unity and SpacetimeDB connectors serve our own C# game code first. We are the first users, so the feedback is fast.
4. **Small.** We turn on existing rules and do not write them again.
5. **Labeled data.** Keep markers and accepted batches show which findings were correct. This data comes from our repositories, so a competitor cannot copy it.

Each feature alone can be copied. aislop can add Roslyn rules, and Ultracite can add a ledger. The advantage is the enforced loop on a stack that we use every day.

## Not verified

- No tool was installed or run. Precision, memory use, and output stability were not measured.
- The 40k-line account and the 400k-line OpenClaw total have no primary source.
- These dates are not confirmed: xNose release, Neon, Supabase. The pgrun date is for the CLI, not for the hosted service.
- Some GitHub queries were rate limited. Those cells say `unknown`.
