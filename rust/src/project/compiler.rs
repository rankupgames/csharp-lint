use std::collections::BTreeSet;
use std::fs::{self, File};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{self, BufReader, Read, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::msbuild::{checked, dotnet, dotnet_error, Compilation};
use super::{canonical_file, digest, CompilerFinding, Diagnostics, ProjectResult};

const ANALYZER: &str = "RugScan.Analyzers.dll";
const EMBEDDED_ANALYZER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/RugScan.Analyzers.dll"));
const RULES: &[&str] = &[
    "RUG0001", "RUG0002", "RUG0003", "RUG0004", "RUG0005", "RUG0006", "RUG0007", "RUG0008",
    "RUG0009", "RUG0010", "RUG0011", "RUG0012", "RUG0014", "RUG1009",
];

#[derive(PartialEq, Eq)]
pub(super) enum CacheState {
    Hit,
    Miss,
    Bypass,
}

#[derive(Serialize, Deserialize)]
struct Cached {
    key: u64,
    diagnostics: Diagnostics,
}

struct SelectedAnalyzer {
    path: PathBuf,
    append_to_arguments: bool,
    embedded: bool,
}

pub(super) fn materialize_embedded(work: &Path) -> io::Result<Option<PathBuf>> {
    if EMBEDDED_ANALYZER.is_empty() {
        return Ok(None);
    }
    let file = work.join(ANALYZER);
    fs::write(&file, EMBEDDED_ANALYZER)?;
    Ok(Some(file))
}

pub(super) fn analyze(
    build: Compilation,
    cache: Option<&Path>,
    embedded: Option<&Path>,
) -> io::Result<(ProjectResult, CacheState)> {
    let analyzer = resolve_analyzer(&build, embedded)?;
    let cache = if let Some(cache) = cache {
        if cacheable(&build, &analyzer.path)? {
            let path = cache.join(format!("{:016x}.json", digest(&build.context)));
            Some((path, signature(&build, &analyzer)?))
        } else {
            None
        }
    } else {
        None
    };
    if let Some((path, key)) = &cache {
        if let Some(diagnostics) = load(path, *key)? {
            return Ok((
                ProjectResult {
                    context: build.context,
                    diagnostics,
                },
                CacheState::Hit,
            ));
        }
    }
    let diagnostics = compile(&build, &analyzer)?;
    let state = if let Some((path, key)) = cache {
        if signature(&build, &analyzer)? != key {
            return Err(io::Error::other(format!(
                "compiler inputs changed during scan of {}",
                build.context.project.display()
            )));
        }
        store(&build, &path, key, &diagnostics)?;
        CacheState::Miss
    } else {
        CacheState::Bypass
    };
    Ok((
        ProjectResult {
            context: build.context,
            diagnostics,
        },
        state,
    ))
}

fn resolve_analyzer(build: &Compilation, embedded: Option<&Path>) -> io::Result<SelectedAnalyzer> {
    let mut installed = build.analyzers.iter().filter(|path| {
        path.file_name()
            .is_some_and(|name| name.eq_ignore_ascii_case(ANALYZER))
    });
    if let Some(path) = installed.next() {
        if installed.next().is_some() {
            return Err(io::Error::other(
                "MSBuild selected multiple RugScan analyzer assemblies",
            ));
        }
        return Ok(SelectedAnalyzer {
            path: canonical_file(path)?,
            append_to_arguments: false,
            embedded: false,
        });
    }
    let candidate = match embedded {
        Some(path) => path.to_path_buf(),
        None => std::env::current_exe()?.with_file_name(ANALYZER),
    };
    let path = canonical_file(&candidate).map_err(|error| {
        io::Error::new(
            error.kind(),
            format!(
                "project scans require {ANALYZER} beside rug-scan or a RugScan.Analyzers package reference in {}",
                build.context.project.display(),
            ),
        )
    })?;
    Ok(SelectedAnalyzer {
        path,
        append_to_arguments: true,
        embedded: embedded.is_some(),
    })
}

fn cacheable(build: &Compilation, analyzer: &Path) -> io::Result<bool> {
    let install = build.sdk.parent().and_then(Path::parent).ok_or_else(|| {
        io::Error::other("could not locate the .NET installation for the semantic cache")
    })?;
    let sdk = fs::canonicalize(&build.sdk)?;
    let packs = fs::canonicalize(install.join("packs"))?;
    for path in &build.analyzers {
        let canonical = canonical_file(path)?;
        let path = fs::canonicalize(&canonical)?;
        // Project-supplied analyzers and generators can read inputs MSBuild does not declare.
        let package_code_fixes = canonical.parent() == analyzer.parent()
            && canonical
                .file_name()
                .is_some_and(|name| name.eq_ignore_ascii_case("RugScan.CodeFixes.dll"));
        if canonical != analyzer
            && !package_code_fixes
            && !path.starts_with(&sdk)
            && !path.starts_with(&packs)
        {
            return Ok(false);
        }
    }
    Ok(true)
}

fn signature(build: &Compilation, analyzer: &SelectedAnalyzer) -> io::Result<u64> {
    let mut hash = DefaultHasher::new();
    (
        "rug-scan-semantic-v3",
        crate::BUILD_ID,
        &build.context,
        &build.arguments,
    )
        .hash(&mut hash);
    let mut paths: BTreeSet<_> = build
        .inputs
        .iter()
        .chain(&build.sources)
        .chain(&build.analyzers)
        .map(|path| {
            build
                .context
                .project
                .parent()
                .expect("absolute project path")
                .join(path)
        })
        .collect();
    if analyzer.embedded {
        // Its bytes are stable even when the per-run extraction path changes.
        fs::read(&analyzer.path)?.hash(&mut hash);
    } else {
        paths.insert(analyzer.path.clone());
    }
    paths.insert(build.compiler.clone());
    paths.insert(build.compiler.with_extension("deps.json"));
    paths.insert(build.compiler.with_extension("runtimeconfig.json"));
    for entry in fs::read_dir(build.compiler.parent().expect("absolute compiler path"))? {
        let path = entry?.path();
        if path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| {
                name.starts_with("Microsoft.CodeAnalysis") && name.ends_with(".dll")
            })
        {
            paths.insert(path);
        }
    }
    for path in paths {
        path.hash(&mut hash);
        match File::open(&path) {
            Ok(file) => {
                Some(file.metadata()?.len()).hash(&mut hash);
                let mut reader = BufReader::new(file);
                let mut buffer = [0; 16 * 1024];
                loop {
                    let length = reader.read(&mut buffer)?;
                    if length == 0 {
                        break;
                    }
                    hash.write(&buffer[..length]);
                }
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => None::<u64>.hash(&mut hash),
            Err(error) => {
                return Err(io::Error::new(
                    error.kind(),
                    format!("cannot read compiler input {}: {error}", path.display()),
                ))
            }
        }
    }
    Ok(hash.finish())
}

fn load(path: &Path, key: u64) -> io::Result<Option<Diagnostics>> {
    match File::open(path) {
        Ok(file) => match serde_json::from_reader::<_, Cached>(BufReader::new(file)) {
            Ok(entry) if entry.key == key => Ok(Some(entry.diagnostics)),
            Ok(_) => Ok(None),
            Err(error) if error.is_io() => Err(io::Error::other(error)),
            Err(_) => Ok(None),
        },
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn store(build: &Compilation, path: &Path, key: u64, diagnostics: &Diagnostics) -> io::Result<()> {
    let scratch = build
        .scratch
        .parent()
        .and_then(Path::file_name)
        .expect("named scan directory")
        .to_string_lossy();
    let context = build
        .scratch
        .file_name()
        .expect("named context directory")
        .to_string_lossy();
    let staging = path.with_extension(format!("{scratch}.{context}.tmp"));
    let result = (|| {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&staging)?;
        serde_json::to_writer(
            &mut file,
            &serde_json::json!({"key": key, "diagnostics": diagnostics}),
        )?;
        file.flush()?;
        drop(file);
        fs::rename(&staging, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(staging);
    }
    result
}

fn compile(build: &Compilation, analyzer: &SelectedAnalyzer) -> io::Result<Diagnostics> {
    let report = build.scratch.join("diagnostics.sarif");
    let response = build.scratch.join("compiler.rsp");
    let mut file = File::create(&response)?;
    file.write_all(b"\xef\xbb\xbf")?;
    for argument in &build.arguments {
        let trimmed = argument.trim_start();
        if trimmed.starts_with('@') {
            return Err(io::Error::other(
                "project scans do not support nested C# compiler response files",
            ));
        }
        if [
            "/noconfig",
            "/skipanalyzers",
            "/skipanalyzers+",
            "/skipanalyzers-",
        ]
        .iter()
        .any(|option| trimmed.eq_ignore_ascii_case(option))
        {
            continue;
        }
        let option = trimmed
            .split_once(':')
            .map(|(name, _)| name.to_ascii_lowercase());
        let destination = match option.as_deref() {
            Some("/out" | "/errorlog") => continue,
            Some("/refout") => Some("reference.dll"),
            Some("/doc") => Some("documentation.xml"),
            Some("/pdb") => Some("symbols.pdb"),
            Some("/generatedfilesout") => {
                fs::create_dir(build.scratch.join("generated"))?;
                Some("generated")
            }
            Some("/touchedfiles") => Some("touched"),
            _ => None,
        };
        if let Some(destination) = destination {
            writeln!(
                file,
                "{}:{}",
                option.expect("output option"),
                quoted(&build.scratch.join(destination))?
            )?;
        } else if argument.chars().any(char::is_whitespace) && !argument.contains('"') {
            // MSBuild returns the argument as one item even when its source path has spaces.
            writeln!(file, "\"{argument}\"")?;
        } else {
            writeln!(file, "{argument}")?;
        }
    }
    if analyzer.append_to_arguments {
        writeln!(file, "/analyzer:{}", quoted(&analyzer.path)?)?;
    }
    // Preserve the assembly name. Generators and friend assemblies can depend on it.
    let assembly = build
        .arguments
        .iter()
        .find_map(|argument| {
            let (name, path) = argument.split_once(':')?;
            name.eq_ignore_ascii_case("/out")
                .then(|| Path::new(path.trim_matches('"')).file_name())
                .flatten()
        })
        .ok_or_else(|| io::Error::other("MSBuild did not supply a C# output assembly name"))?;
    writeln!(file, "/out:{}", quoted(&build.scratch.join(assembly))?)?;
    writeln!(file, "/errorlog:{},version=2.1", quoted(&report)?)?;
    drop(file);
    let project_dir = build
        .context
        .project
        .parent()
        .expect("absolute project path");
    let output = dotnet()
        .arg(&build.compiler)
        .arg("/noconfig")
        .arg(format!("@{}", response.display()))
        .current_dir(project_dir)
        .output()
        .map_err(dotnet_error)?;
    let content = match fs::read_to_string(&report) {
        Ok(content) => content,
        Err(_) if !output.status.success() => {
            return Err(checked(output, "C# compiler", &build.context.project)
                .expect_err("failed compiler"));
        }
        Err(error) => return Err(error),
    };
    let parsed: Value = serde_json::from_str(content.trim_start_matches('\u{feff}'))?;
    let run = parsed
        .get("runs")
        .and_then(Value::as_array)
        .filter(|runs| runs.len() == 1)
        .and_then(|runs| runs.first())
        .ok_or_else(|| io::Error::other("expected one C# compiler SARIF run"))?;
    let results = run
        .get("results")
        .and_then(Value::as_array)
        .ok_or_else(|| io::Error::other("C# compiler SARIF omitted results"))?;
    let mut rule_errors = false;
    for result in results {
        let id = required_text(result, "ruleId")?;
        let rug = RULES.contains(&id);
        if matches!(
            id,
            "AD0001" | "AD0002" | "CS8032" | "CS8784" | "CS8785" | "CS9057"
        ) {
            return Err(io::Error::other(format!(
                "analyzer or source generator failed for {}: {}",
                build.context.project.display(),
                required_text(&result["message"], "text")?
            )));
        }
        if result["level"] == "error" {
            if !rug {
                return Err(io::Error::other(format!(
                    "compiler error for {}: {id}: {}",
                    build.context.project.display(),
                    required_text(&result["message"], "text")?
                )));
            }
            rule_errors = true;
        }
    }
    if !output.status.success() && !rule_errors {
        return Err(
            checked(output, "C# compiler", &build.context.project).expect_err("failed compiler")
        );
    }
    parse_diagnostics(run, results, build)
}

fn quoted(path: &Path) -> io::Result<String> {
    path.to_str()
        .filter(|path| !path.contains(['"', '\r', '\n']))
        .map(|path| format!("\"{path}\""))
        .ok_or_else(|| {
            io::Error::other("compiler paths must be Unicode and cannot contain quotes or newlines")
        })
}

fn parse_diagnostics(
    run: &Value,
    results: &[Value],
    build: &Compilation,
) -> io::Result<Diagnostics> {
    let context = &build.context;
    let rules: Vec<_> = run["tool"]["driver"]["rules"]
        .as_array()
        .ok_or_else(|| io::Error::other("C# compiler SARIF omitted rule descriptors"))?
        .iter()
        .filter(|rule| rule["id"].as_str().is_some_and(|id| RULES.contains(&id)))
        .cloned()
        .collect();
    if rules.is_empty() {
        return Err(io::Error::other(format!(
            "C# compiler did not load RugScan rules for {}",
            context.project.display()
        )));
    }
    let mut findings = Vec::new();
    for result in results {
        let rule_id = required_text(result, "ruleId")?;
        if !RULES.contains(&rule_id) {
            continue;
        }
        let suppressions = match result.get("suppressions") {
            Some(value) => value
                .as_array()
                .ok_or_else(|| io::Error::other("invalid C# compiler SARIF suppressions"))?
                .clone(),
            None => Vec::new(),
        };
        let physical = &result["locations"][0]["physicalLocation"];
        let uri = required_text(&physical["artifactLocation"], "uri")?;
        let path = source_path(
            uri,
            context.project.parent().expect("absolute project path"),
        )?;
        let region = &physical["region"];
        let line = region["startLine"]
            .as_u64()
            .and_then(|line| usize::try_from(line).ok())
            .filter(|line| *line > 0)
            .ok_or_else(|| io::Error::other("C# diagnostic has no source line"))?;
        let evidence = if build.sources.contains(&path) {
            match fs::read_to_string(&path) {
                Ok(source) => source.lines().nth(line - 1).unwrap_or("").to_owned(),
                Err(error) if error.kind() == io::ErrorKind::InvalidData => String::new(),
                Err(error) => return Err(error),
            }
        } else {
            // A mapped location can name a document outside the compiler's sources.
            String::new()
        };
        let level = result["level"].as_str().unwrap_or("warning").to_owned();
        findings.push(CompilerFinding {
            path,
            rule_id: rule_id.to_owned(),
            level,
            evidence,
            message: required_text(&result["message"], "text")?.to_owned(),
            region: region.clone(),
            suppressions,
        });
    }
    findings.sort_by(|a, b| {
        (
            &a.path,
            a.region["startLine"].as_u64(),
            a.region["startColumn"].as_u64(),
            &a.rule_id,
            &a.message,
        )
            .cmp(&(
                &b.path,
                b.region["startLine"].as_u64(),
                b.region["startColumn"].as_u64(),
                &b.rule_id,
                &b.message,
            ))
    });
    Ok(Diagnostics { rules, findings })
}

fn required_text<'a>(value: &'a Value, key: &str) -> io::Result<&'a str> {
    value
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| io::Error::other(format!("C# compiler SARIF omitted {key}")))
}

fn source_path(uri: &str, project_dir: &Path) -> io::Result<PathBuf> {
    let path = if let Some(path) = uri.strip_prefix("file://") {
        if path.starts_with('/') {
            path.to_owned()
        } else {
            format!("//{path}")
        }
    } else {
        uri.to_owned()
    };
    let mut decoded = Vec::with_capacity(path.len());
    let mut bytes = path.bytes();
    while let Some(byte) = bytes.next() {
        if byte == b'%' {
            let digit = |byte: Option<u8>| {
                byte.and_then(|byte| char::from(byte).to_digit(16))
                    .ok_or_else(|| {
                        io::Error::other("invalid percent escape in compiler source URI")
                    })
            };
            let high = digit(bytes.next())?;
            let low = digit(bytes.next())?;
            decoded.push((high * 16 + low) as u8);
        } else {
            decoded.push(byte);
        }
    }
    let text = String::from_utf8(decoded).map_err(io::Error::other)?;
    #[cfg(windows)]
    let text = {
        let bytes = text.as_bytes();
        if bytes.first() == Some(&b'/')
            && bytes.get(1).is_some_and(u8::is_ascii_alphabetic)
            && bytes.get(2) == Some(&b':')
        {
            text[1..].to_owned()
        } else {
            text
        }
    };
    Ok(crate::absolute_path(Path::new(&text), project_dir))
}
