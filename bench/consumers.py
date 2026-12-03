"""Verify C# Lint against committed Uplink Core, Uplink Rapture, and DarkRift sources."""

import argparse
import json
import os
from pathlib import Path
import shlex
import subprocess
import sys
import tempfile

from reports import run
from projects import run as run_project
from source_snapshot import archive_sources


CONSUMERS = {
    "uplink-core": ("Uplink.Core", "Uplink.Core.Tests"),
    "uplink-rapture": ("hosts/uplink-master-service", "hosts/uplink-match-runtime"),
    "DarkRift": ("DarkRift", "DarkRift.Client", "DarkRift.Server", "DarkRift.ContractTests"),
}
PROJECTS = {
    "uplink-core": ("Uplink.Core.Tests/Uplink.Core.Tests.csproj", {}),
    "uplink-rapture": ("sdk/packages/uplink-sdk-managed/Uplink.Sdk.csproj", {}),
    "DarkRift": ("DarkRift.ContractTests/DarkRift.ContractTests.csproj",
                 {"DRBuildMode": "coreonly", "SkipCopyToBuild": "true"}),
}


def verify_consumer(scanner, reference, repo, paths, root, dotnet, feed):
    revision = subprocess.check_output(
        ["git", "-C", repo, "rev-parse", "--verify", "refs/remotes/origin/main^{commit}"], text=True
    ).strip()
    print(f"{repo.name} {revision}", flush=True)
    archive_sources(repo, revision, root, paths if dotnet is None else ())
    missing = [path for path in paths if not (root / path).is_dir()]
    if missing:
        raise RuntimeError(f"Missing selected source directories in {repo.name} {revision}: {missing}")

    compare = Path(__file__).resolve().with_name("compare.sh")
    subprocess.run(["bash", compare, shlex.quote(str(reference)), scanner, "--runs", "1", *paths],
                   cwd=root, check=True)
    cache = root / "syntax-cache.json"
    reports = {}
    for format in ("json", "sarif"):
        args = ("--format", format)
        baseline = run(scanner, root, *args, *paths)
        assert run(scanner, root, *args, "--cache", cache, *paths, threads=4) == baseline, (repo.name, format)
        assert run(scanner, root, *args, "--cache", cache, *paths) == baseline, (repo.name, format)
        reports[format] = json.loads(baseline)
    json_findings = reports["json"]["findings"]
    sarif_findings = reports["sarif"]["runs"][0]["results"]
    assert [(item["ruleId"], item["fingerprint"]) for item in json_findings] == [
        (item["ruleId"], item["partialFingerprints"]["primaryLocationLineHash"]) for item in sarif_findings
    ], repo.name
    print(f"{repo.name}: {len(json_findings)} findings agree in JSON and SARIF", flush=True)
    if dotnet is not None:
        verify_project(scanner, dotnet, repo.name, root, feed)


def checked(command, root, env, label):
    process = subprocess.run(command, cwd=root, env=env, capture_output=True)
    if process.returncode != 0:
        lines = (process.stdout + process.stderr).decode(errors="replace").splitlines()
        errors = [line for line in lines if "error" in line.lower()]
        details = "\n".join((errors or lines)[-15:])
        raise RuntimeError(f"{label}\n{details}")


def verify_project(scanner, dotnet, name, root, feed):
    project, properties = PROJECTS[name]
    work = root / "rug-verification"
    work.mkdir()
    repository = Path(__file__).resolve().parents[1]
    (root / "global.json").write_bytes((repository / "global.json").read_bytes())
    env = dict(os.environ, **properties, DOTNET_CLI_TELEMETRY_OPTOUT="1",
               DOTNET_GENERATE_ASPNET_CERTIFICATE="false", DOTNET_CLI_HOME=str(work / "home"),
               NUGET_PACKAGES=str(work / "packages"), XDG_CACHE_HOME=str(work / "cache"),
               PATH=f"{dotnet.parent}{os.pathsep}{os.environ['PATH']}")
    command = [dotnet, "restore", project, "--disable-build-servers", "-p:Configuration=Release"]
    if name == "uplink-core":
        command.append(f"-p:RestoreAdditionalProjectSources={feed}")
    checked(command, root, env, f"{name}: restore failed for {project}")
    if name == "DarkRift":
        for package in ("DarkRift", "DarkRift.Client", "DarkRift.Server"):
            checked([dotnet, "pack", f"{package}/{package}.csproj", "--configuration", "Release",
                     "--no-restore", "--disable-build-servers", "--output", feed],
                    root, env, f"DarkRift: could not build {package} for the local consumer feed")
    arguments = ("--project", project, "--configuration", "Release", "--format", "json")
    cold, cold_stats = run_project(scanner, root, env, *arguments)
    warm, warm_stats = run_project(scanner, root, env, *arguments)
    uncached, _ = run_project(scanner, root, env, *arguments, "--no-cache")
    assert cold == warm == uncached, name
    report = json.loads(cold)
    assert report["schemaVersion"] == 2 and report["buildContexts"] and report["rules"], name
    print(f"{name}: {project} reports {len(report['findings'])} semantic findings "
          f"in {len(report['buildContexts'])} build contexts. Cold: {cold_stats[1]} misses. "
          f"Repeat: {warm_stats[0]} hits and {warm_stats[2]} bypasses.", flush=True)


def main(scanner, reference, repositories, dotnet):
    scanner, reference, repositories = (Path(arg).resolve(strict=True) for arg in (scanner, reference, repositories))
    if dotnet is not None:
        dotnet = Path(dotnet).absolute()
    failures = []
    order = ("DarkRift", "uplink-core", "uplink-rapture") if dotnet else CONSUMERS
    with tempfile.TemporaryDirectory(prefix="rug-consumers-") as temporary:
        root = Path(temporary)
        feed = root / "packages"
        feed.mkdir()
        for name in order:
            snapshot = root / name
            snapshot.mkdir()
            try:
                verify_consumer(scanner, reference, repositories / name, CONSUMERS[name], snapshot, dotnet, feed)
            except (AssertionError, OSError, RuntimeError, subprocess.CalledProcessError) as error:
                print(str(error), file=sys.stderr, flush=True)
                failures.append(name)
    if failures:
        raise SystemExit("Consumer checks failed for " + ", ".join(failures))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("scanner")
    parser.add_argument("reference")
    parser.add_argument("repositories_directory")
    parser.add_argument("--dotnet", help="Also scan each consumer project using the pinned C# Lint SDK")
    options = parser.parse_args()
    main(options.scanner, options.reference, options.repositories_directory, options.dotnet)
