#!/usr/bin/env python3
"""Compare one Roslyn SARIF 2.1.0 build with its reviewed RUG1009 baseline."""
import argparse
from collections import Counter
from hashlib import sha256
import json
from pathlib import Path
import sys
from urllib.parse import quote, urlsplit
from urllib.request import url2pathname


RULE = "RUG1009"
FINGERPRINT = "rugTestEvidence/v2"
LEGACY_FINGERPRINT = "rugTestEvidence/v1"
LOAD_FAILURES = {"AD0001", "AD0002", "CS8032", "CS8033", "CS8034", "CS9057"}


def read_log(path):
    log = json.loads(path.read_text(encoding="utf-8-sig"))
    if log["version"] != "2.1.0" or not isinstance(log["runs"], list) or len(log["runs"]) != 1:
        raise ValueError(f"{path}: expected one SARIF 2.1.0 build")
    run, = log["runs"]
    if not isinstance(run["results"], list):
        raise ValueError(f"{path}: expected a result list")
    return log, run


def confirm_rule_ran(run):
    descriptors = run["tool"]["driver"]["rules"]
    if not any(rule["id"] == RULE for rule in descriptors):
        raise ValueError(f"{RULE} is missing from the compiler log")
    invocations = run.get("invocations")
    if not isinstance(invocations, list) or len(invocations) != 1:
        raise ValueError("expected one compiler invocation")
    invocation, = invocations
    if invocation["executionSuccessful"] is not True:
        raise ValueError("compiler log records an unsuccessful invocation")
    overrides = [
        entry["configuration"]
        for entry in invocation.get("ruleConfigurationOverrides", [])
        if entry["descriptor"]["id"] == RULE
    ]
    if not overrides or any(entry.get("enabled", True) is not True or entry.get("level") not in ("warning", "error")
                            for entry in overrides):
        raise ValueError(f"enable {RULE} as a warning or error across the pilot project")

    for result in run["results"]:
        if result["ruleId"] in LOAD_FAILURES or (result["ruleId"] != RULE and result.get("level") == "error"):
            raise ValueError(f"compiler or analyzer failure {result['ruleId']}")


def location_uri(artifact, root):
    uri = urlsplit(artifact["uri"])
    if uri.scheme not in ("", "file") or uri.netloc or uri.query or uri.fragment or "uriBaseId" in artifact:
        raise ValueError("expected a local artifact URI without a base ID")
    path = Path(url2pathname(uri.path))
    if not uri.path or (uri.scheme == "file") != path.is_absolute():
        raise ValueError("expected a relative path or an absolute file URI")
    return quote((root / path).resolve().relative_to(root).as_posix(), safe="/")


def finding_identity(result, root):
    location, = result["locations"]
    physical = location["physicalLocation"]
    uri = location_uri(physical["artifactLocation"], root)
    custom = result["properties"]["customProperties"]
    if custom.get("originEvidenceVersion") != "2":
        raise ValueError(f"{uri}: rebuild the compiler report with RUG1009 origin evidence v2")
    evidence = [custom[field] for field in ("testSymbol", "origin", "assertion")]
    if any(not isinstance(item, str) or not item.strip() for item in evidence):
        raise ValueError(f"incomplete {RULE} evidence in {uri}")
    binding = [custom.get(field) for field in ("originDeclaration", "originAssembly", "originBinding")]
    reviewable = any(item is not None for item in binding)
    if reviewable and any(not isinstance(item, str) or not item.strip() for item in binding):
        raise ValueError(f"incomplete {RULE} origin binding in {uri}")
    data = json.dumps([FINGERPRINT, RULE, uri, *evidence, *binding], ensure_ascii=False, separators=(",", ":")).encode()
    return uri, sha256(data).hexdigest(), reviewable


def accepted_findings(path, root):
    if path is None:
        return {}
    _, run = read_log(path)
    confirm_rule_ran(run)
    accepted = {}
    occurrences = Counter()
    for result in run["results"]:
        if result["ruleId"] != RULE:
            raise ValueError(f"{path}: expected only {RULE} findings")
        fingerprints = result.get("fingerprints", {})
        if FINGERPRINT not in fingerprints and LEGACY_FINGERPRINT in fingerprints:
            raise ValueError(f"{path}: v1 reviews require a rebuild and a new review")
        uri, key, reviewable = finding_identity(result, root)
        if fingerprints.get(FINGERPRINT) != key:
            raise ValueError(f"{path}: stale fingerprint for {uri}")
        occurrences[key] += 1
        approvals = [
            item for item in result.get("suppressions", [])
            if item.get("status") == "accepted" and item.get("kind") != "inSource"
        ]
        if not approvals:
            continue
        approval, = approvals
        reason = approval["justification"]
        if approval["kind"] != "external" or not isinstance(reason, str) or not reason.strip():
            raise ValueError(f"{path}: accepted findings require an external review and a reason")
        if not reviewable:
            raise ValueError(f"{path}: cannot approve an unresolved {RULE} origin in {uri}")
        accepted[key] = approval
    for key in accepted:
        if occurrences[key] != 1:
            raise ValueError(f"{path}: ambiguous reviewed fingerprint {key}")
    return accepted


def ledger(report, baseline, root):
    log, run = read_log(report)
    confirm_rule_ran(run)
    accepted = accepted_findings(baseline, root)
    findings = [(result, *finding_identity(result, root)) for result in run["results"] if result["ruleId"] == RULE]
    occurrences = Counter(key for _, _, key, _ in findings)
    new_count = 0
    run["results"] = []
    for result, uri, key, reviewable in findings:
        location, = result["locations"]
        location["physicalLocation"]["artifactLocation"] = {"uri": uri}
        result.setdefault("fingerprints", {})[FINGERPRINT] = key
        review = accepted.get(key) if reviewable and occurrences[key] == 1 else None
        result["baselineState"] = "unchanged" if review is not None else "new"
        result["suppressions"] = [
            item for item in result.get("suppressions", []) if item.get("kind") == "inSource"
        ]
        if review is not None:
            result["suppressions"].append(review)
        new_count += review is None
        run["results"].append(result)
    return log, new_count


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("report", type=Path)
    parser.add_argument("--root", type=Path, required=True)
    parser.add_argument("--baseline", type=Path)
    args = parser.parse_args()
    try:
        root = args.root.resolve(strict=True)
        if not root.is_dir():
            raise ValueError(f"{root}: expected a checkout directory")
        log, new_count = ledger(args.report, args.baseline, root)
    except (OSError, ValueError, TypeError, KeyError, AttributeError, IndexError) as error:
        print(f"gardening: {error}", file=sys.stderr)
        return 2
    print(json.dumps(log, indent=2))
    print(f"{new_count} new {RULE} findings", file=sys.stderr)
    return int(new_count != 0)


if __name__ == "__main__":
    raise SystemExit(main())
