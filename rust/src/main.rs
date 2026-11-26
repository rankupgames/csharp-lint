mod cache;
mod config;
mod traversal;

use std::borrow::Cow;
use std::collections::HashSet;
use std::fs;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use rayon::prelude::*;
use tree_sitter::{Node, Parser};
use config::Config;

#[derive(Clone)]
struct Finding {
    line: usize,
    col: usize,
    rule: &'static str,
    message: String,
}

struct PendingFinding {
    byte_offset: usize,
    rule: &'static str,
    message: String,
}

const BUILD_ID: &str = concat!(env!("CARGO_PKG_VERSION"), ":8c0abe0b84a3681d3e6852ce2e2a1eecb4f731c5");
const HELP: &str = "Usage: rug-scan [--config FILE] [--deny-warnings] [--cache FILE] [--roslyn FILE | --pure] [PATH ...]";

fn main() {
    let start = Instant::now();
    let result = (|| {
        let mut inputs = Vec::new();
        let mut cache_path = None;
        let mut roslyn = None;
        let mut config_path = None;
        let mut deny_warnings = false;
        let mut pure = false;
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
            } else if arg == "--pure" {
                pure = true;
            } else if arg == "--config" {
                if config_path.is_some() { return Err(io::Error::new(io::ErrorKind::InvalidInput, "duplicate --config")); }
                config_path = Some(PathBuf::from(args.next().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "--config requires a file"))?));
            } else if arg == "--cache" {
                if cache_path.is_some() { return Err(io::Error::new(io::ErrorKind::InvalidInput, "duplicate --cache")); }
                cache_path = Some(PathBuf::from(args.next().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "--cache requires a file"))?));
            } else if arg == "--roslyn" {
                if roslyn.is_some() { return Err(io::Error::new(io::ErrorKind::InvalidInput, "duplicate --roslyn")); }
                roslyn = Some(PathBuf::from(args.next().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "--roslyn requires a binary"))?));
            } else if arg.to_string_lossy().starts_with("--") {
                return Err(io::Error::new(io::ErrorKind::InvalidInput, format!("unknown option: {}", arg.to_string_lossy())));
            } else { inputs.push(PathBuf::from(arg)); }
        }
        if inputs.is_empty() { inputs.push(PathBuf::from(".")); }
        if pure && roslyn.is_some() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "--pure and --roslyn cannot be combined"));
        }
        if !pure && roslyn.is_none() {
            roslyn = bundled_roslyn()?;
        }
        let config = Config::load(config_path.as_deref())?;
        run(&inputs, cache_path.as_deref(), roslyn.as_deref(), &config, start)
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

