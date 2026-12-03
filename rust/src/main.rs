mod cache;
mod config;
mod lsp;
mod project;
mod recovery;
mod report;
mod style;
mod traversal;
mod unity;

use std::borrow::Cow;
use std::collections::{BTreeSet, HashSet};
use std::fs;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use rayon::prelude::*;
use tree_sitter::{InputEdit, Node, Parser, Point, Tree};
use config::Config;

#[derive(Clone)]
struct Finding {
    line: usize,
    col: usize,
    rule: &'static str,
    message: String,
    suppression: Option<String>,
}

struct PendingFinding {
    byte_offset: usize,
    rule: &'static str,
    message: String,
    suppression: Option<String>,
}

const BUILD_ID: &str = concat!(
    env!("CARGO_PKG_VERSION"), ":syntax-10:", env!("RUG_GRAMMAR_BUILD_ID"),
);
const RULES: [&str; 5] = ["RUG0013", "RUG1001", "RUG1003", "RUG0015", "RUG0016"];
const HELP: &str = "Usage: rug-scan [REPORT OPTIONS] [--config FILE] [--cache FILE] [--unity-rsp-dir DIR] [PATH ...]\n       rug-scan --project FILE.csproj [--framework TFM] [BUILD OPTIONS] [REPORT OPTIONS]\n       rug-scan --solution FILE.sln|FILE.slnx [BUILD OPTIONS] [REPORT OPTIONS]\n       rug-scan --lsp [--config FILE] [--unity-rsp-dir DIR]\nReport options: --format text|json|sarif --deny-warnings --baseline FILE --show-suppressed\nBuild options: --configuration NAME --platform NAME --no-cache --clear-cache";

fn main() {
    let start = Instant::now();
    let result = (|| {
        let mut inputs = Vec::new();
        let mut cache_path = None;
        let mut config_path = None;
        let mut unity_dir = None;
        let mut format = None;
        let mut deny_warnings = false;
        let mut baseline_path = None;
        let mut show_suppressed = false;
        let mut server = false;
        let mut project = project::Options::default();
        let mut args = std::env::args_os().skip(1);
        while let Some(arg) = args.next() {
            if arg == "--help" || arg == "-h" {
                println!("{HELP}");
                return Ok(false);
            } else if arg == "--version" || arg == "-V" {
                println!("rug-scan {}", env!("CARGO_PKG_VERSION"));
                return Ok(false);
            } else if arg == "--" {
                inputs.extend(args.map(PathBuf::from));
                break;
            } else if arg == "--deny-warnings" {
                deny_warnings = true;
            } else if arg == "--show-suppressed" {
                show_suppressed = true;
            } else if arg == "--baseline" {
                if baseline_path.is_some() {
                    return Err(io::Error::new(io::ErrorKind::InvalidInput, "duplicate --baseline"));
                }
                baseline_path = Some(PathBuf::from(args.next()
                    .filter(|arg| !arg.is_empty() && !arg.to_string_lossy().starts_with("--"))
                    .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "--baseline requires a file"))?));
            } else if arg == "--format" {
                if format.is_some() {
                    return Err(io::Error::new(io::ErrorKind::InvalidInput, "duplicate --format"));
                }
                format = Some(report::Format::parse(args.next().as_deref())?);
            } else if arg == "--lsp" {
                server = true;
            } else if arg == "--pure" {
                // Older scripts already use this flag for native scanning.
            } else if arg == "--config" {
                if config_path.is_some() { return Err(io::Error::new(io::ErrorKind::InvalidInput, "duplicate --config")); }
                config_path = Some(PathBuf::from(args.next().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "--config requires a file"))?));
            } else if arg == "--cache" {
                if cache_path.is_some() { return Err(io::Error::new(io::ErrorKind::InvalidInput, "duplicate --cache")); }
                cache_path = Some(PathBuf::from(args.next().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "--cache requires a file"))?));
            } else if arg == "--unity-rsp-dir" {
                if unity_dir.is_some() { return Err(io::Error::new(io::ErrorKind::InvalidInput, "duplicate --unity-rsp-dir")); }
                unity_dir = Some(PathBuf::from(args.next().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "--unity-rsp-dir requires a directory"))?));
            } else if project.read(&arg, &mut args)? {
            } else if arg.to_string_lossy().starts_with("--") {
                return Err(io::Error::new(io::ErrorKind::InvalidInput, format!("unknown option: {}", arg.to_string_lossy())));
            } else { inputs.push(PathBuf::from(arg)); }
        }
        if server && (baseline_path.is_some() || show_suppressed) {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "--lsp does not accept --baseline or --show-suppressed"));
        }
        let report = report::Options::new(format.unwrap_or(report::Format::Text), baseline_path.as_deref(), show_suppressed)?;
        if let Some(selection) = project.selection()? {
            if server || !inputs.is_empty() || cache_path.is_some() || config_path.is_some() || unity_dir.is_some() {
                return Err(io::Error::new(io::ErrorKind::InvalidInput,
                    "project scans do not accept paths, --lsp, --cache, --config, or --unity-rsp-dir"));
            }
            return project::run(selection, &project, &report, deny_warnings, start);
        }
        let config = Config::load(config_path.as_deref())?;
        if server {
            if format.is_some() {
                return Err(io::Error::new(io::ErrorKind::InvalidInput, "--lsp does not accept --format"));
            }
            if !inputs.is_empty() || cache_path.is_some() || deny_warnings {
                return Err(io::Error::new(io::ErrorKind::InvalidInput, "--lsp does not accept paths, --cache, or --deny-warnings"));
            }
            return lsp::run(&config, unity_dir.as_deref());
        }
        if inputs.is_empty() { inputs.push(PathBuf::from(".")); }
        run(&inputs, cache_path.as_deref(), unity_dir.as_deref(), &config, &report, start)
            .map(|count| deny_warnings && count != 0)
    })();
    match result {
        Ok(true) => std::process::exit(1),
        Ok(false) => {}
        Err(error) => {
            eprintln!("error: {error}");
            std::process::exit(2);
        }
    }
}

