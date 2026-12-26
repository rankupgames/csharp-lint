"""Verify the structured CLI report contract."""

import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
from urllib.parse import unquote

def run(scanner, root, *args, threads=1, status=0, cached=None):
    result = subprocess.run([scanner, *args], cwd=root, capture_output=True,
                            env=dict(os.environ, RAYON_NUM_THREADS=str(threads)))
    assert result.returncode == status, result.stderr.decode(errors="replace")
    if status == 2:
        assert not result.stdout
    if cached is not None:
        assert f", {cached} cached,".encode() in result.stderr, result.stderr
    return result.stdout


def verify_baseline(scanner, root):
    scan = ("--format", "json", "Reviewed.cs")
    source = root / "Reviewed.cs"
    original = b"class Original {\n    [Fact]\n    void Missing() { }\n}\n"
    source.write_bytes(original)
    finding, = json.loads(run(scanner, root, *scan))["findings"]
    entry = {"ruleId": finding["ruleId"], "fingerprint": finding["fingerprint"],
             "firstSeenVersion": "1.0.0", "reason": "Completion is the contract.", "owner": "test maintainers"}
    document = {"schemaVersion": 1, "fingerprintVersion": 1, "entries": [entry]}
    baseline = root / ".rug-baseline.json"
    gate = ("--baseline", baseline, "--deny-warnings")

    def save_baseline(entries):
        baseline.write_text(json.dumps(dict(document, entries=entries)), encoding="utf-8")

    save_baseline([entry])
    source.write_bytes(b"// Unrelated edit\n" + original)
    assert len(json.loads(run(scanner, root, *scan, *gate))["findings"]) == 0
    assert not run(scanner, root, source.name, *gate)
    shown, = json.loads(run(scanner, root, *scan, *gate, "--show-suppressed"))["findings"]
    assert shown["fingerprint"] == entry["fingerprint"] and shown["baselineState"] == "unchanged"
    assert shown["suppressions"] == [{"kind": "external", "status": "accepted", "justification": entry["reason"],
                                      "properties": {"firstSeenVersion": "1.0.0", "owner": entry["owner"]}}]
    assert b"[suppressed by baseline: Completion is the contract.]" in run(
        scanner, root, source.name, *gate, "--show-suppressed")
    source.write_bytes(source.read_bytes() + original.replace(b"Original", b"Duplicate"))
    new = json.loads(run(scanner, root, *scan, *gate, status=1))["findings"]
    assert len(new) == 2 and all(item["baselineState"] == "new" for item in new)
    assert new[0]["fingerprint"] == entry["fingerprint"]

    source.write_bytes(original.replace(b"    [Fact]", b"    // rug-ignore RUG1001: Exercise a no-throw path.\n    [Fact]"))
    assert not json.loads(run(scanner, root, *scan, *gate))["findings"]
    result, = json.loads(run(scanner, root, "--format", "sarif", source.name, *gate, "--show-suppressed"))["runs"][0]["results"]
    assert result["suppressions"] == [{"kind": "inSource", "status": "accepted", "justification": "Exercise a no-throw path."}]
    assert "baselineState" not in result
    source.write_bytes(source.read_bytes().replace(b"{ }", b"{ Assert.True(true); }"))
    assert not json.loads(run(scanner, root, *scan, "--show-suppressed"))["findings"]

    source.write_bytes(original)
    save_baseline([dict(entry, expiresOn="2000-02-29")])
    expired, = json.loads(run(scanner, root, *scan, *gate, status=1))["findings"]
    assert expired["baselineState"] == "new"
    save_baseline([dict(entry, expiresOn="9999-12-31")])
    assert not json.loads(run(scanner, root, *scan, *gate))["findings"]
    for entries in ([entry, entry], [dict(entry, expiresOn="2100-02-29")],
                    [dict(entry, reason=" ")], [dict(entry, fingerprint=entry["fingerprint"].replace(":1", ":2"))],
                    [list(entry.values())]):
        save_baseline(entries)
        run(scanner, root, *scan, *gate, status=2)
    baseline.write_text(json.dumps(dict(document, fingerprintVersion=2)), encoding="utf-8")
    run(scanner, root, *scan, *gate, status=2)
    run(scanner, root, "--lsp", "--show-suppressed", status=2)