fn bundled_roslyn() -> io::Result<Option<PathBuf>> {
    let mut directory = std::env::current_exe()?;
    directory.pop();
    directory.push("roslyn");
    match fs::metadata(&directory) {
        Ok(_) => Ok(Some(directory.join(format!("RugScan{}", std::env::consts::EXE_SUFFIX)))),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn fallback_identity(binary: &Path) -> io::Result<String> {
    let apphost = cache::metadata_id(&fs::metadata(binary)?)?;
    let assembly = binary.with_extension("dll");
    let mut hash = DefaultHasher::new();
    match fs::read(&assembly) {
        Ok(bytes) => bytes.hash(&mut hash),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    Ok(format!("{}:{apphost}:{:016x}", binary.display(), hash.finish()))
}

fn run(inputs: &[PathBuf], cache_path: Option<&Path>, roslyn: Option<&Path>, config: &Config, start: Instant) -> io::Result<usize> {
    let cwd = std::env::current_dir()?;
    let roslyn = roslyn.map(fs::canonicalize).transpose()?;
    let roslyn = roslyn.as_deref();
    let files = collect_files(inputs, &cwd)?;
    let language = tree_sitter_c_sharp::LANGUAGE.into();
    let kinds = traversal::Kinds::new(&language);
    let skipped = AtomicUsize::new(0);
    let cached = AtomicUsize::new(0);
    let config_json = serde_json::to_string(config)?;
    let mut config_hash = DefaultHasher::new();
    config_json.hash(&mut config_hash);
    let config_id = config_hash.finish();
    let build_id = match (cache_path, roslyn) {
        (Some(_), Some(binary)) => format!("{BUILD_ID}:hybrid:{}:{config_id:016x}", fallback_identity(binary)?),
        _ => format!("{BUILD_ID}:pure:{config_id:016x}"),
    };
    let mut cache = cache_path.map(|path| cache::Cache::load(path, &build_id)).transpose()?;
    let scans: io::Result<Vec<_>> = files
        .par_iter()
        .map_init(
            || {
                let mut parser = Parser::new();
                parser.set_language(&language).expect("C# grammar");
                parser
            },
            |parser, path| {
                let Some(cache) = cache.as_ref() else { return scan(parser, path, &kinds, &skipped, roslyn.is_some(), config).map(|findings| (findings, None)); };
                let before = fs::metadata(path)?;
                if let Some(findings) = cache.lookup(path, &before)? {
                    cached.fetch_add(1, Ordering::Relaxed);
                    return Ok((Some(findings.to_vec()), None));
                }
                let findings = scan(parser, path, &kinds, &skipped, roslyn.is_some(), config)?;
                let after = fs::metadata(path)?;
                if !cache::same_metadata(&before, &after)? { return Err(io::Error::other(format!("file changed during scan: {}", path.display()))); }
                Ok((findings, Some(after)))
            },
        )
        .collect();
    let mut scans = scans?;
    let error_files: Vec<_> = files.iter().zip(&scans).filter_map(|(path, (findings, _))| findings.is_none().then_some(path)).collect();
    if !error_files.is_empty() {
        let binary = roslyn.expect("hybrid error files");
        let mut paths = Vec::new();
        if !config.assertions.is_empty() {
            paths.extend_from_slice(config_json.as_bytes());
            paths.push(0);
        }
        for path in &error_files {
            let text = path.to_str().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "RugScan path is not UTF-8"))?;
            paths.extend_from_slice(text.as_bytes());
            paths.push(0);
        }
        let stdin_mode = if config.assertions.is_empty() { "-" } else { "--configured-stdin" };
        let mut child = Command::new(binary).arg(stdin_mode).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()
            .map_err(|error| io::Error::other(format!("RugScan {} failed: {error}", binary.display())))?;
        let written = child.stdin.take().expect("piped stdin").write_all(&paths);
        if let Err(error) = written {
            let _ = child.kill();
            let _ = child.wait();
            return Err(io::Error::other(format!("RugScan stdin failed: {error}")));
        }
        let result = child.wait_with_output()?;
        if !result.status.success() {
            return Err(io::Error::other(format!("RugScan {} exited {}: {}", binary.display(), result.status, String::from_utf8_lossy(&result.stderr).trim())));
        }
        let mut by_path: std::collections::HashMap<_, _> = files.iter().zip(&mut scans)
            .filter(|(_, (findings, _))| findings.is_none())
            .map(|(path, (findings, _))| (relative_path(path, &cwd), findings.insert(Vec::new()))).collect();
        let text = std::str::from_utf8(&result.stdout).map_err(|_| io::Error::other("invalid RugScan UTF-8 output"))?;
        for row in text.lines() {
            let invalid = || io::Error::other(format!("invalid RugScan finding: {row}"));
            let (position, diagnostic) = row.rsplit_once("): warning ").ok_or_else(invalid)?;
            let (path, coordinates) = position.rsplit_once('(').ok_or_else(invalid)?;
            let (line, col) = coordinates.split_once(',').ok_or_else(invalid)?;
            let line = line.parse::<usize>().ok().filter(|&value| value > 0).ok_or_else(invalid)?;
            let col = col.parse::<usize>().ok().filter(|&value| value > 0).ok_or_else(invalid)?;
            let (rule, message) = diagnostic.split_once(": ").ok_or_else(invalid)?;
            let rule = match rule { "RUG0013" => "RUG0013", "RUG1001" => "RUG1001", "RUG1003" => "RUG1003", _ => return Err(invalid()) };
            by_path.get_mut(path).ok_or_else(invalid)?.push(Finding { line, col, rule, message: message.to_owned() });
        }
        for findings in by_path.values_mut() {
            findings.sort_by(|a, b| (a.line, a.col, a.rule).cmp(&(b.line, b.col, b.rule)));
        }
        if cache.is_some() {
            for (path, (_, metadata)) in files.iter().zip(&scans) {
                if let Some(before) = metadata {
                    if !cache::same_metadata(before, &fs::metadata(path)?)? {
                        return Err(io::Error::other(format!("file changed during Roslyn scan: {}", path.display())));
                    }
                }
            }
        }
    }
    if let (Some(cache), Some(path)) = (cache.as_mut(), cache_path) {
        for (file, (findings, metadata)) in files.iter().zip(&scans) {
            if let Some(metadata) = metadata { cache.insert(file, metadata, findings.as_ref().expect("resolved findings").clone())?; }
        }
        cache.save(path, &build_id)?;
    }
    let count: usize = scans.iter().map(|(findings, _)| findings.as_ref().expect("resolved findings").len()).sum();
    let mut output = io::BufWriter::new(io::stdout().lock());
    for (path, (findings, _)) in files.iter().zip(scans) {
        let relative = relative_path(path, &cwd);
        for f in findings.expect("resolved findings") {
            writeln!(output, "{relative}({},{}): warning {}: {}", f.line, f.col, f.rule, f.message)?;
        }
    }
    output.flush()?;
    if roslyn.is_some() { eprintln!("{} parse errors sent to Roslyn", error_files.len()); }
    eprintln!("{} files, {count} findings, {} skipped, {} cached, {} ms", files.len(), skipped.load(Ordering::Relaxed), cached.load(Ordering::Relaxed), start.elapsed().as_millis());
    Ok(count)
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

fn relative_path(path: &Path, cwd: &Path) -> String {
    let mut path_parts = path.components().peekable();
    let mut cwd_parts = cwd.components().peekable();
    while path_parts.peek().is_some() && path_parts.peek() == cwd_parts.peek() {
        path_parts.next(); cwd_parts.next();
    }
    let mut result = PathBuf::new();
    for _ in cwd_parts { result.push(".."); }
    for part in path_parts { result.push(part.as_os_str()); }
    result.to_string_lossy().replace(std::path::MAIN_SEPARATOR, "/")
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
    files.sort_by_cached_key(|path| relative_path(path, cwd).into_bytes());
    Ok(files)
}

fn scan(parser: &mut Parser, path: &Path, kinds: &traversal::Kinds, skipped: &AtomicUsize, hybrid: bool, config: &Config) -> io::Result<Option<Vec<Finding>>> {
    let bytes = fs::read(path)?;
    if !may_have_findings(&bytes) {
        skipped.fetch_add(1, Ordering::Relaxed);
        return Ok(Some(Vec::new()));
    }
    let src = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes);
    let parsed = preprocess(src);
    let tree = parser.parse(parsed.as_ref(), None).ok_or_else(|| io::Error::other("parse failed"))?;
    if hybrid && tree.root_node().has_error() { return Ok(None); }
    let pending = traversal::scan(tree.root_node(), src, kinds, config);
    let mut findings = Vec::with_capacity(pending.len());
    if !pending.is_empty() {
        let starts = line_starts(src);
        for finding in pending {
            let offset = finding.byte_offset;
            let line = starts.partition_point(|&start| start <= offset) - 1;
            let col = String::from_utf8_lossy(&src[starts[line]..offset]).encode_utf16().count() + 1;
            findings.push(Finding { line: line + 1, col, rule: finding.rule, message: finding.message });
        }
    }
    findings.sort_by(|a, b| (a.line, a.col, a.rule).cmp(&(b.line, b.col, b.rule)));
    Ok(Some(findings))
}

fn identifier<'a>(node: Node, src: &'a [u8]) -> Cow<'a, str> {
    let bytes = &src[node.byte_range()];
    String::from_utf8_lossy(bytes.strip_prefix(b"@").unwrap_or(bytes))
}

