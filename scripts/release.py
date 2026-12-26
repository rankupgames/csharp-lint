"""Build and verify a rug-scan release."""

import argparse
import gzip
import hashlib
import json
import os
from pathlib import Path
import platform
import shlex
import shutil
import subprocess
import sys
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
    check(set(scanner.parent.iterdir()) == {scanner}, "The archive must contain only the scanner")
    consumer = workspace / "consumer"
    shutil.copytree(ROOT / "fixtures/cases", consumer / "fixtures/cases")
    expected = (ROOT / "fixtures/expected.txt").read_bytes().replace(b"\r\n", b"\n")
    for binary, args in ((reference, ("fixtures/cases",)), (scanner, ())):
        result = scan(binary, *args, cwd=consumer)
        check(result.stdout == expected, f"{binary.name} {args}: default fixture output differs")
    configured = b"".join(line for line in expected.splitlines(keepends=True)
                          if not any(b"test '" + name + b"' has no assertion" in line
                                     for name in CONFIGURED_TESTS))
    check(len(expected.splitlines()) - len(configured.splitlines()) == len(CONFIGURED_TESTS),
          "Each configured test must have a default finding")
    cache = consumer / "findings.cache"
    for source in (consumer / "fixtures/cases").iterdir():
        os.utime(source, (946684800, 946684800))
    scan(scanner, "--cache", cache, cwd=consumer)
    file_count = sum(1 for _ in (consumer / "fixtures/cases").glob("*.cs"))
    warm = scan(scanner, "--cache", cache, cwd=consumer)
    check(warm.stdout == expected and f"{file_count} cached".encode() in warm.stderr,
          "Default scan did not reuse all cache entries")
    settings = consumer / ".rugscan.json"
    shutil.copyfile(ROOT / "fixtures/assertions.json", settings)
    check(scan(reference, "fixtures/cases", cwd=consumer).stdout == configured,
          "Roslyn configured fixture output differs")
    for args, hits in ((("--cache", cache), 0), (("--cache", cache), file_count), ((), 0)):
        result = scan(scanner, *args, cwd=consumer)
        check(result.stdout == configured, f"{scanner.name} {args}: configured fixture output differs")
        check(f", {hits} cached,".encode() in result.stderr,
              f"{scanner.name} {args}: expected {hits} cache hits after the config change")

    edited = consumer / "IncompleteMember.cs"
    original = (consumer / "fixtures/cases/Bom.cs").read_text(encoding="utf-8")
    check(original.count("Missing() =>") == 1, "Bom.cs changed recovery test anchor")
    edited.write_text(original.replace("Missing() =>", "Missing( =>"), encoding="utf-8")
    result = scan(scanner, edited, cwd=consumer)
    check(result.stdout == scan(reference, edited, cwd=consumer).stdout,
          "Ambiguous editor recovery differed from Roslyn")

    policy = (consumer / "fixtures/cases/TestPolicy.cs").read_text(encoding="utf-8")
    member_boundary = "\n\n    [Fact]\n    public void NearbyTest"
    check(policy.count("}" + member_boundary) == 1, "TestPolicy.cs changed recovery test anchor")
    recovery_cases = (
        ("missing conditional parenthesis", "#if false\n#elif (true\nclass C { [Fact] void Waits() => Thread.Sleep(1); }\n#endif\n"),
        ("invalid assignment prefix", "class C { void M(bool b) { if (b) { value = @@ (1 + 2); Run(); } } }"),
        ("missing template type name", "namespace $safeprojectname$ { class $saferootidentifiername$Example "
         "{ void M(bool b) { if (b) { Run(); Other(); } } } }"),
        ("markup after guard", "class C { void M(bool b) { if (b) { Run(); Other(); } code</tag>\n } }"),
        ("missing interior parenthesis", "class C { [Fact] void M() { Thread.Sleep(\n1; Run(); } }"),
        ("missing attribute parenthesis", "using System;\n[assembly: CLSCompliant(false]\n"
         "class C { [Fact] void Waits() { Thread.Sleep(1); } }"),
        ("contextual member at EOF", (consumer / "fixtures/cases/ModernSyntax.cs")
         .read_text(encoding="utf-8").split("await.Value;", 1)[0] + "await."),
        ("truncated switch header", "class C { [Fact] void Waits(int candidate) { switch (candidate)"),
        ("truncated switch label", "class C { [Fact] void M(object value) { switch (value) { case (string Name, int Code)"),
        ("truncated property pattern", "class C { [Fact] void M(object value) { if (value is (string or Node) { Value."),
        ("truncated attributed lambda", "class C { [Fact] void M() { var run = static (input, [MaybeNullWhen(false)"),
        ("truncated field lambda", "class C { Action Handler = () => { if (Ready()) { Run()"),
        ("truncated verbatim string", 'class C { [Fact] void M() { Use(@"unfinished'),
        ("truncated raw string", 'class C { [Fact] void M() { Use("""\n        { text'),
        ("truncated interpolation call", 'class C { void M() { if (a) { Run($"text {nameof(M)'),
        ("truncated array initializer", "class C { [Fact] async Task M() { (await Get(new[] {"),
        ("truncated collection expression", "class C { void M() { if (a) { Run([nameof(M)"),
        ("truncated for header", "class C { [Fact] void M() { for (var i = 0; i < 2;"),
        ("unclosed verbatim interpolation", 'class C { [Fact] void M() { var s = $@"<doc>\n{body\n</doc>";\nAssert.True(true); } }'),
        ("verbatim interpolation format", 'class C { [Fact] void M() { Use($@"<doc name=""T:{name"">'
         '<see cref=""P:Foo.Bar"" /></doc>");\nAssert.True(true); } }'),
        ("namespace method without type helper", "namespace N; [Fact] void M() => Check(); void Check() => Assert.True(true);"),
        ("switch missing opening brace", "class C { [Fact] void M(int value) { switch (value) case 0: break; } Thread.Sleep(1); } }"),
        ("lambda missing opening brace", 'Use((string x) =>\n    return $"{x}";\n});\nclass C { [Fact] void M() => Thread.Sleep(1); }'),
        ("unclosed argument and method", "class C { [Fact] void M() { Thread.Sleep(1;"),
        ("missing separator before escaped attribute", "class C { [Xunit@FactAttribute] void M() { Run(); } }"),
        ("missing inline terminator", 'class C { [Fact] void M() { var text = "😀" Thread.Sleep(100); } }'),
        ("unclosed method before nested type", "class C { [Fact] void Before() { Run();\n"
         "void Check() { Assert.True(true); }\nclass Nested { [Fact] void Fails() => Check(); } }"),
        ("unclosed method before bare member", policy.replace("}" + member_boundary, member_boundary)),
        ("missing terminator before else", "class C { void M() { if (a) Run() else if (b) { if (c) if (d) Run(); } } }"),
        ("unclosed condition before nested if", "class C { void M() { if (a if (b) if (c) Run(); } }"),
        ("unclosed condition before invocation", "class C { void M() { if (a) if (b) if (c Run(); } }"),
        ("truncated lambda argument", "class C { void Wrap(bool ready) { Use((Action)(() => { if (ready) { Run();"),
        ("missing terminator before escaped call", "class C { [Fact] void M() {\n"
         "global::System.Threading.Thread.Sleep()\n@Thread.@Sleep(2);\n} }"),
        ("unterminated contextual invocation", (consumer / "fixtures/cases/ContextualAsync.cs")
         .read_text(encoding="utf-8").replace("Invoke(async: true);", "Invoke(async: true)")),
        ("source-mapped markup", "class C { void M() {\n if (a) if (b) if (c)\n"
         '#line (1,1)-(1,18) "Flow.cshtml"\n@name <p>Hello!</p>\n#line default\n } }'),
        ("conditional host type", "#if ACTIVE\nclass Host\n#else\n#error Missing host define\n#endif\n"
         "{ int field; int Read() => field; class Nested { void M() { if (a) if (b) if (c) Run(); } } }"),
        ("template and real tests", "using X = $saferootprojectname$.SomeType;\nnamespace N {\n"
         "class $saferootidentifiername$Example { [Fact] void Hidden() { Thread.Sleep(1); } }\n"
         "class Real { [Fact] void Visible() { Thread.Sleep(2); } }\n}"),
    )
    # Both CLIs sort by relative path. Keep the fixture name in any parity failure.
    with tempfile.TemporaryDirectory(dir=consumer) as recovery:
        for label, source in recovery_cases:
            (Path(recovery) / f"{label}.cs").write_text(source, encoding="utf-8")
        native = scan(scanner, recovery, cwd=consumer)
        roslyn = scan(reference, recovery, cwd=consumer)
        for result in (native, roslyn):
            check(result.stderr.startswith(f"{len(recovery_cases)} files,".encode()),
                  f"Expected all recovery fixtures to be scanned: {result.stderr!r}")
        check(native.stdout == roslyn.stdout,
              f"Native recovery differed from Roslyn: {native.stdout!r} != {roslyn.stdout!r}")

    for source in ('class C { string M() => $"{((Action)(() => { #if (a) { Run(); } }))}"; }',
                   "class C { void M() { if (a) if (b) if</tag>\n} }"):
        edited.write_text(source, encoding="utf-8")
        actual = scan(scanner, edited, cwd=consumer).stdout
        check(actual and actual == scan(reference, edited, cwd=consumer).stdout,
              "Malformed syntax suppressed a real if warning")
    edited.unlink()

    check(scan(scanner, "--deny-warnings", status=1, cwd=consumer).stdout == configured,
          "CI mode changed finding output")
    clean = consumer / "Clean.cs"
    clean.write_text("internal sealed class TestFactory {}\n", encoding="utf-8")
    clean_result = scan(scanner, "--deny-warnings", clean, cwd=consumer)
    check(not clean_result.stdout and b"1 skipped" in clean_result.stderr,
          "A test-like identifier caused a clean file to be parsed")
    directive_only = consumer / "DirectiveOnly.cs"
    directive_only.write_text(" \t#if !ACTIVE\n<p>Some text</p>\n#endif\n", encoding="utf-8")
    skipped_directive = scan(scanner, "--deny-warnings", directive_only, cwd=consumer)
    check(skipped_directive.stdout == scan(reference, directive_only, cwd=consumer).stdout
          and b"1 skipped" in skipped_directive.stderr,
          "A preprocessor directive with no lint candidates required parsing")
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

    print("Installed CLI passed default and configured fixtures, suppression, exit codes, and cache checks.", flush=True)
    shutil.copyfile(ROOT / "fixtures/assertions.json", settings)
    verify_unity(scanner, reference, workspace, consumer)


