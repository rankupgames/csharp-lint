# rug-csharp-lint

`rug-scan` checks C# for nested conditions, explicit `global::` qualifiers, wrapped lists, and weak tests. Path scans and editor diagnostics run without .NET. The optional Roslyn analyzer runs with the compiler.

## Install

Download the v1.2.0 archive and its matching checksum for your platform. [GitHub release](https://github.com/rankupgames/csharp-lint/releases/tag/v1.2.0)

| Platform | Archive |
|---|---|
| Linux x64 (glibc) | `rug-scan-1.2.0-linux-x64.tar.gz` |
| Windows x64 | `rug-scan-1.2.0-win-x64.tar.gz` |

```sh
set -eu

version=1.2.0
install_dir="rug-scan-$version-linux-x64"
archive="$install_dir.tar.gz"

sha256sum -c "$archive.sha256"
tar -xzf "$archive"

export PATH="$PWD/$install_dir:$PATH"
rug-scan --version
```

```powershell
$version = '1.2.0'
$installDirectory = "rug-scan-$version-win-x64"
$archive = "$installDirectory.tar.gz"

$checksumText = Get-Content "$archive.sha256" -Raw
$expectedHash = ($checksumText.Trim() -split '\s+')[0]
$actualHash = (Get-FileHash $archive -Algorithm SHA256).Hash

if ($actualHash -ne $expectedHash) {
    throw "Checksum mismatch for $archive"
}

tar -xzf $archive
if ($LASTEXITCODE -ne 0) {
    throw "Extraction failed for $archive"
}

$installPath = Join-Path (Get-Location) $installDirectory
$env:Path = "$installPath;$env:Path"
rug-scan --version
```

## Quick scan

Run from the project root.

```sh
rug-scan
```

```text
tests/OrderTests.cs(12,17): warning RUG1001: test 'CreatesOrder' has no assertion
```

Add `--deny-warnings` to fail CI when findings remain.

## Documentation

| Page | Contents |
|---|---|
| [Rules](docs/rules.md) | All scanner and analyzer diagnostics with before-and-after C# examples |
| [Usage](docs/usage.md) | CLI, CI, Unity, and editor setup |
| [Roslyn analyzers](analyzers/README.md) | Package installation, severity profiles, and test review |
| [Development](docs/development.md) | Build, verification, benchmarks, and grammar |
