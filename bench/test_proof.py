"""Run selected xUnit cases from one committed project in an isolated Linux workspace."""

import argparse
from collections import Counter
import os
from pathlib import Path
import re
import select
import shutil
import signal
import subprocess
import sys
import tempfile
from time import monotonic, sleep
import xml.etree.ElementTree as ET

from source_snapshot import archive_sources


TRX = "{http://microsoft.com/schemas/VisualStudio/TeamTest/2010}"


class CleanupError(RuntimeError):
    pass


def group_running(group):
    for process in Path("/proc").iterdir():
        if process.name.isdecimal():
            try:
                stat = (process / "stat").read_text(encoding="utf-8", errors="replace")
            except (FileNotFoundError, ProcessLookupError):
                continue
            fields = stat.rpartition(") ")[2].split()
            if len(fields) < 4:
                continue
            state, _, pgid, session = fields[:4]
            if state not in ("Z", "X") and pgid == session == str(group):
                return True
    return False


def stop_group(group):
    # Keep the session leader unreaped until its group is empty.
    if not group_running(group):
        return False
    for sent in (signal.SIGTERM, signal.SIGKILL):
        try:
            os.killpg(group, sent)
        except ProcessLookupError:
            return True
        deadline = monotonic() + 3
        while group_running(group) and monotonic() < deadline:
            sleep(0.05)
        if not group_running(group):
            return True
    raise CleanupError("test processes are still running after SIGKILL")


def drain_group(group, cancelled):
    deadline = monotonic() + 3
    while not cancelled() and monotonic() < deadline and group_running(group):
        sleep(0.05)


def run_process(command, root, env, cancelled):
    process = subprocess.Popen(command, cwd=root, env=env, stdout=sys.stderr, start_new_session=True)
    try:
        descriptor = os.pidfd_open(process.pid)
        try:
            poller = select.poll()
            poller.register(descriptor, select.POLLIN)
            while not cancelled() and not poller.poll(100):
                pass
        finally:
            os.close(descriptor)
        if not cancelled():
            drain_group(process.pid, cancelled)
    finally:
        try:
            stopped = stop_group(process.pid)
            status = process.wait(timeout=3)
        except (OSError, subprocess.TimeoutExpired) as error:
            raise CleanupError(f"could not confirm test process teardown: {error}") from error
    if stopped and not cancelled():
        raise RuntimeError("the test runner exited with live child processes")
    return status


def validate_trx(path, cases):
    report = ET.parse(path).getroot()
    if report.tag != TRX + "TestRun":
        raise ValueError("expected a VSTest TRX report")
    summary = report.find(TRX + "ResultSummary")
    counters = None if summary is None else summary.find(TRX + "Counters")
    if (
        summary is None
        or summary.get("outcome") not in ("Completed", "Passed")
        or counters is None
        or int(counters.get("failed", "-1")) != 0
        or int(counters.get("passed", "-1")) != len(cases)
    ):
        raise ValueError("TRX counters and outcome must confirm all selected tests passed")
    names = {}
    for test in report.findall(f"./{TRX}TestDefinitions/{TRX}UnitTest"):
        method = test.find(TRX + "TestMethod")
        if method is None or test.get("id") in names:
            raise ValueError("invalid TRX test definition")
        names[test.attrib["id"]] = f"{method.attrib['className']}.{method.attrib['name']}"
    results = report.findall(f"./{TRX}Results/{TRX}UnitTestResult")
    observed = Counter(names[result.attrib["testId"]] for result in results)
    if observed != Counter(cases) or any(result.get("outcome") != "Passed" for result in results):
        raise ValueError("TRX must contain exactly one passing result for each selected test")
    return path.read_bytes()


