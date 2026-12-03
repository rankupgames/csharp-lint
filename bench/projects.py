"""Verify MSBuild scan selection, structured output, and semantic invalidation."""

import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
from urllib.parse import unquote


def write(path, content):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(content, encoding="utf-8")


def fixture(root, dotnet, env, version):
    if version is None:
        version = subprocess.check_output([dotnet, "--version"], cwd=root, env=env, text=True).strip()
    framework = f"net{version.split('.')[0]}.0"
    write(root / "global.json", json.dumps({"sdk": {"version": version, "rollForward": "disable"}}))
    write(root / "NuGet.Config", """<configuration>
  <packageSources><clear /><add key="nuget.org" value="https://api.nuget.org/v3/index.json" /></packageSources>
</configuration>""")
    write(root / "Library/Library.csproj", f"""<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup><TargetFrameworks>{framework};netstandard2.1</TargetFrameworks></PropertyGroup>
</Project>""")
    write(root / "Library/Api.cs", """[assembly: System.Runtime.CompilerServices.InternalsVisibleTo("Consumer")]
internal static class Api { internal static string Value => "value"; }
""")
    write(root / "Consumer/Consumer.csproj", f"""<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup>
    <TargetFrameworks>{framework};netstandard2.1</TargetFrameworks>
    <RunAnalyzersDuringBuild>false</RunAnalyzersDuringBuild>
    <DefineConstants Condition="'$(TargetFramework)' == '{framework}'">$(DefineConstants);CAST</DefineConstants>
  </PropertyGroup>
  <ItemGroup><ProjectReference Include="../Library/Library.csproj" /></ItemGroup>
</Project>""")
    write(root / "Consumer/Source With # Space.cs", """public static class Consumer
{
#if CAST
    public static string Value() => (string)(object)Api.Value;
#else
    public static object Value() => Api.Value;
#endif
}
""")
    write(root / "Consumer/.editorconfig", """root = true

[*.cs]
dotnet_diagnostic.RUG0001.severity = warning
""")
    write(root / "Consumer.slnx", '<Solution><Project Path="Consumer/Consumer.csproj" /></Solution>')
    write(root / "Consumer.sln", """Microsoft Visual Studio Solution File, Format Version 12.00
Project("{FAE04EC0-301F-11D3-BF4B-00C04F79EFBC}") = "Consumer", "Consumer\\Consumer.csproj", "{8B1144CF-BBC2-4294-A425-1AADECD398BB}"
EndProject
Project("{FAE04EC0-301F-11D3-BF4B-00C04F79EFBC}") = "Library", "Library\\Library.csproj", "{429FADF2-AE38-4353-BF51-568C6E7F25A2}"
EndProject
Global
    GlobalSection(SolutionConfigurationPlatforms) = preSolution
        Inspect|Any CPU = Inspect|Any CPU
    EndGlobalSection
    GlobalSection(ProjectConfigurationPlatforms) = postSolution
        {8B1144CF-BBC2-4294-A425-1AADECD398BB}.Inspect|Any CPU.ActiveCfg = Release|Any CPU
        {8B1144CF-BBC2-4294-A425-1AADECD398BB}.Inspect|Any CPU.Build.0 = Release|Any CPU
        {429FADF2-AE38-4353-BF51-568C6E7F25A2}.Inspect|Any CPU.ActiveCfg = Release|Any CPU
        {429FADF2-AE38-4353-BF51-568C6E7F25A2}.Inspect|Any CPU.Build.0 = Release|Any CPU
    EndGlobalSection
EndGlobal
""")
    command = [dotnet, "restore", "Consumer.slnx", "--configfile", "NuGet.Config", "--disable-build-servers"]
    restore = subprocess.run(command, cwd=root, env=env, capture_output=True)
    assert restore.returncode == 0, (restore.stdout + restore.stderr).decode(errors="replace")
    return framework


def run(scanner, root, env, *args, workers=1, status=0, timings=None):
    process = subprocess.run([scanner, *args], cwd=root, capture_output=True,
                             env=dict(env, RAYON_NUM_THREADS=str(workers)))
    details = process.stderr.decode(errors="replace")
    assert process.returncode == status, details
    if status == 2:
        assert not process.stdout
        return process.stdout, details
    match = re.search(r"(\d+) cached, (\d+) misses, (\d+) bypassed", details)
    assert match, details
    if timings is not None:
        timing = re.search(r"MSBuild (\d+) ms, Roslyn (\d+) ms, total (\d+) ms", details)
        assert timing, details
        timings.append(tuple(map(int, timing.groups())))
    return process.stdout, tuple(map(int, match.groups()))