struct Syntax {
    primary: tree_sitter::Language,
    primary_kinds: traversal::Kinds,
    recovery: tree_sitter::Language,
    recovery_kinds: traversal::Kinds,
}

struct Parsers {
    primary: Parser,
    recovery: Option<Parser>,
}

impl Syntax {
    fn new() -> Self {
        unsafe extern "C" { fn tree_sitter_rug_c_sharp() -> *const (); }
        let primary = tree_sitter_c_sharp::LANGUAGE.into();
        // The extended grammar uses the same Tree-sitter C ABI and is linked by build.rs.
        let recovery = unsafe { tree_sitter_language::LanguageFn::from_raw(tree_sitter_rug_c_sharp) }.into();
        let primary_kinds = traversal::Kinds::new(&primary);
        let recovery_kinds = traversal::Kinds::new(&recovery);
        Self { primary, primary_kinds, recovery, recovery_kinds }
    }

    fn parsers(&self) -> Parsers {
        Parsers { primary: make_parser(&self.primary), recovery: None }
    }
}

fn make_parser(language: &tree_sitter::Language) -> Parser {
    let mut parser = Parser::new();
    parser.set_language(language).expect("C# grammar");
    parser
}

struct FileScan {
    findings: Vec<Finding>,
    metadata: Option<fs::Metadata>,
    cached: bool,
}

