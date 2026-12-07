mod baseline;

use std::collections::{BTreeMap, HashMap};
use std::ffi::OsStr;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use super::{check_scan_metadata, line_starts, relative_path, FileScan, RULES};
use crate::project::ProjectResult;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Format {
    Text,
    Json,
    Sarif,
}

impl Format {
    pub(super) fn parse(value: Option<&OsStr>) -> io::Result<Self> {
        match value.and_then(OsStr::to_str) {
            Some("text") => Ok(Self::Text),
            Some("json") => Ok(Self::Json),
            Some("sarif") => Ok(Self::Sarif),
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "--format requires text, json, or sarif",
            )),
        }
    }
}

pub(super) struct Options {
    format: Format,
    baseline: Option<baseline::Baseline>,
    pub show_suppressed: bool,
}

impl Options {
    pub(super) fn new(
        format: Format,
        baseline: Option<&Path>,
        show_suppressed: bool,
    ) -> io::Result<Self> {
        Ok(Self {
            format,
            baseline: baseline.map(baseline::Baseline::load).transpose()?,
            show_suppressed,
        })
    }

    pub(super) fn needs_evidence(&self) -> bool {
        self.format != Format::Text || self.baseline.is_some() || self.show_suppressed
    }
}

#[derive(Default)]
pub(super) struct Counts {
    pub active: usize,
    pub gating: usize,
}

fn result_fingerprint(result: &Value, sarif: bool) -> Option<&str> {
    if sarif {
        result["partialFingerprints"]["primaryLocationLineHash"].as_str()
    } else {
        result["fingerprint"].as_str()
    }
}

fn apply_policy(results: &mut Vec<Value>, options: &Options) -> Counts {
    let sarif = options.format == Format::Sarif;
    let mut occurrences = HashMap::new();
    if options.baseline.is_some() {
        for result in results
            .iter()
            .filter(|result| result.get("suppressions").is_none())
        {
            if let Some((anchor, _)) =
                result_fingerprint(result, sarif).and_then(|key| key.split_once(':'))
            {
                *occurrences.entry(anchor.to_owned()).or_insert(0) += 1;
            }
        }
    }
    let mut counts = Counts::default();
    results.retain_mut(|result| {
        if result.get("suppressions").is_some() {
            return options.show_suppressed;
        }
        if let Some(baseline) = &options.baseline {
            let evidence = if sarif {
                &result["locations"][0]["physicalLocation"]["contextRegion"]["snippet"]["text"]
            } else {
                &result["evidence"]
            };
            let review = result_fingerprint(result, sarif)
                .filter(|key| {
                    key.strip_suffix(":1")
                        .is_some_and(|anchor| occurrences.get(anchor) == Some(&1))
                })
                .filter(|_| {
                    evidence
                        .as_str()
                        .is_some_and(|line| !line.trim().is_empty())
                })
                .and_then(|key| {
                    baseline.review(key, result["ruleId"].as_str().expect("report rule"))
                });
            if let Some(review) = review {
                if options.show_suppressed {
                    result["baselineState"] = json!("unchanged");
                    result["suppressions"] = json!([review]);
                }
                return options.show_suppressed;
            }
            result["baselineState"] = json!("new");
        }
        counts.active += 1;
        counts.gating += usize::from(matches!(
            result[if sarif { "level" } else { "severity" }].as_str(),
            Some("warning" | "error")
        ));
        true
    });
    counts
}

fn write_text(output: &mut impl Write, results: &[Value]) -> io::Result<()> {
    for result in results {
        write!(
            output,
            "{}({},{}): {} {}: {}",
            result["path"].as_str().expect("report path"),
            result["region"]["startLine"],
            result["region"]["startColumn"],
            result["severity"].as_str().expect("report severity"),
            result["ruleId"].as_str().expect("report rule"),
            result["message"].as_str().expect("report message")
        )?;
        if let Some(suppressions) = result["suppressions"].as_array() {
            for suppression in suppressions {
                let policy = if suppression["kind"] == "external" {
                    "baseline"
                } else {
                    "source policy"
                };
                write!(output, " [suppressed by {policy}")?;
                if let Some(reason) = suppression["justification"].as_str() {
                    write!(output, ": {}", reason.replace(['\r', '\n'], " "))?;
                }
                write!(output, "]")?;
            }
        }
        writeln!(output)?;
    }
    output.flush()
}

