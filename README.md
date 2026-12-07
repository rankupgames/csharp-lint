# rug-csharp-lint

`rug-scan` checks C# for nested conditions, wrapped lists, and weak tests. Path scans and editor diagnostics run without .NET. The optional Roslyn analyzer runs with the compiler.

## Install

Each release has one archive and one checksum file per platform.

| Platform | Archive |
|---|---|
| Linux x64 (glibc) | `rug-scan-<version>-linux-x64.tar.gz` |
| Windows x64 | `rug-scan-<version>-win-x64.tar.gz` |

Get the archive and checksum from [GitHub Releases](https://github.com/rankupgames/csharp-lint/releases). Set the version to match the downloaded archive.

```sh
set -eu
VERSION=1.0.0
sha256sum -c "rug-scan-$VERSION-linux-x64.tar.gz.sha256"
tar -xzf "rug-scan-$VERSION-linux-x64.tar.gz"
export PATH="$PWD/rug-scan-$VERSION-linux-x64:$PATH"
rug-scan --version
```

```powershell
$version = '1.0.0'
$archive = "rug-scan-$version-win-x64.tar.gz"
$expected = (Get-Content "$archive.sha256" -Raw).Trim() -split '\s+' | Select-Object -First 1
if ((Get-FileHash $archive -Algorithm SHA256).Hash -ne $expected) { throw "Checksum mismatch for $archive" }
tar -xzf $archive
if ($LASTEXITCODE -ne 0) { throw "Extraction failed for $archive" }
$installDir = Join-Path (Get-Location) "rug-scan-$version-win-x64"
$env:Path = "$installDir;$env:Path"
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
| [Rules](docs/rules.md) | All 19 diagnostics with before-and-after C# examples |
| [Usage](docs/usage.md) | CLI, CI, Unity, and editor setup |
| [Roslyn analyzers](analyzers/README.md) | Package installation, severity profiles, and test review |
| [Development](docs/development.md) | Build, verification, benchmarks, and grammar |