fn run(inputs: &[PathBuf], cache_path: Option<&Path>, unity_dir: Option<&Path>, config: &Config, report: &report::Options, start: Instant) -> io::Result<usize> {
    let cwd = std::env::current_dir()?;
    let normalize_paths = cfg!(windows) && report.needs_evidence();
    // The syntax cache stores only active findings.
    let cache_path = cache_path.filter(|_| !report.show_suppressed);
    let mut unity_sources = unity_dir.map(|dir| unity::load(dir, &cwd, inputs, normalize_paths)).transpose()?;
    if normalize_paths {
        unity_sources = unity_sources.map(unity::resolve_source_paths).transpose()?;
    }
    let mut files: Vec<PathBuf> = match &unity_sources {
        Some(sources) => sources.keys().cloned().collect(),
        None => collect_files(inputs, &cwd)?,
    };
    let report_root = if normalize_paths {
        if unity_sources.is_none() {
            for file in &mut files {
                *file = fs::canonicalize(&*file)?;
            }
        }
        Cow::Owned(fs::canonicalize(&cwd)?)
    } else {
        Cow::Borrowed(cwd.as_path())
    };
    files.sort_by_cached_key(|path| display_path(path, &report_root).into_bytes());
    if normalize_paths {
        files.dedup();
    }
    let defines_for = |path: &Path| {
        unity_sources.as_ref().and_then(|sources| sources.get(path)).map(|defines| defines.as_ref())
    };
    let syntax = Syntax::new();
    let skipped = AtomicUsize::new(0);
    let cached = AtomicUsize::new(0);
    let config_json = serde_json::to_string(config)?;
    let mut config_hash = DefaultHasher::new();
    config_json.hash(&mut config_hash);
    let config_id = config_hash.finish();
    let build_id = format!("{BUILD_ID}:native:{config_id:016x}");
    let mut cache = cache_path.map(|path| cache::Cache::load(path, &build_id)).transpose()?;
    let scans: io::Result<Vec<_>> = files
        .par_iter()
        .map_init(
            || syntax.parsers(),
            |parsers, path| {
                let defines = defines_for(path);
                let source_metadata = defines.map(|_| unity::source_metadata(path)).transpose()?;
                let before = match (source_metadata, cache.is_some() || report.needs_evidence()) {
                    (Some(metadata), true) => Some(metadata),
                    (None, true) => Some(fs::metadata(path)?),
                    (_, false) => None,
                };
                if let (Some(cache), Some(before)) = (&cache, &before) {
                    if let Some(findings) = cache.lookup(path, before, defines.map(|set| set.fingerprint))? {
                        cached.fetch_add(1, Ordering::Relaxed);
                        return Ok(FileScan { findings: findings.to_vec(), metadata: Some(before.clone()), cached: true });
                    }
                }
                let findings = scan(parsers, path, &syntax, &skipped, config, defines, report.show_suppressed)?;
                if let Some(before) = &before {
                    check_scan_metadata(path, before)?;
                }
                Ok(FileScan { findings, metadata: before, cached: false })
            },
        )
        .collect();
    let scans = scans?;
    if let (Some(cache), Some(path)) = (cache.as_mut(), cache_path) {
        for (file, scan) in files.iter().zip(&scans).filter(|(_, scan)| !scan.cached) {
            if let Some(metadata) = &scan.metadata {
                cache.insert(file, metadata, defines_for(file).map(|set| set.fingerprint), scan.findings.clone())?;
            }
        }
        cache.save(path, &build_id)?;
    }
    let mut output = io::BufWriter::new(io::stdout().lock());
    let count = if report.needs_evidence() {
        report::write(&mut output, report, &report_root, &files, &scans)?
    } else {
        for (path, scan) in files.iter().zip(&scans).filter(|(_, scan)| !scan.findings.is_empty()) {
            let relative = display_path(path, &cwd);
            for f in &scan.findings {
                writeln!(output, "{relative}({},{}): warning {}: {}", f.line, f.col, f.rule, f.message)?;
            }
        }
        scans.iter().map(|scan| scan.findings.len()).sum::<usize>()
    };
    output.flush()?;
    eprintln!("{} files, {count} findings, {} skipped, {} cached, {} ms", files.len(), skipped.load(Ordering::Relaxed), cached.load(Ordering::Relaxed), start.elapsed().as_millis());
    Ok(count)
}

fn check_scan_metadata(path: &Path, expected: &fs::Metadata) -> io::Result<()> {
    if !cache::same_metadata(expected, &fs::metadata(path)?)? {
        return Err(io::Error::other(format!("file changed during scan: {}", path.display())));
    }
    Ok(())
}

fn absolute_path(path: &Path, cwd: &Path) -> PathBuf {
    let full = if path.is_absolute() { path.to_path_buf() } else { cwd.join(path) };
    let mut result = PathBuf::new();
    for part in full.components() {
        match part {
            std::path::Component::ParentDir => { result.pop(); }
            std::path::Component::CurDir => {},
            _ => result.push(part.as_os_str()),
        }
    }
    result
}

fn display_path(path: &Path, cwd: &Path) -> String {
    let relative = relative_path(path, cwd);
    let display = relative.to_string_lossy();
    if std::path::MAIN_SEPARATOR == '/' {
        display.into_owned()
    } else {
        display.replace(std::path::MAIN_SEPARATOR, "/")
    }
}

