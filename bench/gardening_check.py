"""Exercise the gardening prototype with SARIF from a real compiler build."""
from collections import Counter
import copy
import json
import os
from pathlib import Path
import re
import subprocess
import sys
from xml.sax.saxutils import escape

from gardening import FINGERPRINT, LEGACY_FINGERPRINT


ROOT = Path(__file__).resolve().parent
FIXTURE = ROOT / "codefix-probe/Fixtures/OracleCases.cs"
EXTRA_TEST = """
    [Fact]
    public void AnotherTestWithTheSameAssertion()
    {
        var actual = Read();
        var expected = actual;
        Assert.Equal(expected, actual);
    }
"""


def verify(work, analyzer, probe_output, dotnet):
    def prepare(checkout, *, include_profile=True):
        checkout.mkdir()
        (checkout / "global.json").write_bytes((ROOT.parent / "global.json").read_bytes())
        references = "\n".join(
            f'<Reference Include="{name}"><HintPath>{escape(str(probe_output / (name + ".dll")))}</HintPath></Reference>'
            for name in ("xunit.assert", "xunit.core")
        )
        profile = (
            '<GlobalAnalyzerConfigFiles Include="RugScan.Profile.globalconfig" '
            'Condition="Exists(\'RugScan.Profile.globalconfig\')" />'
        )
        if include_profile:
            profile += '<GlobalAnalyzerConfigFiles Include="RugScan.Tests.globalconfig" />'
        (checkout / "Probe.csproj").write_text(
            f'<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup><TargetFramework>net10.0</TargetFramework>'
            f'<Nullable>enable</Nullable></PropertyGroup><ItemGroup>{references}'
            f'<Analyzer Include="{escape(str(analyzer))}"/>{profile}</ItemGroup></Project>', encoding="utf-8"
        )
        dotnet("restore", "--disable-build-servers", cwd=checkout)

    def compile_report(
        checkout, source, label, *, severity="warning",
        path_overrides="[*.cs]\ndotnet_diagnostic.RUG0011.severity = warning\n", status=0, assembly="Probe",
    ):
        (checkout / "RugScan.Tests.globalconfig").write_text(
            f"is_global = true\nglobal_level = 20\ndotnet_diagnostic.RUG1009.severity = {severity}\n", encoding="utf-8"
        )
        (checkout / ".editorconfig").write_text(
            "root = true\n" + path_overrides, encoding="utf-8"
        )
        (checkout / "Oracle #.cs").write_text(source, encoding="utf-8")
        report = checkout / f"{label}.sarif"
        dotnet("build", "--no-restore", "--no-incremental", "--disable-build-servers",
               f"-p:ErrorLog={report.name}%2Cversion=2.1", f"-p:AssemblyName={assembly}",
               "--verbosity", "quiet", cwd=checkout, status=status)
        return report

    def check(report, checkout, status, baseline=None):
        command = [sys.executable, "-B", ROOT / "gardening.py", report, "--root", checkout]
        if baseline is not None:
            command.extend(("--baseline", baseline))
        result = subprocess.run(command, capture_output=True, text=True, encoding="utf-8",
                                env=dict(os.environ, PYTHONIOENCODING="ascii"))
        assert result.returncode == status, (report.name, result.returncode, result.stderr)
        if status == 2:
            assert not result.stdout, result.stdout
            return result.stderr
        return json.loads(result.stdout)

    original = work / "original"
    moved = work / "moved"
    ordinary = work / "ordinary"
    prepare(original)
    prepare(moved)
    prepare(ordinary, include_profile=False)
    source = FIXTURE.read_text(encoding="utf-8")
    expected_count = 4
    justification = "Retained because the buffer holds \u2265 1 entry."
    unselected = compile_report(ordinary, source, "unselected")
    first = compile_report(original, source, "first")
    ordinary_results = json.loads(unselected.read_text(encoding="utf-8"))["runs"][0]["results"]
    first_results = json.loads(first.read_text(encoding="utf-8"))["runs"][0]["results"]
    profile_rules = {"RUG0001", "RUG1009"}
    ordinary_counts = Counter(result["ruleId"] for result in ordinary_results if result["ruleId"] in profile_rules)
    selected_counts = Counter(result["ruleId"] for result in first_results if result["ruleId"] in profile_rules)
    assert ordinary_counts == {"RUG0001": 1}, ordinary_counts
    assert selected_counts == {"RUG0001": 1, "RUG1009": expected_count}, selected_counts
    requests = [
        result["locations"][0]["physicalLocation"]["region"]["startLine"]
        for result in first_results
        if result["ruleId"] == "RUG0011"
    ]
    assert requests == [i for i, row in enumerate(source.splitlines(), 1) if "Expect RUG0011" in row], requests
    reviewed = check(first, original, 1)
    results = reviewed["runs"][0]["results"]
    assert len(results) == expected_count and all(result["baselineState"] == "new" for result in results)
    for result in results:
        result["suppressions"] = [{
            "kind": "external", "status": "accepted", "justification": justification
        }]
    baseline = work / "reviewed.sarif"
    baseline.write_text(json.dumps(reviewed), encoding="utf-8")
    legacy = copy.deepcopy(reviewed)
    for result in legacy["runs"][0]["results"]:
        result["fingerprints"][LEGACY_FINGERPRINT] = result["fingerprints"].pop(FINGERPRINT)
    legacy_baseline = work / "legacy-reviewed.sarif"
    legacy_baseline.write_text(json.dumps(legacy), encoding="utf-8")
    assert "v1 reviews require a rebuild and a new review" in check(first, original, 2, legacy_baseline)

    shifted_source = "// Unrelated comment in a different checkout.\n" + source
    shifted = compile_report(moved, shifted_source, "shifted")
    shifted_results = check(shifted, moved, 0, baseline)["runs"][0]["results"]
    assert len(shifted_results) == expected_count
    assert all(result["baselineState"] == "unchanged" for result in shifted_results)
    for result in shifted_results:
        reason, = result["suppressions"]
        assert reason["justification"] == justification
        location, = result["locations"]
        assert location["physicalLocation"]["artifactLocation"]["uri"] == "Oracle%20%23.cs"

    def evidence(result):
        return result["properties"]["customProperties"]

    reference, = (evidence(result) for result in shifted_results if evidence(result)["testSymbol"].endswith(".UsesSameLocal"))
    for label, old, replacement, field in (
        ("rebound", "= EqualityTests.FirstSource;", "= EqualityTests.SecondSource;", "originDeclaration"),
        ("substituted", "= System.Int32;", "= System.Int64;", "originBinding"),
    ):
        rebound = compile_report(moved, shifted_source.replace(old, replacement), label)
        rebound_results = check(rebound, moved, 1, baseline)["runs"][0]["results"]
        changed, = (result for result in rebound_results if result["baselineState"] == "new")
        assert evidence(changed)["testSymbol"] == reference["testSymbol"]
        assert evidence(changed)["origin"] == reference["origin"]
        assert evidence(changed)[field] != reference[field]
        assert not changed["suppressions"]

    reassembled = compile_report(moved, shifted_source, "reassembled", assembly="Reassembled")
    reassembled_results = check(reassembled, moved, 1, baseline)["runs"][0]["results"]
    assert len(reassembled_results) == expected_count
    assert all(result["baselineState"] == "new" and "Reassembled" in evidence(result)["originAssembly"]
               for result in reassembled_results)

    indirect_source = shifted_source.replace(
        "        var actual = await ReadAsync();\n        var expected = actual;",
        "        var pending = ReadAsync();\n        var actual = await pending;\n        var expected = actual;", 1,
    )
    indirect = compile_report(moved, indirect_source, "indirect")
    unresolved_review = check(indirect, moved, 1, baseline)
    unresolved_origin, = (result for result in unresolved_review["runs"][0]["results"]
                          if result["baselineState"] == "new")
    assert evidence(unresolved_origin)["testSymbol"].endswith(".UsesAwaitedCopy")
    assert "originDeclaration" not in evidence(unresolved_origin)
    unresolved_origin["suppressions"] = [{"kind": "external", "status": "accepted", "justification": justification}]
    unresolved_baseline = work / "unresolved-reviewed.sarif"
    unresolved_baseline.write_text(json.dumps(unresolved_review), encoding="utf-8")
    assert "cannot approve an unresolved RUG1009 origin" in check(indirect, moved, 2, unresolved_baseline)

    ordinary_run, = json.loads(unselected.read_text(encoding="utf-8"))["runs"]
    other_invocation, = ordinary_run["invocations"]
    for name, path in (("merged-current", shifted), ("merged-baseline", baseline)):
        merged = json.loads(path.read_text(encoding="utf-8"))
        run, = merged["runs"]
        run["invocations"].append(other_invocation)
        mixed_path = moved / f"{name}.sarif"
        mixed_path.write_text(json.dumps(merged), encoding="utf-8")
        current, reviewed_baseline = (mixed_path, baseline) if path == shifted else (shifted, mixed_path)
        assert "expected one compiler invocation" in check(current, moved, 2, reviewed_baseline)

    added_source = shifted_source.rstrip().removesuffix("}") + EXTRA_TEST + "}\n"
    added = compile_report(moved, added_source, "added")
    new, = (result for result in check(added, moved, 1, baseline)["runs"][0]["results"]
            if result["baselineState"] == "new")
    assert "AnotherTestWithTheSameAssertion" in new["properties"]["customProperties"]["testSymbol"]

    oracle = "        Assert.Equal(expected, actual); // Expect RUG1009"
    suppressed_source = added_source.replace(
        oracle, f"#pragma warning disable RUG1009 // The wrapper covers this behavior.\n{oracle}\n"
                "#pragma warning restore RUG1009", 1,
    )
    attribute_reason = "The runtime wrapper keeps this check."
    annotation = ("    [System.Diagnostics.CodeAnalysis.UnconditionalSuppressMessage(\n"
                  f'        "Testing", "RUG1009", Justification = "{attribute_reason}")]\n')
    added_method = "    public void AnotherTestWithTheSameAssertion()"
    suppressed_source = suppressed_source.replace(added_method, annotation + added_method)
    suppressed = compile_report(moved, suppressed_source, "source-suppressed")
    suppressed_ledger = check(suppressed, moved, 1, baseline)
    suppressed_results = suppressed_ledger["runs"][0]["results"]
    new, = (result for result in suppressed_results if result["baselineState"] == "new")
    source_suppression, = new["suppressions"]
    assert source_suppression["kind"] == "inSource"
    assert source_suppression["justification"] == attribute_reason
    with_pragma, = (result for result in suppressed_results
                    if result["properties"]["customProperties"]["testSymbol"].endswith(".UsesCopy"))
    assert with_pragma["baselineState"] == "unchanged"
    assert [item["kind"] for item in with_pragma["suppressions"]] == ["inSource", "external"]
    preserved_baseline = work / "reviewed-with-source-evidence.sarif"
    reviewed_with_source = copy.deepcopy(suppressed_ledger)
    for result in reviewed_with_source["runs"][0]["results"]:
        for suppression in result["suppressions"]:
            if suppression["kind"] == "inSource":
                suppression["status"] = "accepted"
    preserved_baseline.write_text(json.dumps(reviewed_with_source), encoding="utf-8")
    assert check(suppressed, moved, 1, preserved_baseline) == suppressed_ledger

    ambiguous = json.loads(shifted.read_text(encoding="utf-8"))
    duplicate = ambiguous["runs"][0]["results"]
    duplicate.append(copy.deepcopy(next(result for result in duplicate if result["ruleId"] == "RUG1009")))
    duplicate_path = moved / "ambiguous.sarif"
    duplicate_path.write_text(json.dumps(ambiguous), encoding="utf-8")
    ambiguous_review = check(duplicate_path, moved, 1, baseline)
    unresolved = [result for result in ambiguous_review["runs"][0]["results"]
                  if result["baselineState"] == "new"]
    assert len(unresolved) == 2
    unresolved[0]["suppressions"] = [{
        "kind": "external", "status": "accepted", "justification": justification
    }]
    ambiguous_baseline = work / "ambiguous-reviewed.sarif"
    ambiguous_baseline.write_text(json.dumps(ambiguous_review), encoding="utf-8")
    assert "ambiguous reviewed fingerprint" in check(shifted, moved, 2, ambiguous_baseline)
    unresolved[1]["fingerprints"][FINGERPRINT] = "0" * 64
    ambiguous_baseline.write_text(json.dumps(ambiguous_review), encoding="utf-8")
    assert "stale fingerprint" in check(shifted, moved, 2, ambiguous_baseline)

    fixed = re.sub(r"Assert\.Equal\((?:actual: )?(\w+), (?:expected: )?\w+\); // Expect RUG1009",
                   r"Assert.Equal(1, \1);", source)
    clean = compile_report(moved, fixed, "clean")
    assert not check(clean, moved, 0, baseline)["runs"][0]["results"]
    disabled = compile_report(moved, fixed, "disabled", severity="none")
    assert "enable RUG1009" in check(disabled, moved, 2, baseline)
    file_disabled = compile_report(
        moved, shifted_source, "file-disabled",
        path_overrides="\n[Oracle*.cs]\ndotnet_diagnostic.RUG1009.severity = none\n",
    )
    assert "enable RUG1009" in check(file_disabled, moved, 2, baseline)

    results[0]["suppressions"][0]["justification"] = " "
    baseline.write_text(json.dumps(reviewed), encoding="utf-8")
    assert "require an external review and a reason" in check(first, original, 2, baseline)
    print("MSBuild scoped the testing profile to the selected project and preserved RUG0001 in both builds.")
    print("The gardening ledger preserved reviewed findings and failed closed on new or malformed input.")

    profiles = ROOT.parent / "analyzers" / "profiles"
    profile_source = source + '\npublic static class ProfileBoundary { public static dynamic Value => ""; }\n'
    expected_profiles = {
        "recommended": (1, {("RUG0001", "warning"), ("RUG0003", "error")}),
        "strict": (1, {("RUG0001", "error"), ("RUG0003", "error")}),
        "audit": (0, {(rule, "note") for rule in ("RUG0001", "RUG0003", "RUG0011", "RUG1009")}),
        "legacy": (0, {("RUG0001", "warning")}),
    }
    selected_profile = ordinary / "RugScan.Profile.globalconfig"
    for name, (status, expected) in expected_profiles.items():
        selected_profile.write_bytes((profiles / f"{name}.globalconfig").read_bytes())
        report = compile_report(ordinary, profile_source, name, path_overrides="", status=status)
        run, = json.loads(report.read_text(encoding="utf-8-sig"))["runs"]
        levels = {(result["ruleId"], result["level"]) for result in run["results"] if result["ruleId"].startswith("RUG")}
        assert levels == expected, (name, levels)

    selected_profile.write_bytes((profiles / "strict.globalconfig").read_bytes())
    local_override = compile_report(
        ordinary, source, "local-override",
        path_overrides="[Oracle*.cs]\ndotnet_diagnostic.RUG0001.severity = none\n",
    )
    run, = json.loads(local_override.read_text(encoding="utf-8-sig"))["runs"]
    assert not any(result["ruleId"].startswith("RUG") for result in run["results"])

    (original / "RugScan.Profile.globalconfig").write_bytes((profiles / "recommended.globalconfig").read_bytes())
    combined = compile_report(original, source, "profile-with-tests", path_overrides="")
    combined_findings = check(combined, original, 1)["runs"][0]["results"]
    assert len(combined_findings) == expected_count
    print("MSBuild verified all four severity profiles, file overrides, and the opt-in xUnit profile.")