pub(super) fn write(
    output: &mut impl Write,
    options: &Options,
    cwd: &Path,
    files: &[PathBuf],
    scans: &[FileScan],
) -> io::Result<usize> {
    let format = options.format;
    let mut results = Vec::new();
    for (file, scan) in files
        .iter()
        .zip(scans)
        .filter(|(_, scan)| !scan.findings.is_empty())
    {
        let source = fs::read(file)?;
        let metadata = scan
            .metadata
            .as_ref()
            .ok_or_else(|| io::Error::other("report source metadata is missing"))?;
        check_scan_metadata(file, metadata)?;
        let source = source.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&source);
        let starts = line_starts(source);
        let relative = relative_path(file, cwd);
        let path = relative
            .to_str()
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("source path is not valid Unicode for a structured report: {file:?}"),
                )
            })?
            .replace(std::path::MAIN_SEPARATOR, "/");
        #[cfg(windows)]
        let path = if let Some(unc) = path.strip_prefix("//?/UNC/") {
            format!("//{unc}")
        } else if let Some(disk) = path.strip_prefix("//?/") {
            disk.to_owned()
        } else {
            path
        };
        let location = (format == Format::Sarif)
            .then(|| artifact_location(&path))
            .transpose()?;
        let mut occurrences = HashMap::new();
        for finding in &scan.findings {
            let start = *starts
                .get(finding.line - 1)
                .ok_or_else(|| io::Error::other(format!("finding line is missing from {path}")))?;
            let end = starts.get(finding.line).copied().unwrap_or(source.len());
            let line = String::from_utf8_lossy(&source[start..end]);
            let evidence = line.trim_end_matches(['\r', '\n', '\u{85}', '\u{2028}', '\u{2029}']);
            let fields = [&path[..], finding.rule, &finding.message, evidence.trim()];
            let anchor = finding_anchor(&fields, finding.suppression.is_some());
            let occurrence = occurrences.entry(anchor).or_insert(0);
            *occurrence += 1;
            let fingerprint = format!("{anchor:016x}:{}", *occurrence);
            let mut result = if let Some(location) = &location {
                json!({
                    "ruleId": finding.rule, "level": "warning", "message": {"text": finding.message},
                    "partialFingerprints": {"primaryLocationLineHash": fingerprint},
                    "locations": [{"physicalLocation": {
                        "artifactLocation": location,
                        "region": {"startLine": finding.line, "startColumn": finding.col},
                        "contextRegion": {"startLine": finding.line, "snippet": {"text": evidence}},
                    }}],
                })
            } else {
                json!({
                    "path": path, "ruleId": finding.rule, "severity": "warning",
                    "region": {"startLine": finding.line, "startColumn": finding.col},
                    "message": finding.message, "evidence": evidence, "fingerprint": fingerprint,
                })
            };
            if let Some(reason) = &finding.suppression {
                result["suppressions"] =
                    json!([{"kind": "inSource", "status": "accepted", "justification": reason}]);
            }
            results.push(result);
        }
    }
    let counts = apply_policy(&mut results, options);
    if format == Format::Text {
        write_text(output, &results)?;
        return Ok(counts.gating);
    }
    let rules: Vec<Value> = RULES.iter().map(|&id| {
        let help = match id {
            "RUG0013" => "Use an early return or extract a decision to limit if nesting to two levels.",
            "RUG0015" => "Use a guard clause to reduce unnecessary nesting at the end of a block.",
            "RUG0016" => "Keep argument and parameter lists on one line when they fit within 120 columns.",
            "RUG0017" => "Use a namespace or type name without the global:: qualifier. Resolve name collisions with a using alias.",
            "RUG0018" => "Keep attribute arguments on one line when the full line fits within 120 columns.",
            "RUG1001" => "Assert the behavior under test or record why an assertion is unnecessary.",
            "RUG1003" => "Await a condition or completion signal instead of a fixed delay in a test.",
            _ => unreachable!("rule help is required for every rule"),
        };
        if format == Format::Sarif {
            json!({"id": id, "shortDescription": {"text": help}, "help": {"text": help},
                   "defaultConfiguration": {"level": "warning"}})
        } else {
            json!({"id": id, "severity": "warning", "help": help})
        }
    }).collect();
    let version = env!("CARGO_PKG_VERSION");
    let document = if format == Format::Sarif {
        json!({
            "$schema": "https://docs.oasis-open.org/sarif/sarif/v2.1.0/os/schemas/sarif-schema-2.1.0.json",
            "version": "2.1.0",
            "runs": [{
                "tool": {"driver": {"name": "rug-scan", "version": version, "rules": rules}},
                "columnKind": "utf16CodeUnits",
                "originalUriBaseIds": {"%SRCROOT%": {"description": {"text": "Directory that ran rug-scan."}}},
                "results": results,
            }],
        })
    } else {
        json!({"schemaVersion": 1, "tool": {"name": "rug-scan", "version": version},
               "columnKind": "utf16CodeUnits", "rules": rules, "findings": results})
    };
    serde_json::to_writer(&mut *output, &document)?;
    writeln!(output)?;
    Ok(counts.gating)
}