fn relative_path<'a>(path: &'a Path, cwd: &Path) -> Cow<'a, Path> {
    if let Ok(relative) = path.strip_prefix(cwd) {
        return Cow::Borrowed(relative);
    }
    let mut path_parts = path.components().peekable();
    let mut cwd_parts = cwd.components().peekable();
    while path_parts.peek().is_some() && path_parts.peek() == cwd_parts.peek() {
        path_parts.next(); cwd_parts.next();
    }
    let mut result = PathBuf::new();
    for _ in cwd_parts { result.push(".."); }
    for part in path_parts { result.push(part.as_os_str()); }
    Cow::Owned(result)
}

fn collect_files(inputs: &[PathBuf], cwd: &Path) -> io::Result<Vec<PathBuf>> {
    let mut pending: Vec<_> = inputs.iter().map(|path| absolute_path(path, cwd)).collect();
    let mut files = Vec::new();
    let mut visited = HashSet::new();
    while let Some(path) = pending.pop() {
        if !visited.insert(path.clone()) { continue; }
        let kind = fs::symlink_metadata(&path)?.file_type();
        if kind.is_symlink() { continue; }
        if kind.is_dir() {
            for entry in fs::read_dir(path)? {
                let entry = entry?;
                let kind = entry.file_type()?;
                if kind.is_dir() {
                    if !matches!(entry.file_name().to_str(), Some(".git" | "bin" | "obj")) { pending.push(entry.path()); }
                } else if kind.is_file() && entry.path().extension().is_some_and(|ext| ext == "cs") {
                    pending.push(entry.path());
                }
            }
        } else if kind.is_file() {
            files.push(path);
        }
    }
    Ok(files)
}

fn scan(parsers: &mut Parsers, path: &Path, syntax: &Syntax, skipped: &AtomicUsize, config: &Config, defines: Option<&unity::Defines>, show_suppressed: bool) -> io::Result<Vec<Finding>> {
    let bytes = fs::read(path)?;
    if !may_have_findings(&bytes) {
        skipped.fetch_add(1, Ordering::Relaxed);
        return Ok(Vec::new());
    }
    let src = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes);
    let parsed = preprocess(src, defines);
    let tree = parsers.primary.parse(parsed.as_ref(), None).ok_or_else(|| io::Error::other("parse failed"))?;
    let findings = analyze(parsers, &tree, parsed.as_ref(), src, syntax, config, None, show_suppressed);
    Ok(cli_findings(src, findings))
}

fn analyze(
    parsers: &mut Parsers, tree: &Tree, parsed: &[u8], source: &[u8],
    syntax: &Syntax, config: &Config, recovery_tree: Option<&mut Option<Tree>>, show_suppressed: bool,
) -> Vec<PendingFinding> {
    let primary = tree.root_node();
    let parse_error = primary.has_error();
    let ambiguous_union = !parse_error && recovery::has_ambiguous_union(primary, parsed);
    let mut partial = None;
    let recovered = if parse_error || ambiguous_union {
        let repaired = if parse_error { recovery::repair(&mut parsers.primary, tree, parsed, source).ok() } else { None };
        repaired.map(|repair| (repair, &syntax.primary_kinds)).or_else(|| {
            let extended_parser = parsers.recovery.get_or_insert_with(|| make_parser(&syntax.recovery));
            let previous_recovery = recovery_tree.as_ref().and_then(|tree| tree.as_ref());
            let extended = extended_parser.parse(parsed, previous_recovery)?;
            if let Some(tree) = recovery_tree { *tree = Some(extended.clone()); }
            let (resolved, suffix) = if extended.root_node().has_error() {
                match recovery::repair(extended_parser, &extended, parsed, source) {
                    Ok(repair) => repair,
                    Err(rewritten) => {
                        // Preserve modern constructs for best-effort native diagnostics.
                        partial = Some(rewritten.unwrap_or(extended));
                        return None;
                    }
                }
            } else {
                (extended, Vec::new())
            };
            if ambiguous_union && recovery::has_ambiguous_union(resolved.root_node(), parsed) { return None; }
            Some(((resolved, suffix), &syntax.recovery_kinds))
        })
    } else {
        None
    };
    if parse_error && recovered.is_none() && !may_have_test_or_if(source) && !style::has_list_between_directives(source) {
        return Vec::new();
    }
    let (root, suffix, kinds) = match &recovered {
        Some(((tree, suffix), kinds)) => (tree.root_node(), suffix.as_slice(), *kinds),
        None => partial.as_ref().map_or((primary, &[][..], &syntax.primary_kinds),
            |tree| (tree.root_node(), &[][..], &syntax.recovery_kinds)),
    };
    let completed_source = if suffix.is_empty() { Cow::Borrowed(source) } else { Cow::Owned([source, suffix].concat()) };
    traversal::scan(root, &completed_source, source.len(), kinds, config, show_suppressed)
}