def verify_unity(scanner, reference, workspace, consumer):
    project = workspace / "unity"
    assets = project / "Assets"
    assets.mkdir(parents=True)
    responses = project / "CompilerResponses"
    responses.mkdir()
    editor = assets / "Editor Tests.cs"
    editor.write_text("#if UNITY_EDITOR\n" + (ROOT / "fixtures/cases/Recovery.cs").read_text() + "#endif\n",
                      encoding="utf-8")
    player = assets / "Player.cs"
    player.write_text(
        "#undef UNITY_EDITOR\n#if PLAYER_BUILD && !UNITY_EDITOR\n"
        "class Player { void RecoveredShape() { Assert } [UnityTest] void Missing() {} }\n#endif\n",
        encoding="utf-8")
    for path in (editor, player):
        os.utime(path, (946684800, 946684800))
    (assets / "Uncompiled.cs").write_text("class Uncompiled { [UnityTest] void Missing() {} }\n", encoding="utf-8")
    editor_rsp = responses / "Editor.rsp"
    editor_rsp.write_text('-define:UNITY_EDITOR\n"Assets/Editor Tests.cs"\n', encoding="utf-8-sig")
    (responses / "Player.rsp").write_text(
        '-define:UNITY_EDITOR;PLAYER_BUILD\n"/not/a/selected/file.cs"\n"Assets/Player.cs"\n', encoding="utf-8")
    cache = project / "findings.cache"
    args = ("--unity-rsp-dir", responses, "--cache", cache, "Assets")
    expected_editor = scan(reference, "--preprocessor-symbols", "UNITY_EDITOR", editor, cwd=project).stdout
    expected_player = scan(reference, "--preprocessor-symbols", "UNITY_EDITOR,PLAYER_BUILD", player, cwd=project).stdout
    check(expected_editor and expected_player, "Unity fixtures must exercise both define sets")
    first = scan(scanner, *args, cwd=project)
    check(first.stdout == expected_editor + expected_player, "Unity assembly diagnostics differ from Roslyn")
    warm = scan(scanner, *args, cwd=project)
    check(warm.stdout == first.stdout and b"2 cached" in warm.stderr, "Unity cache failed to reuse both files")
    command(sys.executable, ROOT / "bench/lsp.py", scanner, "--verify", consumer, project,
            "--reference", reference, timeout=120)
    scan(scanner, *args, "Pakages", cwd=project, status=2)
    editor_rsp.write_text('"Assets/Editor Tests.cs"\n', encoding="utf-8")
    switched = scan(scanner, *args, cwd=project)
    check(switched.stdout == expected_player and b"1 cached" in switched.stderr,
          "A Unity define change did not invalidate exactly its assembly's file")
    player.write_text(player.read_text().replace("void Missing() {}", "void Missing() { Assert.Pass(); }"),
                      encoding="utf-8")
    edited = scan(scanner, *args, cwd=project)
    check(not edited.stdout and b"1 cached" in edited.stderr, "A Unity source edit invalidated the wrong files")
    editor_rsp.write_text('-define:BAD SYMBOL\n"Assets/Editor Tests.cs"\n', encoding="utf-8")
    scan(scanner, *args, cwd=project, status=2)
    editor_rsp.write_text('-define:UNITY_EDITOR\n"Assets/Player.cs"\n', encoding="utf-8")
    scan(scanner, *args, cwd=project, status=2)
    print("Unity assembly defines, source selection, and selective cache invalidation passed.", flush=True)