fn finding_anchor(fields: &[&str], suppressed: bool) -> u64 {
    let anchor = fingerprint(fields);
    if suppressed {
        !anchor
    } else {
        anchor
    }
}

fn fingerprint(fields: &[&str]) -> u64 {
    // FNV-1a over length-prefixed UTF-8 fields. This encoding is part of fingerprint v1.
    let mut hash = 0xcbf29ce484222325u64;
    for field in fields {
        for byte in (field.len() as u64)
            .to_le_bytes()
            .into_iter()
            .chain(field.bytes())
        {
            hash = (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3);
        }
    }
    hash
}

pub(super) fn write_projects(
    output: &mut impl Write,
    options: &Options,
    cwd: &Path,
    projects: &[ProjectResult],
) -> io::Result<Counts> {
    let format = options.format;
    let mut counts = Counts::default();
    let mut rules = BTreeMap::new();
    let mut contexts = Vec::new();
    let mut findings = Vec::new();
    for (index, project) in projects.iter().enumerate() {
        let project_path = report_path(&project.context.project, cwd)?;
        let context_id = format!("build-{}", index + 1);
        contexts.push(json!({
            "id": context_id, "project": project_path,
            "configuration": project.context.configuration, "platform": project.context.platform,
            "targetFramework": project.context.framework,
        }));
        for rule in &project.diagnostics.rules {
            if let Some(id) = rule["id"].as_str() {
                rules.entry(id).or_insert(rule);
            }
        }
        let mut occurrences = HashMap::new();
        for finding in &project.diagnostics.findings {
            let suppressed = !finding.suppressions.is_empty();
            if suppressed && !options.show_suppressed {
                continue;
            }
            let path = report_path(&finding.path, cwd)?;
            if !options.needs_evidence() {
                writeln!(
                    output,
                    "{path}({},{}): {} {}: {}",
                    finding.region["startLine"],
                    finding.region["startColumn"],
                    finding.level,
                    finding.rule_id,
                    finding.message
                )?;
                counts.active += 1;
                counts.gating += usize::from(matches!(finding.level.as_str(), "warning" | "error"));
                continue;
            }
            let anchor = finding_anchor(
                &[
                    &project_path,
                    &project.context.configuration,
                    &project.context.platform,
                    &project.context.framework,
                    &path,
                    &finding.rule_id,
                    &finding.message,
                    finding.evidence.trim(),
                ],
                suppressed,
            );
            let occurrence = occurrences.entry(anchor).or_insert(0);
            *occurrence += 1;
            let identity = format!("{anchor:016x}:{}", *occurrence);
            let mut result = if format == Format::Sarif {
                json!({
                    "ruleId": finding.rule_id, "level": finding.level, "message": {"text": finding.message},
                    "properties": {"buildContextId": context_id},
                    "partialFingerprints": {"primaryLocationLineHash": identity},
                    "locations": [{"physicalLocation": {
                        "artifactLocation": artifact_location(&path)?,
                        "region": finding.region,
                        "contextRegion": {"startLine": finding.region["startLine"], "snippet": {"text": finding.evidence}},
                    }}],
                })
            } else {
                json!({
                    "path": path, "ruleId": finding.rule_id, "severity": finding.level, "region": finding.region,
                    "message": finding.message, "evidence": finding.evidence, "fingerprint": identity,
                    "buildContextId": context_id,
                })
            };
            if suppressed {
                result["suppressions"] = json!(finding.suppressions);
            }
            findings.push(result);
        }
    }
    if !options.needs_evidence() {
        output.flush()?;
        return Ok(counts);
    }
    let counts = apply_policy(&mut findings, options);
    if format == Format::Text {
        write_text(output, &findings)?;
        return Ok(counts);
    }
    let rules: Vec<_> = rules
        .into_iter()
        .map(|(id, rule)| {
            let text = rule["help"]["text"]
                .as_str()
                .or_else(|| rule["fullDescription"]["text"].as_str())
                .or_else(|| rule["shortDescription"]["text"].as_str())
                .unwrap_or(id);
            let level = rule["defaultConfiguration"]["level"]
                .as_str()
                .unwrap_or("warning");
            if format == Format::Sarif {
                let mut descriptor = json!({
                    "id": id, "shortDescription": {"text": text}, "help": {"text": text},
                    "defaultConfiguration": {"level": level},
                });
                if let Some(uri) = rule["helpUri"].as_str() {
                    descriptor["helpUri"] = json!(uri);
                }
                descriptor
            } else {
                json!({"id": id, "severity": level, "help": text})
            }
        })
        .collect();
    let version = env!("CARGO_PKG_VERSION");
    let document = if format == Format::Sarif {
        json!({
            "$schema": "https://docs.oasis-open.org/sarif/sarif/v2.1.0/os/schemas/sarif-schema-2.1.0.json",
            "version": "2.1.0",
            "runs": [{
                "tool": {"driver": {"name": "rug-scan", "version": version, "rules": rules}},
                "columnKind": "utf16CodeUnits",
                "originalUriBaseIds": {"%SRCROOT%": {"description": {"text": "Directory that ran rug-scan."}}},
                "properties": {"buildContexts": contexts},
                "results": findings,
            }],
        })
    } else {
        json!({
            "schemaVersion": 2, "tool": {"name": "rug-scan", "version": version}, "columnKind": "utf16CodeUnits",
            "buildContexts": contexts, "rules": rules, "findings": findings,
        })
    };
    serde_json::to_writer(&mut *output, &document)?;
    writeln!(output)?;
    output.flush()?;
    Ok(counts)
}

