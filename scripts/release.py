"""Build and verify a rug-scan release candidate."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import shlex
import shutil
import subprocess
import tarfile
import tempfile
from urllib.request import urlopen
import zipfile


ROOT = Path(__file__).resolve().parents[1]
WINDOWS = os.name == "nt"
SUFFIX = ".exe" if WINDOWS else ""
RID = "win-x64" if WINDOWS else "linux-x64"
SDK_SHA512 = {
    "linux-x64": "577d0eb17fec33d029104c5c63a1ab0accc3e28776274abef2218dbac5af18d2109b5406d26b31d76f5c245215e3ba0926a94c20246c672c41847c9e1eb1dc50",
    "win-x64": "330ddd2665b43cd2e428216a0d8ea1ac7bb19b5434fdc530e62010dc3b52823a620bf95489d628e1ed6f5122401793ee4887cca4a019122361a1231497f632ee",
}
WINDOWS_TARGET = "x86_64-pc-windows-gnullvm"
MINGW_TAG = "20261117"
MINGW_SHA256 = "e7a15a49a2ea95e9f3d8a9d0cfabe5052a4b10fb4777cc54de5a8c27b64bb701"
CORPORA = {
    "dotnet/roslyn": "98b902d22362d3fe1eb01b492328d605f1ceeb05",
    "bitwarden/server": "8730608ccf14daaabb1e4117f374adaeabefc712",
    "abpframework/abp": "365c1b49118348a3684882f728e8ba5fca45293e",
    "dotnet/aspnetcore": "77e4202bed594e8c1063e697b289221e57858bd5",
}
CONFIGURED_TESTS = {
    b"ConfigurableHelper", b"ConfiguredRecovery", b"QualifiedCall", b"BareNameCall",
    b"GenericCall", b"QualifiedChain", b"HelperCall",
}


def command(*args, cwd=ROOT, **options):
    print("+", shlex.join(map(str, args)), flush=True)
    return subprocess.run(args, cwd=cwd, check=True, **options)


def check(condition, message):
    if not condition:
        raise SystemExit(message)


def scan(binary, *args, cwd, status=0):
    result = subprocess.run([binary, *args], cwd=cwd, capture_output=True)
    check(result.returncode == status, f"{binary.name} {args}: expected exit {status}, "
          f"got {result.returncode}\n{result.stderr.decode(errors='replace')}")
    if status == 2:
        check(not result.stdout, f"{binary.name} returned partial findings")
    return result


def verify_install(scanner, reference, workspace):
    consumer = workspace / "consumer"
    shutil.copytree(ROOT / "fixtures/cases", consumer / "fixtures/cases")
    expected = (ROOT / "fixtures/expected.txt").read_bytes().replace(b"\r\n", b"\n")
    for binary, args in ((reference, ("fixtures/cases",)), (scanner, ("--pure",)), (scanner, ())):
        result = scan(binary, *args, cwd=consumer)
        check(result.stdout == expected, f"{binary.name} {args}: default fixture output differs")
    check(re.search(rb"[1-9][0-9]* parse errors sent to Roslyn", result.stderr),
          "Installed CLI did not start the bundled Roslyn fallback")

    configured = b"".join(line for line in expected.splitlines(keepends=True)
                          if not any(b"test '" + name + b"' has no assertion" in line
                                     for name in CONFIGURED_TESTS))
    check(len(expected.splitlines()) - len(configured.splitlines()) == len(CONFIGURED_TESTS),
          "Each configured test must have a default finding")
    cache = consumer / "findings.cache"
    for source in (consumer / "fixtures/cases").iterdir():
        os.utime(source, (946684800, 946684800))
    scan(scanner, "--cache", cache, cwd=consumer)
    check(b"0 parse errors sent to Roslyn" in scan(scanner, "--cache", cache, cwd=consumer).stderr,
          "Default scan did not reuse cache entries")
    settings = consumer / ".rugscan.json"
    shutil.copyfile(ROOT / "fixtures/assertions.json", settings)
    for binary, args in ((reference, ("fixtures/cases",)), (scanner, ("--pure",)),
                         (scanner, ("--cache", cache)), (scanner, ("--cache", cache)), (scanner, ())):
        check(scan(binary, *args, cwd=consumer).stdout == configured,
              f"{binary.name} {args}: configured fixture output differs")

    check(scan(scanner, "--deny-warnings", status=1, cwd=consumer).stdout == configured,
          "CI mode changed finding output")
    clean = consumer / "Clean.cs"
    clean.write_text("internal sealed class Clean {}\n", encoding="utf-8")
    check(not scan(scanner, "--deny-warnings", clean, cwd=consumer).stdout,
          "Clean scan produced findings")
    scan(scanner, "missing.cs", cwd=consumer, status=2)
    for invalid in (b"[]", b'{"assertions":null}', b'{"assertions":[42]}',
                    b'{"assertions":["Browser..Equal"]}', b'{"assertions":[],"assertions":[]}',
                    b'{"unknown":[]}'):
        settings.write_bytes(invalid)
        scan(scanner, cwd=consumer, status=2)
        scan(reference, "fixtures/cases", cwd=consumer, status=2)
    settings.write_text("{}", encoding="utf-8")
    check(scan(scanner, "--cache", cache, cwd=consumer).stdout == expected,
          "Removing configured assertions did not invalidate the cache")

    # Change only the managed payload. A cache hit here would hide a broken fallback.
    assembly = reference.with_suffix(".dll")
    original = assembly.read_bytes()
    try:
        assembly.write_bytes(b"invalid managed assembly")
        scan(scanner, "--cache", cache, cwd=consumer, status=2)
        scan(scanner, cwd=consumer, status=2)
    finally:
        assembly.write_bytes(original)
    check(scan(scanner, "--cache", cache, cwd=consumer).stdout == expected,
          "Restored fallback did not reproduce the baseline")
    print("Installed CLI passed default and configured fixtures, suppression, exit codes, and cache checks.", flush=True)


def compare(scanner, reference, *args, **options):
    return command("bash", "bench/compare.sh", shlex.quote(str(reference)), scanner,
                   "--roslyn", reference, *args, **options)


def verify_benchmarks(scanner, reference, workspace, corpus_root):
    probe = workspace / "mismatch"
    probe.write_text(
        "#!/usr/bin/env bash\nset -e\n"
        '"$RUG_VERIFY_SCANNER" "$@"\n'
        """if [[ " $* " == *" --roslyn "* && ${!#} == "$RUG_VERIFY_PROBE" ]]; then\n"""
        """    echo 'probe.cs(1,1): warning RUG1001: injected mismatch'\nfi\n""",
        encoding="utf-8",
    )
    probe.chmod(0o755)
    corpus = ROOT / "fixtures/cases/TestPolicy.cs"
    environment = dict(os.environ, RUG_VERIFY_SCANNER=str(scanner), RUG_VERIFY_PROBE=str(corpus))
    result = subprocess.run(
        ["bash", "bench/compare.sh", shlex.quote(str(reference)), probe,
         "--roslyn", reference, "--runs", "1", corpus],
        cwd=ROOT, env=environment, capture_output=True,
    )
    check(result.returncode == 1 and b"Hybrid corpus findings differ from Roslyn" in result.stderr,
          f"Parity gate did not reject the deliberate mismatch:\n{result.stderr.decode(errors='replace')}")
    compare(scanner, reference, "--runs", "1", corpus)
    corpus_root.mkdir(parents=True, exist_ok=True)
    for repository, revision in CORPORA.items():
        name = "bitwarden" if repository == "bitwarden/server" else repository.split("/")[-1]
        corpus = corpus_root / name
        if not corpus.exists():
            command("git", "init", "-q", corpus)
            command("git", "fetch", "-q", "--depth", "1", f"https://github.com/{repository}", revision, cwd=corpus)
            command("git", "checkout", "-q", "--detach", "FETCH_HEAD", cwd=corpus)
        head = command("git", "rev-parse", "HEAD", cwd=corpus, stdout=subprocess.PIPE).stdout.decode().strip()
        status = command("git", "status", "--porcelain", "--untracked-files=all", cwd=corpus,
                         stdout=subprocess.PIPE).stdout
        check(head == revision and not status, f"Benchmark corpus {repository} must be clean at {revision}")
        print(f"Benchmark {repository} {head}", flush=True)
        compare(scanner, reference, "--runs", "3", "--config", ROOT / "fixtures/assertions.json", corpus)
        baseline = scan(reference, corpus, cwd=ROOT).stdout.splitlines(keepends=True)
        configured = scan(reference, "--config", ROOT / "fixtures/assertions.json", corpus, cwd=ROOT).stdout
        remaining = set(configured.splitlines(keepends=True))
        removed = set(baseline) - remaining
        check(remaining <= set(baseline) and all(b"): warning RUG1001: " in line for line in removed),
              f"{repository}: assertion config changed findings outside RUG1001 removals")
        print(f"{repository}: config removed {len(removed)} RUG1001 findings", flush=True)


def dotnet_sdk(workspace):
    version = json.loads((ROOT / "global.json").read_text(encoding="utf-8"))["sdk"]["version"]
    installed = shutil.which("dotnet")
    if installed:
        result = subprocess.run([installed, "--version"], cwd=ROOT, capture_output=True)
        if result.returncode == 0 and result.stdout.decode().strip() == version:
            return installed

    extension = "zip" if WINDOWS else "tar.gz"
    archive = workspace / f"dotnet-sdk-{version}-{RID}.{extension}"
    url = f"https://builds.dotnet.microsoft.com/dotnet/Sdk/{version}/{archive.name}"
    print(f"Fetch pinned .NET SDK {version} ({RID})", flush=True)
    download(url, archive, "sha512", SDK_SHA512[RID])
    sdk = workspace / "dotnet"
    sdk.mkdir()
    if WINDOWS:
        with zipfile.ZipFile(archive) as bundle:
            bundle.extractall(sdk)
    else:
        with tarfile.open(archive, "r:gz") as bundle:
            bundle.extractall(sdk, filter="data")
    return sdk / f"dotnet{SUFFIX}"


def download(url, path, algorithm, digest):
    with urlopen(url, timeout=60) as source, path.open("wb") as target:
        shutil.copyfileobj(source, target)
    with path.open("rb") as source:
        check(hashlib.file_digest(source, algorithm).hexdigest() == digest,
              f"Checksum mismatch for {path.name}")


def windows_cross_environment(workspace):
    command("rustup", "target", "add", WINDOWS_TARGET)
    distribution = f"llvm-mingw-{MINGW_TAG}-ucrt-ubuntu-22.04-x86_64"
    archive = workspace / f"{distribution}.tar.xz"
    print(f"Fetch pinned LLVM-MinGW {MINGW_TAG}", flush=True)
    download(f"https://github.com/mstorsjo/llvm-mingw/releases/download/{MINGW_TAG}/{archive.name}",
             archive, "sha256", MINGW_SHA256)
    with tarfile.open(archive, "r:xz") as bundle:
        bundle.extractall(workspace, filter="data")
    tools = workspace / distribution / "bin"
    clang = str(tools / "x86_64-w64-mingw32-clang")
    return {
        **os.environ,
        "CARGO_TARGET_X86_64_PC_WINDOWS_GNULLVM_LINKER": clang,
        "CARGO_TARGET_X86_64_PC_WINDOWS_GNULLVM_RUSTFLAGS": "-C target-feature=+crt-static",
        "CC_x86_64_pc_windows_gnullvm": clang,
        "AR_x86_64_pc_windows_gnullvm": str(tools / "llvm-ar"),
    }


def build_archive(dotnet, workspace, rid, target, *, version=None, environment=None):
    cargo_target = ROOT / "rust/target"
    command("cargo", "build", "--release", "--locked", "--manifest-path", "rust/Cargo.toml",
            "--target", target, "--target-dir", cargo_target, env=environment)
    suffix = ".exe" if rid == "win-x64" else ""
    built = cargo_target / target / "release" / f"rug-scan{suffix}"
    if version is None:
        version = scan(built, "--version", cwd=ROOT).stdout.decode().strip().split()[-1]
    name = f"rug-scan-{version}-{rid}"
    layout = workspace / name
    layout.mkdir()
    shutil.copy2(built, layout)
    project = "csharp/RugScan.csproj"
    # The Linux SDK cannot compile Windows ReadyToRun images.
    ready_to_run = "false" if target == WINDOWS_TARGET else "true"
    publish = ("-p:RuntimeFrameworkVersion=10.0.15", f"-p:PublishReadyToRun={ready_to_run}")
    command(dotnet, "restore", project, "--locked-mode", "-p:SelfContained=true", *publish)
    command(dotnet, "publish", project, "-c", "Release", "-r", rid, "--self-contained", "true",
            "--no-restore", *publish, "-o", layout / "roslyn")
    archive = workspace / f"{name}.tar.gz"
    with tarfile.open(archive, "w:gz") as bundle:
        bundle.add(layout, arcname=name)
    return archive, version


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bench", action="store_true", help="Run the four pinned Linux corpus benchmarks")
    parser.add_argument("--corpora", type=Path, help="Reuse clean checkouts of the pinned corpora")
    parser.add_argument("--build-windows", action="store_true", help="Also cross-build the Windows x64 archive on Linux")
    args = parser.parse_args()
    check(platform.machine().lower() in {"x86_64", "amd64"} and (WINDOWS or platform.system() == "Linux"),
          "Release builds require native Windows x64 or Linux x64")
    check(not args.bench or not WINDOWS, "Corpus benchmarks require Linux")
    check(not args.corpora or args.bench, "--corpora requires --bench")
    check(not args.build_windows or not WINDOWS, "--build-windows requires Linux")
    command("git", "rev-parse", "HEAD")
    command("git", "status", "--short")
    command("cargo", "--version")
    os.environ["DOTNET_CLI_TELEMETRY_OPTOUT"] = "1"
    target = "x86_64-pc-windows-msvc" if WINDOWS else "x86_64-unknown-linux-gnu"
    dist = ROOT / "dist"
    dist.mkdir(exist_ok=True)

    with tempfile.TemporaryDirectory(prefix="rug-release-") as temporary:
        workspace = Path(temporary)
        dotnet = dotnet_sdk(workspace)
        command(dotnet, "--version")
        archive, version = build_archive(dotnet, workspace, RID, target)
        archives = [archive]
        install = workspace / "install"
        install.mkdir()
        with tarfile.open(archive, "r:gz") as bundle:
            bundle.extractall(install, filter="data")
        layout = install / archive.name.removesuffix(".tar.gz")
        scanner = layout / f"rug-scan{SUFFIX}"
        reference = layout / "roslyn" / f"RugScan{SUFFIX}"
        verify_install(scanner, reference, workspace)
        if args.build_windows:
            environment = windows_cross_environment(workspace)
            windows_archive, _ = build_archive(dotnet, workspace, "win-x64", WINDOWS_TARGET,
                                               version=version, environment=environment)
            archives.append(windows_archive)
        if args.bench:
            verify_benchmarks(scanner, reference, workspace,
                              args.corpora.resolve() if args.corpora else workspace / "corpora")
        for archive in archives:
            with archive.open("rb") as archive_file:
                digest = hashlib.file_digest(archive_file, "sha256").hexdigest()
            shutil.copyfile(archive, dist / archive.name)
            (dist / f"{archive.name}.sha256").write_text(f"{digest}  {archive.name}\n", encoding="ascii")
            print(f"{digest}  {archive.name}", flush=True)


if __name__ == "__main__":
    main()