def compare(scanner, reference, *args, **options):
    return command("bash", "bench/compare.sh", shlex.quote(str(reference)), scanner, *args, **options)


def verify_benchmarks(scanner, reference, workspace, corpus_root):
    probe = workspace / "mismatch"
    probe.write_text(
        "#!/usr/bin/env bash\nset -e\n"
        '"$RUG_VERIFY_SCANNER" "$@"\n'
        """if [[ ${!#} == "$RUG_VERIFY_PROBE" ]]; then\n"""
        """    echo 'probe.cs(1,1): warning RUG1001: injected mismatch'\nfi\n""",
        encoding="utf-8",
    )
    probe.chmod(0o755)
    corpus = ROOT / "fixtures/cases/TestPolicy.cs"
    environment = dict(os.environ, RUG_VERIFY_SCANNER=str(scanner), RUG_VERIFY_PROBE=str(corpus))
    result = subprocess.run(
        ["bash", "bench/compare.sh", shlex.quote(str(reference)), probe,
         "--runs", "1", corpus],
        cwd=ROOT, env=environment, capture_output=True,
    )
    check(result.returncode == 1 and b"Native corpus findings differ from Roslyn" in result.stderr,
          f"Parity gate did not reject the deliberate mismatch:\n{result.stderr.decode(errors='replace')}")
    compare(scanner, reference, "--runs", "1", corpus)
    corpus_root.mkdir(parents=True, exist_ok=True)
    for repository, revision in CORPORA.items():
        name = "bitwarden" if repository == "bitwarden/server" else repository.split("/")[-1]
        corpus = (corpus_root / name).resolve()
        if not corpus.exists():
            command("git", "init", "-q", corpus)
            command("git", "fetch", "-q", "--depth", "1", f"https://github.com/{repository}", revision, cwd=corpus)
            command("git", "checkout", "-q", "--detach", "FETCH_HEAD", cwd=corpus)
        head = command("git", "rev-parse", "HEAD", cwd=corpus, stdout=subprocess.PIPE).stdout.decode().strip()
        status = command("git", "status", "--porcelain", "--untracked-files=all", cwd=corpus,
                         stdout=subprocess.PIPE).stdout
        check(head == revision and not status, f"Benchmark corpus {repository} must be clean at {revision}")
        print(f"Benchmark {repository} {head}", flush=True)
        baseline = scan(reference, corpus, cwd=ROOT).stdout.splitlines(keepends=True)
        check(baseline, f"No reference findings in pinned corpus {repository}")
        compare(scanner, reference, "--runs", "3", "--config", ROOT / "fixtures/assertions.json", corpus)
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