def verify_generator(scanner, dotnet, root, env, framework):
    write(root / "Generator/Generator.csproj", f"""<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup><TargetFramework>{framework}</TargetFramework></PropertyGroup>
  <ItemGroup><Reference Include="Microsoft.CodeAnalysis" HintPath="$(RoslynTargetsPath)/bincore/Microsoft.CodeAnalysis.dll" /></ItemGroup>
</Project>""")
    write(root / "Generator/Generate.cs", """using Microsoft.CodeAnalysis;
[Generator]
public sealed class Generate : ISourceGenerator
{
    public void Initialize(GeneratorInitializationContext context) { }

    public void Execute(GeneratorExecutionContext context)
    {
        var shape = context.AdditionalFiles[0].GetText(context.CancellationToken)!.ToString().Trim();
        context.AddSource("Generated.g.cs", $"public static class Generated {{ public static {shape} Value => \\"value\\"; }}");
    }
}
""")
    write(root / "GeneratedConsumer/GeneratedConsumer.csproj", f"""<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup><TargetFramework>{framework}</TargetFramework></PropertyGroup>
  <ItemGroup>
    <ProjectReference Include="../Generator/Generator.csproj" OutputItemType="Analyzer" ReferenceOutputAssembly="false" />
    <AdditionalFiles Include="Shape.txt" />
  </ItemGroup>
</Project>""")
    shape = root / "GeneratedConsumer/Shape.txt"
    write(shape, "string")
    write(root / "GeneratedConsumer/Consumer.cs",
          "public static class Consumer { public static string Value() => (string)(object)Generated.Value; }")
    selection = "GeneratedConsumer/GeneratedConsumer.csproj"
    restore = subprocess.run([dotnet, "restore", selection, "--configfile", "NuGet.Config",
                              "--disable-build-servers"], cwd=root, env=env, capture_output=True)
    assert restore.returncode == 0, (restore.stdout + restore.stderr).decode(errors="replace")
    args = ("--project", selection, "--format", "json")
    before, stats = run(scanner, root, env, *args)
    assert stats == (0, 0, 1) and len(json.loads(before)["findings"]) == 1, stats
    write(shape, "object")
    after, stats = run(scanner, root, env, *args)
    assert stats == (0, 0, 1) and not json.loads(after)["findings"], stats


def verify_mapped_evidence(scanner, dotnet, root, env, framework):
    project = "Mapped/Mapped.csproj"
    write(root / project, f"""<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup><TargetFramework>{framework}</TargetFramework></PropertyGroup>
</Project>""")
    write(root / "Mapped/Example.cs", '''public static class Example
{
#line 1 "Chapter.txt"
    public static string Convert(string value) => (string)(object)value;
}
''')
    document = root / "Mapped/Chapter.txt"
    write(document, "Original documentation.\n")
    restore = subprocess.run([dotnet, "restore", project, "--configfile", "NuGet.Config",
                              "--disable-build-servers"], cwd=root, env=env, capture_output=True)
    assert restore.returncode == 0, (restore.stdout + restore.stderr).decode(errors="replace")
    args = ("--project", project, "--format", "json")
    cold, stats = run(scanner, root, env, *args)
    assert stats == (0, 1, 0), stats
    finding, = json.loads(cold)["findings"]
    assert finding["path"] == "Mapped/Chapter.txt"
    assert finding["region"]["startLine"] == 1 and finding["evidence"] == ""
    write(document, "Updated documentation.\n")
    assert run(scanner, root, env, *args) == (cold, (1, 0, 0))
    assert run(scanner, root, env, *args, "--no-cache") == (cold, (0, 0, 1))


