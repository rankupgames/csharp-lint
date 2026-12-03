"""Exercise the isolated test runner's failure and process cleanup contracts."""

import os
from pathlib import Path
import re
import select
import signal
import subprocess
import sys
import tempfile
from time import monotonic


ROOT = Path(__file__).resolve().parents[1]
FIXTURE = """#!/usr/bin/env python3
import os
from pathlib import Path
import signal
import sys

mode = os.environ["RUG_PROOF_FIXTURE"]
if mode == "failure":
    sys.exit(19)
if mode == "malformed":
    path = Path(sys.argv[sys.argv.index("--results-directory") + 1]) / "proof.trx"
    path.write_text("<Incomplete")
    sys.exit(0)
if mode in ("skipped", "drain"):
    path = Path(sys.argv[sys.argv.index("--results-directory") + 1]) / "proof.trx"
    outcome = "NotExecuted" if mode == "skipped" else "Passed"
    path.write_text(f'''<TestRun xmlns="http://microsoft.com/schemas/VisualStudio/TeamTest/2010">
      <ResultSummary outcome="Completed"><Counters failed="0" passed="1" /></ResultSummary>
      <TestDefinitions><UnitTest id="test"><TestMethod className="Fixture" name="Selected" /></UnitTest></TestDefinitions>
      <Results><UnitTestResult testId="test" outcome="{outcome}" /></Results>
    </TestRun>''')
    if mode == "skipped":
        sys.exit(0)
    signal.signal(signal.SIGUSR1, lambda *_: sys.exit(0))

signal.signal(signal.SIGTERM, lambda *_: sys.exit(0))
leader = os.getpid()
child = os.fork()
if child and mode == "drain":
    sys.exit(0)
if not child:
    signal.signal(signal.SIGTERM, signal.SIG_IGN)
    print(f"fixture ready {os.getpid()} {leader}", flush=True)
while True:
    signal.pause()
"""


def await_child(process):
    buffer = b""
    deadline = monotonic() + 10
    while (remaining := deadline - monotonic()) > 0:
        ready, _, _ = select.select([process.stderr], [], [], remaining)
        if not ready:
            break
        chunk = os.read(process.stderr.fileno(), 4096)
        if not chunk:
            break
        buffer += chunk
        match = re.search(rb"^fixture ready ([0-9]+) ([0-9]+)$", buffer, re.MULTILINE)
        if match is not None:
            return tuple(map(int, match.groups()))
    raise AssertionError(f"child process did not start: {buffer!r}")


def still_running(pid):
    stat = Path(f"/proc/{pid}/stat")
    return stat.exists() and stat.read_text().rpartition(") ")[2].split()[0] != "Z"


def main():
    with tempfile.TemporaryDirectory(prefix="rug-test-proof-check-") as temporary:
        work = Path(temporary)
        runs = work / "runs"
        runs.mkdir()
        runner = work / "fixture"
        runner.write_text(FIXTURE, encoding="utf-8")
        runner.chmod(0o700)
        env = dict(os.environ, TMPDIR=str(runs))
        command = [sys.executable, "-B", ROOT / "bench/test_proof.py", ROOT,
                   "--revision", "HEAD", "--project", "reference/roslyn/RugScan.csproj",
                   "--case", "Fixture.Selected"]
        checks = [
            (["--dotnet", work / "missing"], "failure", 2, b"test runner unavailable"),
            (["--case", "Fixture.Selected|Other"], "failure", 2, b"fully qualified test method"),
            (["--dotnet", runner], "failure", 1, b""),
            (["--dotnet", runner], "malformed", 2, b"test proof:"),
            (["--dotnet", runner], "skipped", 2, b"exactly one passing result"),
        ]
        for extra, mode, status, message in checks:
            result = subprocess.run([*command, *extra], env=dict(env, RUG_PROOF_FIXTURE=mode),
                                    capture_output=True, timeout=12)
            assert result.returncode == status, (mode, result.returncode, result.stderr)
            assert not result.stdout and message in result.stderr
            assert not any(runs.iterdir()), mode

        def start(mode):
            return subprocess.Popen([*command, "--dotnet", runner], stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                                    env=dict(env, RUG_PROOF_FIXTURE=mode))

        with start("drain") as process:
            try:
                child, leader = await_child(process)
                descriptor = os.pidfd_open(leader)
                try:
                    assert select.select([descriptor], [], [], 2)[0], "fixture leader did not exit"
                finally:
                    os.close(descriptor)
                assert process.poll() is None and still_running(child)
                os.kill(child, signal.SIGUSR1)
                stdout, stderr = process.communicate(timeout=12)
                assert process.returncode == 0 and b'outcome="Passed"' in stdout, stderr
                assert not any(runs.iterdir())
            finally:
                if process.poll() is None:
                    process.terminate()
                    process.communicate(timeout=12)

        with start("cancel") as first, start("cancel") as second:
            try:
                first_child, _ = await_child(first)
                second_child, _ = await_child(second)
                assert len(list(runs.iterdir())) == 2
                first.send_signal(signal.SIGINT)
                stdout, stderr = first.communicate(timeout=12)
                assert first.returncode == 130 and not stdout and b"canceled" in stderr
                assert not still_running(first_child)
                assert second.poll() is None and still_running(second_child)
                assert len(list(runs.iterdir())) == 1
                second.terminate()
                stdout, stderr = second.communicate(timeout=12)
                assert second.returncode == 143 and not stdout and b"canceled" in stderr
                assert not still_running(second_child)
                assert not any(runs.iterdir())
            finally:
                for process in (first, second):
                    if process.poll() is None:
                        process.terminate()
                        process.communicate(timeout=12)
    print("Missing runner, invalid selection, failed runner, and invalid TRX rejected.")
    print("A passed proof waited for its remaining child to exit.")
    print("SIGINT and SIGTERM removed the owned test group and left the concurrent run isolated.")


if __name__ == "__main__":
    main()
