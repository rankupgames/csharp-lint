#!/usr/bin/env python3
"""Check diagnostic parity or measure editor-to-diagnostic round trips over stdio."""
import argparse
import json
import math
import re
import statistics
import subprocess
import tempfile
import time
from pathlib import Path


class Client:
    def __init__(self, scanner, cwd, *args):
        self.process = subprocess.Popen([scanner, "--lsp", *args], cwd=cwd,
                                        stdin=subprocess.PIPE, stdout=subprocess.PIPE)

    def __enter__(self):
        try:
            capabilities = self.request(1, "initialize", {"capabilities": {}})["capabilities"]
            assert capabilities["textDocumentSync"] == {"openClose": True, "change": 2}
            assert capabilities["positionEncoding"] == "utf-16"
            self.send("initialized", {})
        except BaseException:
            self.process.kill()
            self.process.wait()
            raise
        return self

    def __exit__(self, exc_type, *_):
        try:
            if exc_type is None:
                assert self.request(2, "shutdown", None) is None
                self.send("exit", None)
                assert self.process.wait(timeout=10) == 0
            else:
                self.process.kill()
                self.process.wait()
        finally:
            self.process.stdin.close()
            self.process.stdout.close()

    def send(self, method, params, **fields):
        message = json.dumps({"jsonrpc": "2.0", "method": method, "params": params, **fields},
                             ensure_ascii=False).encode()
        self.process.stdin.write(f"Content-Length: {len(message)}\r\n\r\n".encode() + message)
        self.process.stdin.flush()

    def receive(self):
        headers = {}
        while True:
            line = self.process.stdout.readline()
            if line == b"\r\n":
                break
            if not line:
                raise RuntimeError("LSP closed stdout before the expected response")
            name, value = line.split(b":", 1)
            headers[name.lower()] = value.strip()
        return json.loads(self.process.stdout.read(int(headers[b"content-length"])))

    def request(self, identifier, method, params):
        self.send(method, params, id=identifier)
        message = self.receive()
        assert message["id"] == identifier, message
        return message["result"]

    def open(self, path, text, version=1):
        self.send("textDocument/didOpen", {
            "textDocument": {"uri": path.as_uri(), "languageId": "csharp", "version": version, "text": text}
        })
        return self.diagnostics(path, version)

    def change(self, path, version, *changes):
        self.send("textDocument/didChange", {
            "textDocument": {"uri": path.as_uri(), "version": version}, "contentChanges": changes
        })

    def diagnostics(self, path, version=None):
        message = self.receive()
        assert message["method"] == "textDocument/publishDiagnostics", message
        params = message["params"]
        assert params["uri"] == path.as_uri() and params.get("version") == version, params
        rows = []
        for diagnostic in params["diagnostics"]:
            assert diagnostic["severity"] == 2 and diagnostic["source"] == "rug-scan", diagnostic
            start = diagnostic["range"]["start"]
            rows.append((start["line"] + 1, start["character"] + 1, diagnostic["code"], diagnostic["message"]))
        return rows

    def close(self, path):
        self.send("textDocument/didClose", {"textDocument": {"uri": path.as_uri()}})
        assert not self.diagnostics(path)


def cli(scanner, cwd, path, *args):
    output = subprocess.check_output([scanner, *args, path], cwd=cwd, stderr=subprocess.PIPE)
    return finding_rows(output.decode().splitlines())


def finding_rows(lines):
    rows = []
    for row in lines:
        match = re.search(r"\((\d+),(\d+)\): warning (RUG\d+): (.*)$", row)
        assert match, row
        line, column, code, message = match.groups()
        rows.append((int(line), int(column), code, message))
    return rows


def span(line, start, end):
    return {"start": {"line": line, "character": start}, "end": {"line": line, "character": end}}


def editor_rows(text, rows):
    # C# counts these Unicode separators as line breaks. LSP positions count CR and LF.
    lines = re.split(r"(\r\n|[\r\n\x85\u2028\u2029])", text)
    result = []
    line_offset = column_offset = 0
    for index, line in enumerate(lines[1::2]):
        if line in ("\r", "\n", "\r\n"):
            column_offset = 0
        else:
            line_offset += 1
            column_offset += len(lines[index * 2].encode("utf-16-le")) // 2 + 1
        result.append((line_offset, column_offset))
    return [(line - skipped, column + extra, code, message) for line, column, code, message in rows
            for skipped, extra in [result[line - 2] if line > 1 else (0, 0)]]