def verify_repository_policy(scanner, root, env, framework, finding):
    selection = ("--project", "Consumer/Consumer.csproj", "--framework", framework)
    source = root / finding["path"]
    original = source.read_text(encoding="utf-8")
    baseline = root / ".rug-baseline.json"
    write(baseline, json.dumps({"schemaVersion": 1, "fingerprintVersion": 1, "entries": [{
        "fingerprint": finding["fingerprint"], "ruleId": finding["ruleId"],
        "firstSeenVersion": "1.0.0", "reason": "Review the cast with the adapter owners.",
    }]}))
    gate = ("--deny-warnings", "--baseline", baseline)
    assert not run(scanner, root, env, *selection, *gate)[0]
    release, _ = run(scanner, root, env, *selection, *gate, "--configuration", "Release", "--format", "json", status=1)
    changed, = json.loads(release)["findings"]
    assert changed["fingerprint"] != finding["fingerprint"] and changed["baselineState"] == "new"

    pragma = """#pragma warning disable RUG0001 // Verify the source waiver in the compiler report.
    public static string KeptByPragma() => (string)(object)Api.Value;
#pragma warning restore RUG0001
"""
    write(source, original.replace("#else", pragma + "#else"))
    args = (*selection, *gate, "--format", "sarif", "--show-suppressed")
    cold, stats = run(scanner, root, env, *args)
    assert stats == (0, 1, 0)
    assert run(scanner, root, env, *args) == (cold, (1, 0, 0))
    reviewed, from_source = json.loads(cold)["runs"][0]["results"]
    assert reviewed["baselineState"] == "unchanged"
    assert reviewed["suppressions"][0]["justification"] == "Review the cast with the adapter owners."
    assert from_source["suppressions"][0]["kind"] == "inSource"
    assert from_source["partialFingerprints"] != reviewed["partialFingerprints"]
    assert not run(scanner, root, env, *selection, *gate)[0]

    generated = root / "Consumer/Adapter.g.cs"
    write(generated, "public static class Adapter { public static string Cast() => (string)(object)Api.Value; }\n")
    assert not run(scanner, root, env, *selection, *gate)[0]
    config = root / "Consumer/.editorconfig"
    original_config = config.read_text(encoding="utf-8")
    write(config, original_config + "\n[Adapter.g.cs]\ngenerated_code = false\n")
    audited, _ = run(scanner, root, env, *selection, *gate, "--format", "json", status=1)
    generated_finding, = json.loads(audited)["findings"]
    assert generated_finding["path"] == "Consumer/Adapter.g.cs"
    assert generated_finding["baselineState"] == "new"