def build_archive(workspace, rid, target, analyzer, *, version=None, environment=None):
    build_environment = dict(os.environ if environment is None else environment,
                             RUG_SCAN_EMBEDDED_ANALYZER=str(analyzer.resolve()))
    cargo_target = ROOT / (build_environment.get("CARGO_TARGET_DIR") or "rust/target")
    command("cargo", "build", "--release", "--locked", "--manifest-path", "rust/Cargo.toml",
            "--target", target, "--target-dir", cargo_target, env=build_environment)
    suffix = ".exe" if rid == "win-x64" else ""
    built = cargo_target / target / "release" / f"rug-scan{suffix}"
    if version is None:
        version = scan(built, "--version", cwd=ROOT).stdout.decode().strip().split()[-1]
    name = f"rug-scan-{version}-{rid}"
    archive = workspace / f"{name}.tar.gz"
    with archive.open("wb") as output, gzip.GzipFile(filename="", mode="wb", fileobj=output, mtime=0) as compressed:
        with tarfile.open(fileobj=compressed, mode="w") as bundle:
            directory = tarfile.TarInfo(name)
            directory.type = tarfile.DIRTYPE
            directory.mode = 0o755
            bundle.addfile(directory)
            executable = tarfile.TarInfo(f"{name}/{built.name}")
            executable.mode = 0o755
            executable.size = built.stat().st_size
            with built.open("rb") as binary:
                bundle.addfile(executable, binary)
    return archive, version