def verify(scanner, root, unity, reference=None):
    fixtures = sorted((root / "fixtures/cases").glob("*.cs"))
    expected = {path: cli(scanner, root, path) for path in fixtures}
    with Client(scanner, root) as client:
        for path, replacement in zip(fixtures, fixtures[1:] + fixtures[:1]):
            text = path.read_bytes().decode("utf-8-sig")
            assert client.open(path, text) == editor_rows(text, expected[path]), path
            lines = re.split(r"\r\n|\r|\n", text)
            end = {"line": len(lines) - 1, "character": len(lines[-1].encode("utf-16-le")) // 2}
            updated = replacement.read_bytes().decode("utf-8-sig")
            client.change(path, 2, {"range": {"start": {"line": 0, "character": 0}, "end": end},
                                    "text": updated})
            assert client.diagnostics(path, 2) == editor_rows(updated, expected[replacement]), (path, replacement)
            client.close(path)

        # The disk path is absent, so diagnostics must use the unsaved buffer and its configuration.
        path = root / "Unsaved # edit.cs"
        content = ('class E { string Value = "😀"; [Fact] void A() { Browser.Equal(1, 2); } '
                   '[Fact] void B() { Thread.Sleep(1); } }\r\n')
        malformed = content.replace("class E {", "class E { void Broken() { Assert }")
        rows = client.open(path, malformed)
        assert [row[2] for row in rows] == ["RUG1001", "RUG1003"], rows
        assert rows[0][:2] == (1, len(malformed[:malformed.index("B()")].encode("utf-16-le")) // 2 + 1)
        needle = malformed.index("Thread.Sleep(1);")
        start = len(malformed[:needle].encode("utf-16-le")) // 2
        client.change(path, 2, {"range": span(0, start, start + len("Thread.Sleep(1);")), "text": "Assert.Pass();"},
                      {"range": span(1, 0, 0), "text": "// second edit\r\n"})
        assert not client.diagnostics(path, 2)
        client.change(path, 1, {"text": malformed})
        client.change(path, 3, {"text": content})
        assert [row[2] for row in client.diagnostics(path, 3)] == ["RUG1001", "RUG1003"]
        client.close(path)

        legacy = (root / "fixtures/cases/LegacyUnionIdentifier.cs").read_text()
        incomplete = legacy.rstrip().removesuffix("}")
        assert not client.open(path, incomplete)
        client.change(path, 2, {"text": legacy})
        assert [row[2] for row in client.diagnostics(path, 2)] == ["RUG1001", "RUG1003"]
        incomplete_union = legacy.replace("Sleep(1); return", "Sleep(1) return")
        client.change(path, 3, {"text": incomplete_union})
        assert not client.diagnostics(path, 3)
        client.close(path)

        conditional = "#define ON\n#if ON\nclass C { [Fact] void Test() {} }\n#endif\n"
        assert len(client.open(path, conditional)) == 1
        client.change(path, 2, {"range": span(0, 8, 10), "text": "OFF"})
        assert not client.diagnostics(path, 2)
        client.change(path, 3, {"range": span(1, 4, 6), "text": "OFF"})
        assert len(client.diagnostics(path, 3)) == 1
        client.close(path)

        assert len(client.open(path, conditional)) == 1
        client.change(path, 2, {"range": span(100, 0, 1), "text": "X"})
        assert not client.diagnostics(path, 2)
        client.change(path, 3, {"range": span(0, 8, 10), "text": "ON"})
        assert len(client.open(path, conditional, version=4)) == 1
        client.close(path)

    with tempfile.TemporaryDirectory() as directory:
        config = Path(directory) / "assertions.json"
        config.write_text('{"assertions":["Browser._missing"]}', encoding="utf-8")
        path = root / "Unfinished Call.cs"
        prefix = "class C { [Fact] void Waits() { "
        with Client(scanner, root, "--config", config) as client:
            assert [row[2] for row in client.open(path, prefix + "Thread.Sleep(1")] == ["RUG1001", "RUG1003"]
            client.change(path, 2, {"text": prefix + "Browser."})
            assert [row[2] for row in client.diagnostics(path, 2)] == ["RUG1001"]
            client.change(path, 3, {"text": prefix + "Browser._missing(); } }"})
            assert not client.diagnostics(path, 3)
            client.change(path, 4, {"text": prefix + "Thread.Sleep(\n1; Run(); } }"})
            assert [row[2] for row in client.diagnostics(path, 4)] == ["RUG1001", "RUG1003"]
            client.change(path, 5, {"text": incomplete_union})
            assert not client.diagnostics(path, 5)
            client.close(path)

    responses = unity / "CompilerResponses"
    with Client(scanner, unity, "--unity-rsp-dir", responses) as client:
        for name in ("Editor Tests.cs", "Player.cs"):
            path = unity / "Assets" / name
            assert client.open(path, path.read_text()) == cli(scanner, unity, path, "--unity-rsp-dir", responses)
            client.close(path)
    print("Stdio diagnostics matched CLI fixtures, unsaved buffers, versioned edits, and Unity defines.", flush=True)
    if reference:
        replay(scanner, reference, root, fixtures)


def replay(scanner, reference, root, fixtures):
    config = json.loads((root / ".rugscan.json").read_text(encoding="utf-8"))
    count = 0
    with subprocess.Popen([reference, "--buffer-stdin"], stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE, text=True, encoding="utf-8") as oracle, Client(scanner, root) as client:
        for path in fixtures:
            source = path.read_bytes().decode("utf-8-sig")
            punctuation = [match.start() for match in re.finditer(r"[;{}.)]", source)]
            prefixes = sorted({1, len(source), *(offset + 1 for offset in punctuation)})
            for offsets, deletion in ((prefixes, False), (punctuation, True)):
                for version, offset in enumerate(offsets, 1):
                    text = source[:offset] + source[offset + 1:] if deletion else source[:offset]
                    oracle.stdin.write(json.dumps(dict(config=config, source=text, defines=[])) + "\n")
                    oracle.stdin.flush()
                    expected = editor_rows(text, finding_rows(json.loads(oracle.stdout.readline())))
                    if version == 1:
                        actual = client.open(path, text, version)
                    else:
                        client.change(path, version, {"text": text})
                        actual = client.diagnostics(path, version)
                    assert actual == expected, (path.name, deletion, offset, actual, expected)
                    count += 1
                if offsets:
                    client.close(path)
        oracle.stdin.close()
        assert oracle.wait(timeout=10) == 0
    print(f"Native editor diagnostics matched Roslyn in {count:,} fixture buffers.", flush=True)


def metrics(samples):
    ordered = sorted(samples)
    return {"p50_ms": round(statistics.median(ordered), 3),
            "p95_ms": round(ordered[math.ceil(len(ordered) * 0.95) - 1], 3),
            "p99_ms": round(ordered[math.ceil(len(ordered) * 0.99) - 1], 3)}


def benchmark_edits(scanner, root, path, prefix, tail, expected, runs, args, *, ranged):
    line = len(re.findall(r"\r\n|[\r\n]", prefix))
    text = prefix + tail + "\n"
    with Client(scanner, root, *args) as client:
        assert client.open(path, text) == expected
        edits = []
        for iteration in range(runs + 10):
            add = iteration % 2 == 0
            suffix = "x" if add else ""
            if ranged:
                change = {"range": span(line, len(tail), len(tail) + int(not add)), "text": suffix}
            else:
                change = {"text": prefix + tail + suffix + "\n"}
            version = iteration + 2
            start = time.perf_counter_ns()
            client.change(path, version, change)
            assert client.diagnostics(path, version) == expected
            if iteration >= 10:
                edits.append((time.perf_counter_ns() - start) / 1e6)
        client.close(path)
        result = metrics(edits)
        status = Path(f"/proc/{client.process.pid}/status")
        if status.is_file():
            match = re.search(r"^VmHWM:\s+(\d+) kB$", status.read_text(), re.MULTILINE)
            if match:
                result["peak_rss_kib"] = int(match[1])
        return result


def benchmark(scanner, files, runs, args):
    with tempfile.TemporaryDirectory(prefix="rug-lsp-bench-") as directory:
        root = Path(directory)
        for original in files:
            path = root / original.name
            source = original.read_bytes().decode("utf-8-sig")
            prefix = source.rstrip("\r\n") + "\n"
            tail = "// rug benchmark"
            text = prefix + tail + "\n"
            path.write_bytes(text.encode())
            expected = editor_rows(text, cli(scanner, root, path, *args))
            starts, saved = [], []
            for _ in range(min(10, runs)):
                start = time.perf_counter_ns()
                with Client(scanner, root, *args) as client:
                    assert client.open(path, text) == expected
                    starts.append((time.perf_counter_ns() - start) / 1e6)
            ranged_edits = benchmark_edits(scanner, root, path, prefix, tail, expected, runs, args, ranged=True)
            full_edits = benchmark_edits(scanner, root, path, prefix, tail, expected, runs, args, ranged=False)
            for _ in range(min(10, runs)):
                start = time.perf_counter_ns()
                assert editor_rows(text, cli(scanner, root, path, *args)) == expected
                saved.append((time.perf_counter_ns() - start) / 1e6)
            print(json.dumps({"file": original.name, "bytes": len(text.encode()), "findings": len(expected),
                              "open": metrics(starts), "open_samples": len(starts),
                              "edits": ranged_edits, "full_edits": full_edits, "edit_samples": runs,
                              "saved_cli": metrics(saved), "saved_samples": len(saved)}), flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("scanner", type=Path)
    parser.add_argument("files", nargs="*", type=Path)
    parser.add_argument("--runs", type=int, default=50)
    parser.add_argument("--verify", nargs=2, type=Path, metavar=("CONSUMER", "UNITY"))
    parser.add_argument("--reference", type=Path, help="Compare fixture edits with the reference scanner during verification")
    parser.add_argument("--pure", action="store_true")
    args = parser.parse_args()
    if args.reference and not args.verify:
        parser.error("--reference requires --verify")
    if args.verify:
        verify(args.scanner.resolve(), *[path.resolve() for path in args.verify],
               args.reference.resolve() if args.reference else None)
    elif args.files and args.runs > 0:
        benchmark(args.scanner.resolve(), args.files, args.runs, ["--pure"] if args.pure else [])
    else:
        parser.error("provide C# files and a positive run count, or use --verify")


if __name__ == "__main__":
    main()