def proof(args, cancelled):
    project = Path(args.project)
    if project.is_absolute() or ".." in project.parts or project.suffix != ".csproj":
        raise ValueError("--project must name a relative .csproj inside the selected checkout")
    if len(set(args.case)) != len(args.case) or any(not re.fullmatch(r"[\w+]+(?:\.[\w+]+)+", case) for case in args.case):
        raise ValueError("select distinct, fully qualified test method names")
    runner = shutil.which(args.dotnet)
    if runner is None:
        raise ValueError(f"test runner unavailable: {args.dotnet}")
    repo = Path(args.repository).resolve(strict=True)
    revision = subprocess.check_output(
        ["git", "-C", repo, "rev-parse", "--verify", "--end-of-options", f"{args.revision}^{{commit}}"],
        text=True,
    ).strip()
    work = Path(tempfile.mkdtemp(prefix="rug-test-proof-")).resolve()
    remove = True
    try:
        sources, results, scratch = (work / part for part in ("sources", "results", "scratch"))
        for directory in (sources, results, scratch):
            directory.mkdir()
        archive_sources(repo, revision, sources)
        canonical = (sources / project).resolve(strict=True)
        if not canonical.is_relative_to(sources) or not canonical.is_file():
            raise ValueError("test project must be a file inside the isolated source copy")
        report = results / "proof.trx"
        selection = "|".join(f"FullyQualifiedName={case}" for case in args.case)
        command = [Path(runner).resolve(), "test", canonical, "--configuration", "Release",
                   "--disable-build-servers", "--filter", selection, "--results-directory", results,
                   "--logger", "trx;LogFileName=proof.trx", "-p:UseSharedCompilation=false"]
        env = dict(os.environ, DOTNET_CLI_HOME=str(work / "home"), NUGET_PACKAGES=str(work / "packages"),
                   DOTNET_GENERATE_ASPNET_CERTIFICATE="false", DOTNET_CLI_TELEMETRY_OPTOUT="1",
                   DOTNET_CLI_USE_MSBUILD_SERVER="0", MSBUILDDISABLENODEREUSE="1",
                   TMPDIR=str(scratch), TMP=str(scratch), TEMP=str(scratch))
        if args.local_feed is not None:
            feed = Path(args.local_feed).resolve(strict=True)
            if not feed.is_dir():
                raise ValueError("--local-feed must name a directory")
            existing = env.get("RestoreAdditionalProjectSources", "")
            env["RestoreAdditionalProjectSources"] = f"{existing};{feed}" if existing else str(feed)
        command.extend(("--", "RunConfiguration.TreatNoTestsAsError=true"))
        print(f"test proof: {project} at {revision} ({len(args.case)} selected)", file=sys.stderr)
        if cancelled():
            return 1, b""
        status = run_process(command, sources, env, cancelled)
        if status != 0 or cancelled():
            return 1, b""
        return 0, validate_trx(report, args.case)
    except CleanupError as error:
        remove = False
        raise CleanupError(f"{error}; kept {work}") from error
    finally:
        if remove:
            shutil.rmtree(work)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("repository")
    parser.add_argument("--revision", required=True)
    parser.add_argument("--project", required=True)
    parser.add_argument("--case", action="append", required=True)
    parser.add_argument("--dotnet", default="dotnet")
    parser.add_argument("--local-feed")
    if sys.platform != "linux":
        parser.error("isolated test proof requires Linux")
    args = parser.parse_args()
    interrupted = 0

    def cancel(signum, _frame):
        nonlocal interrupted
        interrupted = interrupted or signum

    signal.signal(signal.SIGINT, cancel)
    signal.signal(signal.SIGTERM, cancel)
    try:
        status, data = proof(args, lambda: interrupted)
    except (ValueError, KeyError, ET.ParseError, OSError, RuntimeError, subprocess.SubprocessError) as error:
        print(f"test proof: {error}", file=sys.stderr)
        status, data = 2, b""
    if interrupted:
        print("test proof: canceled", file=sys.stderr)
        return 128 + interrupted
    sys.stdout.buffer.write(data)
    return status


if __name__ == "__main__":
    raise SystemExit(main())