def build_analyzer(dotnet, workspace):
    project = "analyzers/RugScan.Analyzers.csproj"
    output = workspace / "analyzer"
    command(dotnet, "restore", project, "--locked-mode", "--disable-build-servers")
    command(dotnet, "build", project, "-c", "Release", "--no-restore",
            "--disable-build-servers", "--output", output)
    return output / "RugScan.Analyzers.dll"


def build_reference(dotnet, workspace):
    reference = workspace / "reference"
    project = "reference/roslyn/RugScan.csproj"
    publish = ("--disable-build-servers", "-p:RuntimeFrameworkVersion=10.0.15", "-p:PublishReadyToRun=true")
    command(dotnet, "restore", project, "--locked-mode", "-p:SelfContained=true", *publish)
    command(dotnet, "publish", project, "-c", "Release", "-r", RID, "--self-contained", "true",
            "--no-restore", *publish, "-o", reference)
    return reference / f"RugScan{SUFFIX}"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bench", action="store_true", help="Run the four pinned Linux corpus benchmarks")
    parser.add_argument("--corpora", type=Path, help="Reuse clean checkouts of the pinned corpora")
    parser.add_argument("--build-windows", action="store_true", help="Also cross-build the Windows x64 archive on Linux")
    parser.add_argument("--verify-archive", type=Path, help="Install and verify an existing archive and its SHA-256 file")
    args = parser.parse_args()
    check(platform.machine().lower() in {"x86_64", "amd64"} and (WINDOWS or platform.system() == "Linux"),
          "Release builds require native Windows x64 or Linux x64")
    check(not args.bench or not WINDOWS, "Corpus benchmarks require Linux")
    check(not args.corpora or args.bench, "--corpora requires --bench")
    check(not args.build_windows or not WINDOWS, "--build-windows requires Linux")
    check(not args.verify_archive or not (args.build_windows or args.bench),
          "--verify-archive cannot build another archive or run corpus benchmarks")
    command("git", "rev-parse", "HEAD")
    command("git", "status", "--short")
    os.environ["DOTNET_CLI_TELEMETRY_OPTOUT"] = "1"
    target = "x86_64-pc-windows-msvc" if WINDOWS else "x86_64-unknown-linux-gnu"
    dist = ROOT / "dist"

    with tempfile.TemporaryDirectory(prefix="rug-release-") as temporary:
        workspace = Path(temporary)
        if args.verify_archive:
            archive = args.verify_archive.resolve()
            check(archive.name.startswith("rug-scan-") and archive.name.endswith(f"-{RID}.tar.gz"),
                  f"Expected a rug-scan archive for {RID}")
            checksum = archive.with_name(f"{archive.name}.sha256").read_text(encoding="ascii").strip()
            actual = archive_checksum(archive)
            check(checksum == actual, f"Checksum mismatch for {archive.name}")
            version = archive.name.removeprefix("rug-scan-").removesuffix(f"-{RID}.tar.gz")
            print(actual, flush=True)
        dotnet = dotnet_sdk(workspace)
        command(dotnet, "--version")
        if not args.verify_archive:
            command("cargo", "--version")
            analyzer = build_analyzer(dotnet, workspace)
            archive, version = build_archive(workspace, RID, target, analyzer)
        archives = [archive]
        install = workspace / "install"
        install.mkdir()
        with tarfile.open(archive, "r:gz") as bundle:
            bundle.extractall(install, filter="data")
        layout = install / archive.name.removesuffix(".tar.gz")
        scanner = layout / f"rug-scan{SUFFIX}"
        check(scan(scanner, "--version", cwd=ROOT).stdout.decode().strip() == f"rug-scan {version}",
              f"Scanner version does not match {archive.name}")
        reference = build_reference(dotnet, workspace)
        verify_install(scanner, reference, workspace)
        if not args.verify_archive or b"--format " in scan(scanner, "--help", cwd=ROOT).stdout:
            command(sys.executable, ROOT / "bench/reports.py", scanner)
        else:
            print("Structured report checks skipped: this archive does not advertise --format.", flush=True)
        if b"--project FILE.csproj" in scan(scanner, "--help", cwd=ROOT).stdout:
            sdk_version = json.loads((ROOT / "global.json").read_text(encoding="utf-8"))["sdk"]["version"]
            command(sys.executable, ROOT / "bench/projects.py", scanner, dotnet, sdk_version)
        if args.verify_archive:
            return
        if args.build_windows:
            environment = windows_cross_environment(workspace)
            windows_archive, _ = build_archive(workspace, "win-x64", WINDOWS_TARGET, analyzer,
                                               version=version, environment=environment)
            archives.append(windows_archive)
        if args.bench:
            verify_benchmarks(scanner, reference, workspace,
                              args.corpora.resolve() if args.corpora else workspace / "corpora")
        dist.mkdir(exist_ok=True)
        for archive in archives:
            checksum = archive_checksum(archive)
            shutil.copyfile(archive, dist / archive.name)
            (dist / f"{archive.name}.sha256").write_text(f"{checksum}\n", encoding="ascii")
            print(checksum, flush=True)


def archive_checksum(archive):
    with archive.open("rb") as archive_file:
        digest = hashlib.file_digest(archive_file, "sha256").hexdigest()
    return f"{digest}  {archive.name}"


if __name__ == "__main__":
    main()