fn cli_findings(source: &[u8], pending: Vec<PendingFinding>) -> Vec<Finding> {
    let mut findings = Vec::with_capacity(pending.len());
    if !pending.is_empty() {
        let starts = line_starts(source);
        for finding in pending {
            let offset = finding.byte_offset;
            let line = starts.partition_point(|&start| start <= offset) - 1;
            let col = String::from_utf8_lossy(&source[starts[line]..offset]).encode_utf16().count() + 1;
            findings.push(Finding { line: line + 1, col, rule: finding.rule, message: finding.message, suppression: finding.suppression });
        }
    }
    findings.sort_by(|a, b| (a.line, a.col, a.rule).cmp(&(b.line, b.col, b.rule)));
    findings
}

fn identifier<'a>(node: Node, src: &'a [u8]) -> Cow<'a, str> {
    let bytes = &src[node.byte_range()];
    String::from_utf8_lossy(bytes.strip_prefix(b"@").unwrap_or(bytes))
}

fn add(findings: &mut Vec<PendingFinding>, node: Node, rule: &'static str, message: String) {
    findings.push(PendingFinding { byte_offset: node.start_byte(), rule, message, suppression: None });
}

fn source_edit(old: &[u8], new: &[u8]) -> Option<InputEdit> {
    let mut start_byte = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    if start_byte == old.len() && start_byte == new.len() { return None; }
    // Keep edit edges on UTF-8 boundaries when two characters share leading or trailing bytes.
    let continuation = |byte: &u8| *byte & 0xc0 == 0x80;
    while start_byte > 0
        && (old.get(start_byte).is_some_and(continuation) || new.get(start_byte).is_some_and(continuation)) {
        start_byte -= 1;
    }
    let mut suffix = old[start_byte..].iter().rev().zip(new[start_byte..].iter().rev())
        .take_while(|(a, b)| a == b).count();
    while old.get(old.len() - suffix).is_some_and(continuation) {
        suffix -= 1;
    }
    let old_end_byte = old.len() - suffix;
    let new_end_byte = new.len() - suffix;
    let start_position = advance(Point::new(0, 0), &old[..start_byte]);
    Some(InputEdit {
        start_byte, old_end_byte, new_end_byte, start_position,
        old_end_position: advance(start_position, &old[start_byte..old_end_byte]),
        new_end_position: advance(start_position, &new[start_byte..new_end_byte]),
    })
}

fn advance(mut point: Point, bytes: &[u8]) -> Point {
    for &byte in bytes {
        if byte == b'\n' {
            point.row += 1;
            point.column = 0;
        } else {
            point.column += 1;
        }
    }
    point
}

fn newline_len(src: &[u8], i: usize) -> usize {
    match src[i] {
        b'\r' => if src.get(i + 1) == Some(&b'\n') { 2 } else { 1 },
        b'\n' => 1,
        0xc2 if src.get(i + 1) == Some(&0x85) => 2,
        0xe2 if src.get(i + 1) == Some(&0x80) && matches!(src.get(i + 2), Some(0xa8 | 0xa9)) => 3,
        _ => 0,
    }
}

fn line_starts(src: &[u8]) -> Vec<usize> {
    let mut starts = vec![0];
    let mut i = 0;
    while i < src.len() {
        let n = newline_len(src, i);
        i += n.max(1);
        if n != 0 { starts.push(i); }
    }
    starts
}


#[derive(Clone, Copy)]
enum Token {
    Code { close: usize, braces: usize, parens: usize },
    Comment,
    String { start: usize, quotes: usize, dollars: usize, verbatim: bool, multiline: bool },
}