fn add(findings: &mut Vec<PendingFinding>, node: Node, rule: &'static str, message: String) {
    findings.push(PendingFinding { byte_offset: node.start_byte(), rule, message });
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
    Code { close: usize, braces: usize },
    Comment,
    String { quotes: usize, dollars: usize, verbatim: bool },
}

// Only active text changes lexer state. Disabled text is directive trivia.
fn preprocess(src: &[u8]) -> Cow<'_, [u8]> {
    if !src.contains(&b'#') { return Cow::Borrowed(src); }
    let mut result = src.to_vec();
    let mut symbols = HashSet::new();
    let mut branches = Vec::new();
    let mut active = true;
    let mut tokens = vec![Token::Code { close: 0, braces: 0 }];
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
                "define" if active => { symbols.insert(rest.to_owned()); }
                "undef" if active => { symbols.remove(rest); }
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
            lex(&src[start..next], &mut tokens);
        }
        if directive || !active { result[start..end].fill(b' '); }
        start = next;
    }
    Cow::Owned(result)
}

fn lex(src: &[u8], tokens: &mut Vec<Token>) {
    let mut i = 0;
    while i < src.len() {
        match *tokens.last().unwrap() {
            Token::Comment => {
                if src[i..].starts_with(b"*/") { tokens.pop(); i += 2; } else { i += 1; }
            }
            Token::String { quotes, dollars, verbatim } => {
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
                        tokens.push(Token::Code { close: dollars, braces: 0 });
                    } else { i += n; }
                } else if quotes == 1 && !verbatim && newline_len(src, i) > 0 {
                    tokens.pop();
                } else { i += 1; }
            }
            Token::Code { close, braces } => {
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
                    *tokens.last_mut().unwrap() = Token::Code { close, braces: braces.saturating_sub(1) };
                } else if close > 0 && src[i] == b'{' {
                    *tokens.last_mut().unwrap() = Token::Code { close, braces: braces + 1 };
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
                    tokens.push(Token::String { quotes, dollars, verbatim });
                    i = j + quotes;
                } else { i += 1; }
            }
        }
    }
}

fn expression(text: &str, symbols: &HashSet<String>) -> bool {
    struct Expr<'a> { text: &'a str, symbols: &'a HashSet<String> }
    impl Expr<'_> {
        fn eat(&mut self, token: &str) -> bool {
            self.text = self.text.trim_start();
            if let Some(rest) = self.text.strip_prefix(token) { self.text = rest; true } else { false }
        }
        fn atom(&mut self) -> Option<bool> {
            if self.eat("!") { return Some(!self.atom()?); }
            if self.eat("(") { let value = self.or()?; return self.eat(")").then_some(value); }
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
    if src.windows(2).any(|word| word == b"\\u" || word == b"\\U") ||
        [b"Fact".as_slice(), b"Theory", b"Test"].iter().any(|name| src.windows(name.len()).any(|word| word == *name)) {
        return true;
    }
    let word_char = |c: u8| c.is_ascii_alphanumeric() || c == b'_';
    let mut count = 0;
    for (i, word) in src.windows(2).enumerate() {
        if word == b"if" && (i == 0 || !word_char(src[i - 1])) &&
            (i + 2 == src.len() || !word_char(src[i + 2])) {
            count += 1;
            if count == 3 { return true; }
        }
    }
    false
}