def main(scanner):
    fixtures = Path(__file__).resolve().parents[1] / "fixtures" / "cases"
    with tempfile.TemporaryDirectory(prefix="rug-reports-") as temporary:
        root = Path(temporary)
        shutil.copytree(fixtures, root / "src")
        source = root / "src" / "Path With Spaces.cs"
        renamed = source.with_name("Space #%.cs")
        source.rename(renamed)
        source = renamed
        for file in (root / "src").iterdir():
            os.utime(file, (946684800, 946684800))

        text = run(scanner, root, "src")
        assert run(scanner, root, "--format", "text", "src") == text
        json_report = run(scanner, root, "--format", "json", "src")
        sarif_report = run(scanner, root, "--format", "sarif", "src")
        document = json.loads(json_report)
        sarif = json.loads(sarif_report)
        assert document["schemaVersion"] == 1 and sarif["version"] == "2.1.0"
        assert document["columnKind"] == sarif["runs"][0]["columnKind"] == "utf16CodeUnits"
        assert "%SRCROOT%" in sarif["runs"][0]["originalUriBaseIds"]
        findings = document["findings"]
        results = sarif["runs"][0]["results"]
        actual = [f'{f["path"]}({f["region"]["startLine"]},{f["region"]["startColumn"]}): '
                  f'{f["severity"]} {f["ruleId"]}: {f["message"]}' for f in findings]
        assert actual == text.decode().splitlines() and len(results) == len(findings)
        assert len({f["fingerprint"] for f in findings}) == len(findings)
        assert all(rule["help"] for rule in document["rules"])
        for finding, result in zip(findings, results):
            location = result["locations"][0]["physicalLocation"]
            uri = location["artifactLocation"]["uri"]
            assert location["artifactLocation"]["uriBaseId"] == "%SRCROOT%"
            assert unquote(uri) == finding["path"]
            if finding["path"].endswith("Space #%.cs"):
                assert uri.endswith("Space%20%23%25.cs")
            assert result["ruleId"] == finding["ruleId"]
            assert result["level"] == finding["severity"] == "warning"
            assert result["message"]["text"] == finding["message"]
            assert location["region"] == finding["region"]
            assert location["contextRegion"]["snippet"]["text"] == finding["evidence"]
            assert result["partialFingerprints"]["primaryLocationLineHash"] == finding["fingerprint"]

        file_count = sum(1 for _ in (root / "src").glob("*.cs"))
        for format, original in (("json", json_report), ("sarif", sarif_report)):
            assert run(scanner, root, "--format", format, "src", threads=4) == original
            args = ("--format", format, "--cache", "reports.cache", "src")
            # SARIF should reuse the entries written by the JSON scan.
            assert run(scanner, root, *args, cached=0 if format == "json" else file_count) == original
            assert run(scanner, root, *args, threads=4, cached=file_count) == original
            assert run(scanner, root, "--format", format, "--deny-warnings", "src", status=1) == original
            run(scanner, root, "--format", format, "missing.cs", status=2)
        run(scanner, root, "--format", status=2)
        run(scanner, root, "--format", "xml", status=2)
        run(scanner, root, "--format", "json", "--format", "sarif", status=2)
        run(scanner, root, "--lsp", "--format", "sarif", status=2)

        prior = [f for f in findings if f["path"] == "src/Space #%.cs"]
        assert prior
        source.write_bytes(b"// Unrelated line\n" + source.read_bytes())
        moved = json.loads(run(scanner, root, "--format", "json", str(source)))["findings"]
        assert len(moved) == len(prior)
        for old, new in zip(prior, moved):
            assert new["fingerprint"] == old["fingerprint"]
            assert new["region"]["startLine"] == old["region"]["startLine"] + 1

        golden = root / "Fingerprint.cs"
        golden.write_bytes(b"class Smoke {\n    [Fact]\n    void Missing() { }\n}\n")
        expected = {
            "path": "Fingerprint.cs", "ruleId": "RUG1001", "severity": "warning",
            "region": {"startLine": 3, "startColumn": 10},
            "message": "test 'Missing' has no assertion", "evidence": "    void Missing() { }",
            "fingerprint": "e7a107350fbb428b:1",
        }
        assert json.loads(run(scanner, root, "--format", "json", golden.name))["findings"] == [expected]
        if os.name == "nt":
            alias = root / "SRC" / "space #%.cs"
            if alias.is_file() and alias.samefile(source):
                responses = root / "alias-rsp"
                responses.mkdir()
                response = responses / "Same.rsp"
                for format in ("json", "sarif"):
                    arguments = ("--format", format)
                    single = run(scanner, root, *arguments, source)
                    assert run(scanner, root, *arguments, alias) == single
                    assert run(scanner, root, *arguments, alias, source, threads=4) == single
                    response.write_text('"src/Space #%.cs"\n"Other/Stale.cs"\n', encoding="utf-8")
                    assert run(scanner, root, *arguments, "--unity-rsp-dir", responses, alias) == single
                    response.write_text('"src/Space #%.cs"\n', encoding="utf-8")
                    assert run(scanner, root, *arguments, "--unity-rsp-dir", responses, alias.parent) == single
                    response.write_text('"SRC/space #%.cs"\n', encoding="utf-8")
                    assert run(scanner, root, *arguments, "--unity-rsp-dir", responses, source) == single
                    response.write_text('"src/Space #%.cs"\n"src/Deleted/Stale.cs"\n', encoding="utf-8")
                    run(scanner, root, *arguments, "--unity-rsp-dir", responses, alias.parent, status=2)
                    response.write_text('"src/Space #%.cs"\n"SRC/space #%.cs"\n', encoding="utf-8")
                    assert run(scanner, root, *arguments, "--unity-rsp-dir", responses, ".") == single
                (responses / "Different.rsp").write_text('-define:OTHER\n"SRC/space #%.cs"\n', encoding="utf-8")
                run(scanner, root, "--format", "sarif", "--unity-rsp-dir", responses, ".", status=2)

        windows_root = Path(os.environ.get("SystemRoot", "")).anchor
        if os.name == "nt" and windows_root and windows_root.casefold() != golden.anchor.casefold():
            config = fixtures.parent / "assertions.json"
            cross_drive = json.loads(run(scanner, Path(windows_root), "--config", config,
                                         "--format", "sarif", golden))
            result, = cross_drive["runs"][0]["results"]
            location = result["locations"][0]["physicalLocation"]["artifactLocation"]
            assert location == {"uri": golden.as_uri()}
            cross_drive_json = json.loads(run(scanner, Path(windows_root), "--config", config,
                                              "--format", "json", golden))
            finding, = cross_drive_json["findings"]
            assert finding["path"] == golden.as_posix()

        duplicate = golden.read_bytes()
        golden.write_bytes(duplicate + duplicate.replace(b"Smoke", b"Other"))
        repeated = json.loads(run(scanner, root, "--format", "json", golden.name))["findings"]
        fingerprints = [finding["fingerprint"] for finding in repeated]
        assert len(fingerprints) == len(set(fingerprints)) == 2
        golden.write_bytes(b"// Unrelated leading line\n" + golden.read_bytes())
        shifted = json.loads(run(scanner, root, "--format", "json", golden.name))["findings"]
        assert [finding["fingerprint"] for finding in shifted] == fingerprints
        assert [finding["region"]["startLine"] for finding in shifted] == [
            finding["region"]["startLine"] + 1 for finding in repeated
        ]
        shifted_sarif = json.loads(run(scanner, root, "--format", "sarif", golden.name))["runs"][0]["results"]
        assert [result["partialFingerprints"]["primaryLocationLineHash"] for result in shifted_sarif] == fingerprints

        golden.write_bytes(b"class Smoke { }\n")
        assert json.loads(run(scanner, root, "--format", "json", golden.name))["findings"] == []
        assert json.loads(run(scanner, root, "--format", "sarif", golden.name))["runs"][0]["results"] == []

        if sys.platform.startswith("linux"):
            raw = root / os.fsdecode(b"Invalid-\xff.cs")
            valid = root / "Invalid-\ufffd.cs"
            for path in (raw, valid):
                path.write_bytes(b"class Smoke {\n    [Fact]\n    void Missing() { }\n}\n")
            assert run(scanner, root, raw.name) == run(scanner, root, valid.name)
            for format in ("json", "sarif"):
                run(scanner, root, "--format", format, valid.name)
                run(scanner, root, "--format", format, valid.name, raw.name, status=2)
        verify_baseline(scanner, root)
    print("Text, JSON, SARIF, deterministic fingerprints, reviewed baselines, and source suppression checks passed.")


if __name__ == "__main__":
    main(Path(sys.argv[1]).resolve())