// Only active text changes lexer state. Disabled text is directive trivia.
fn preprocess<'a>(src: &'a [u8], defines: Option<&unity::Defines>) -> Cow<'a, [u8]> {
    if !src.contains(&b'#') { return Cow::Borrowed(src); }
    let mut result = src.to_vec();
    let mut symbols = defines.map_or_else(|| Cow::Owned(BTreeSet::new()), |set| Cow::Borrowed(&set.names));
    let mut branches = Vec::new();
    let mut active = true;
    let mut tokens = vec![Token::Code { close: 0, braces: 0, parens: 0 }];
    let mut start = 0;
    while start < src.len() {
        let mut end = start;
        while end < src.len() && newline_len(src, end) == 0 { end += 1; }
        let next = if end < src.len() { end + newline_len(src, end) } else { end };
        let text = String::from_utf8_lossy(&src[start..end]);
        let text = text.trim_start_matches(char::is_whitespace);
        let directive = (!active || matches!(tokens.as_slice(), [Token::Code { close: 0, .. }])) && text.starts_with('#');
        if directive {
            let text = text[1..].trim_start();
            let split = text.find(|c: char| !c.is_alphanumeric() && c != '_').unwrap_or(text.len());
            let (name, rest) = text.split_at(split);
            let rest = rest.split("//").next().unwrap_or("").trim();
            match name {
                "define" if active => { symbols.to_mut().insert(rest.to_owned()); }
                "undef" if active => { symbols.to_mut().remove(rest); }
                "if" => {
                    let enabled = expression(rest, &symbols);
                    branches.push((active, enabled));
                    active &= enabled;
                }
                "elif" => if let Some((parent, taken)) = branches.last_mut() {
                    let enabled = expression(rest, &symbols);
                    active = *parent && !*taken && enabled;
                    *taken |= enabled;
                },
                "else" => if let Some((parent, taken)) = branches.last_mut() {
                    active = *parent && !*taken;
                    *taken = true;
                },
                "endif" => if let Some((parent, _)) = branches.pop() { active = parent; },
                _ => {}
            }
        } else if active {
            lex(&src[start..next], start, &mut tokens);
        }
        if directive || !active { result[start..end].fill(b' '); }
        start = next;
    }
    Cow::Owned(result)
}

fn lex(src: &[u8], offset: usize, tokens: &mut Vec<Token>) {
    let mut i = 0;
    while i < src.len() {
        match *tokens.last().unwrap() {
            Token::Comment => {
                if src[i..].starts_with(b"*/") { tokens.pop(); i += 2; } else { i += 1; }
            }
            Token::String { start, quotes, dollars, verbatim, multiline } => {
                if quotes == 1 && !verbatim && src[i] == b'\\' { i = (i + 2).min(src.len()); }
                else if src[i] == b'"' {
                    let n = src[i..].iter().take_while(|&&c| c == b'"').count();
                    if quotes == 1 && verbatim && n >= 2 { i += 2; }
                    else if n >= quotes { tokens.pop(); i += quotes; }
                    else { i += n; }
                } else if dollars > 0 && src[i] == b'{' {
                    let n = src[i..].iter().take_while(|&&c| c == b'{').count();
                    if quotes == 1 && n >= 2 { i += 2; }
                    else if n >= dollars {
                        i += n;
                        tokens.push(Token::Code { close: dollars, braces: 0, parens: 0 });
                    } else { i += n; }
                } else if quotes == 1 && !verbatim && newline_len(src, i) > 0 {
                    tokens.pop();
                } else if quotes > 1 && !multiline && newline_len(src, i) > 0 {
                    *tokens.last_mut().unwrap() = Token::String { start, quotes, dollars, verbatim, multiline: true };
                    i += 1;
                } else { i += 1; }
            }
            Token::Code { close, braces, parens } => {
                if src[i..].starts_with(b"//") { return; }
                if src[i..].starts_with(b"/*") { tokens.push(Token::Comment); i += 2; continue; }
                if src[i] == b'\'' {
                    i += 1;
                    while i < src.len() && newline_len(src, i) == 0 {
                        if src[i] == b'\\' { i = (i + 2).min(src.len()); }
                        else if src[i] == b'\'' { i += 1; break; }
                        else { i += 1; }
                    }
                    continue;
                }
                if close > 0 && src[i] == b'}' {
                    if braces == 0 && src[i..].iter().take_while(|&&c| c == b'}').count() >= close {
                        tokens.pop(); i += close; continue;
                    }
                    *tokens.last_mut().unwrap() = Token::Code { close, braces: braces.saturating_sub(1), parens };
                } else if close > 0 && src[i] == b'{' {
                    *tokens.last_mut().unwrap() = Token::Code { close, braces: braces + 1, parens };
                } else if close > 0 && matches!(src[i], b'(' | b')') {
                    let parens = if src[i] == b'(' { parens + 1 } else { parens.saturating_sub(1) };
                    *tokens.last_mut().unwrap() = Token::Code { close, braces, parens };
                }
                let mut j = i;
                let mut dollars = 0;
                let mut verbatim = false;
                if src[j] == b'@' { verbatim = true; j += 1; }
                while src.get(j) == Some(&b'$') { dollars += 1; j += 1; }
                if !verbatim && src.get(j) == Some(&b'@') { verbatim = true; j += 1; }
                if src.get(j) == Some(&b'"') {
                    let n = src[j..].iter().take_while(|&&c| c == b'"').count();
                    let quotes = if !verbatim && n >= 3 { n } else { 1 };
                    tokens.push(Token::String { start: offset + i, quotes, dollars, verbatim, multiline: false });
                    i = j + quotes;
                } else { i += 1; }
            }
        }
    }
}