def main(scanner, dotnet, version=None):
    scanner = Path(scanner).resolve()
    dotnet = Path(dotnet).absolute()
    with tempfile.TemporaryDirectory(prefix="rug-project-scans-") as tmp:
        root = Path(tmp)
        cache = root / "cache"
        env = dict(os.environ, LOCALAPPDATA=str(cache), XDG_CACHE_HOME=str(cache),
                   DOTNET_CLI_TELEMETRY_OPTOUT="1", DOTNET_GENERATE_ASPNET_CERTIFICATE="false",
                   NUGET_PACKAGES=str(root / "packages"),
                   PATH=f"{dotnet.parent}{os.pathsep}{os.environ['PATH']}")
        framework = fixture(root, dotnet, env, version)
        project = ("--project", "Consumer/Consumer.csproj", "--format", "json")
        cold_times, warm_times, uncached_times = [], [], []
        cold, stats = run(scanner, root, env, *project, timings=cold_times)
        assert stats == (0, 2, 0), stats
        assert run(scanner, root, env, *project, workers=4, timings=warm_times) == (cold, (2, 0, 0))
        assert run(scanner, root, env, *project, "--no-cache", timings=uncached_times) == (cold, (0, 0, 2))
        report = json.loads(cold)
        assert report["schemaVersion"] == 2 and len(report["buildContexts"]) == 2
        assert len(report["findings"]) == 1
        finding = report["findings"][0]
        assert finding["ruleId"] == "RUG0001" and finding["severity"] == "warning"
        assert finding["path"] == "Consumer/Source With # Space.cs"
        assert finding["evidence"].strip() == "public static string Value() => (string)(object)Api.Value;"
        (reported_context,) = [context for context in report["buildContexts"] if context["id"] == finding["buildContextId"]]
        assert reported_context["targetFramework"] == framework and reported_context["configuration"] == "Debug"
        assert run(scanner, root, env, *project, "--deny-warnings", status=1)[0] == cold

        sarif, stats = run(scanner, root, env, "--project", "Consumer/Consumer.csproj", "--format", "sarif")
        assert stats == (2, 0, 0), stats
        run_data, = json.loads(sarif)["runs"]
        assert json.loads(sarif)["version"] == "2.1.0"
        assert run_data["properties"]["buildContexts"] == report["buildContexts"]
        result, = run_data["results"]
        assert result["properties"]["buildContextId"] == finding["buildContextId"]
        assert result["partialFingerprints"]["primaryLocationLineHash"] == finding["fingerprint"]
        location = result["locations"][0]["physicalLocation"]
        assert unquote(location["artifactLocation"]["uri"]) == finding["path"]
        assert location["region"] == finding["region"]

        single, _ = run(scanner, root, env, *project, "--framework", "netstandard2.1")
        assert len(json.loads(single)["buildContexts"]) == 1 and not json.loads(single)["findings"]
        solution = ("--solution", "Consumer.slnx", "--format", "json")
        assert run(scanner, root, env, *solution) == (cold, (0, 2, 0))
        assert run(scanner, root, env, *project, "--clear-cache", timings=cold_times) == (cold, (0, 2, 0))
        assert run(scanner, root, env, *solution, workers=4) == (cold, (2, 0, 0))
        legacy, _ = run(scanner, root, env, "--solution", "Consumer.sln", "--configuration", "Inspect",
                        "--platform", "Any CPU", "--no-cache", "--format", "json")
        assert len(json.loads(legacy)["buildContexts"]) == 4
        assert {item["configuration"] for item in json.loads(legacy)["buildContexts"]} == {"Release"}

        source = root / "Consumer/Source With # Space.cs"
        original_source = source.read_text(encoding="utf-8")
        write(source, "// Unrelated line\n" + original_source)
        moved, stats = run(scanner, root, env, *project)
        assert stats == (0, 2, 0), stats
        moved_finding, = json.loads(moved)["findings"]
        assert moved_finding["fingerprint"] == finding["fingerprint"]
        assert moved_finding["region"]["startLine"] == finding["region"]["startLine"] + 1
        write(source, original_source)
        assert run(scanner, root, env, *project)[0] == cold

        project_file = root / "Consumer/Consumer.csproj"
        original = project_file.read_text(encoding="utf-8")
        write(project_file, original.replace(";CAST", ";CHANGED"))
        changed, stats = run(scanner, root, env, *project)
        assert stats == (1, 1, 0) and not json.loads(changed)["findings"], stats
        assert run(scanner, root, env, *project, "--no-cache")[0] == changed
        write(project_file, original)
        assert run(scanner, root, env, *project)[0] == cold
        api = root / "Library/Api.cs"
        write(api, api.read_text(encoding="utf-8").replace("internal static string Value", "internal static object Value"))
        reference_changed, stats = run(scanner, root, env, *project)
        assert stats == (0, 2, 0) and not json.loads(reference_changed)["findings"], stats
        assert run(scanner, root, env, *project, "--no-cache", timings=uncached_times)[0] == reference_changed
        assert run(scanner, root, env, *project, timings=warm_times) == (reference_changed, (2, 0, 0))

        invalid = [
            ("--framework", framework), ("--solution", "Consumer.slnx", "--framework", framework),
            (*project, "--solution", "Consumer.slnx"), (*project, "--framework", "net1.0"),
            (*project, "--no-cache", "--clear-cache"), (*project, "Consumer"), (*project, "--lsp"),
        ]
        for args in invalid:
            run(scanner, root, env, *args, status=2)
        verify_mapped_evidence(scanner, dotnet, root, env, framework)
        verify_generator(scanner, dotnet, root, env, framework)
        write(api, api.read_text(encoding="utf-8").replace("internal static object Value", "internal static string Value"))
        verify_repository_policy(scanner, root, env, framework, finding)
    print("Project and solution selection, semantic cache, repository policy, and structured report checks passed.")
    print(f"MSBuild, Roslyn, total ms: cold {cold_times}; warm {warm_times}; uncached {uncached_times}.")
    if sys.platform == "linux":
        import resource
        print(f"Peak child RSS: {resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss} KiB.")


if __name__ == "__main__":
    main(*sys.argv[1:])