fn report_path(path: &Path, cwd: &Path) -> io::Result<String> {
    relative_path(path, cwd)
        .to_str()
        .map(|path| path.replace(std::path::MAIN_SEPARATOR, "/"))
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("non-Unicode report path: {path:?}"),
            )
        })
}

fn artifact_location(path: &str) -> io::Result<Value> {
    #[cfg(windows)]
    if Path::new(path).is_absolute() {
        // A path on a different Windows drive or UNC share cannot use the source root as its base.
        let uri = if let Some(unc) = path.strip_prefix("//").filter(|unc| !unc.starts_with("./")) {
            format!("file://{}", artifact_uri(unc))
        } else {
            let Some(drive) = path
                .as_bytes()
                .first()
                .filter(|drive| drive.is_ascii_alphabetic())
            else {
                return Err(io::Error::other("invalid drive in SARIF source path"));
            };
            let tail = path[1..]
                .strip_prefix(':')
                .filter(|tail| tail.starts_with('/'))
                .ok_or_else(|| io::Error::other("unsupported absolute SARIF source path"))?;
            format!("file:///{}:{}", char::from(*drive), artifact_uri(tail))
        };
        return Ok(json!({"uri": uri}));
    }
    Ok(json!({"uri": artifact_uri(path), "uriBaseId": "%SRCROOT%"}))
}

fn artifact_uri(path: &str) -> String {
    use std::fmt::Write as _;
    let mut uri = String::new();
    for byte in path.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b'-' | b'.' | b'_' | b'~') {
            uri.push(char::from(byte));
        } else {
            write!(uri, "%{byte:02X}").expect("writing to a string cannot fail");
        }
    }
    uri
}