fn expression(text: &str, symbols: &BTreeSet<String>) -> bool {
    struct Expr<'a> { text: &'a str, symbols: &'a BTreeSet<String> }
    impl Expr<'_> {
        fn eat(&mut self, token: &str) -> bool {
            self.text = self.text.trim_start();
            if let Some(rest) = self.text.strip_prefix(token) { self.text = rest; true } else { false }
        }
        fn atom(&mut self) -> Option<bool> {
            if self.eat("!") { return Some(!self.atom()?); }
            if self.eat("(") {
                let value = self.or()?;
                return (self.eat(")") || self.text.is_empty()).then_some(value);
            }
            self.text = self.text.trim_start();
            let end = self.text.find(|c: char| !c.is_alphanumeric() && c != '_').unwrap_or(self.text.len());
            if end == 0 { return None; }
            let name = &self.text[..end]; self.text = &self.text[end..];
            Some(match name { "true" => true, "false" => false, _ => self.symbols.contains(name) })
        }
        fn equal(&mut self) -> Option<bool> {
            let mut value = self.atom()?;
            loop {
                if self.eat("==") { value = value == self.atom()?; }
                else if self.eat("!=") { value = value != self.atom()?; }
                else { return Some(value); }
            }
        }
        fn and(&mut self) -> Option<bool> {
            let mut value = self.equal()?;
            while self.eat("&&") { value &= self.equal()?; }
            Some(value)
        }
        fn or(&mut self) -> Option<bool> {
            let mut value = self.and()?;
            while self.eat("||") { value |= self.and()?; }
            Some(value)
        }
    }
    let mut expr = Expr { text, symbols };
    let value = expr.or();
    value.unwrap_or(false) && expr.text.trim().is_empty()
}

fn may_have_findings(src: &[u8]) -> bool {
    may_have_test_or_if(src) || (src.contains(&b'(') && style::has_list_break(src))
}

fn word_char(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

fn may_have_tests(src: &[u8]) -> bool {
    src.windows(2).any(|word| matches!(word, b"\\u" | b"\\U"))
        || src.iter().position(|&byte| byte == b'[').is_some_and(|open|
            src[open..].split(|&byte| !word_char(byte)).any(traversal::is_test_attribute))
}

fn may_have_test_or_if(src: &[u8]) -> bool {
    may_have_tests(src) || may_have_if(src)
}

fn may_have_if(src: &[u8]) -> bool {
    // A misplaced directive is normally trivia. Interpolation holes can still contain an if token.
    let interpolated = || src.windows(2).any(|bytes| bytes == b"$\"") || src.windows(3).any(|bytes| bytes == b"$@\"");
    src.windows(2).enumerate().any(|(i, word)| word == b"if" &&
        (i == 0 || !word_char(src[i - 1])) && (i + 2 == src.len() || !word_char(src[i + 2]))
        && (i == 0 || src[i - 1] != b'#' || interpolated()))
}
