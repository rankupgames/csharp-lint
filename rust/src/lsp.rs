use std::borrow::Cow;
use std::collections::HashMap;
use std::io::{self, BufRead, BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tree_sitter::Tree;

use super::{
    absolute_path, analyze, may_have_findings, preprocessor::preprocess, source_edit, unity,
    Config, PendingFinding, Syntax,
};

struct Document {
    text: String,
    version: i32,
    parsed: Option<ParsedDocument>,
}

struct ParsedDocument {
    // Keep the original trees so speculative repairs cannot affect the next edit.
    tree: Tree,
    recovery: Option<Tree>,
    preprocessed: Option<Vec<u8>>,
}

#[derive(Deserialize, Serialize)]
struct Position {
    line: usize,
    character: usize,
}

#[derive(Deserialize, Serialize)]
struct Range {
    start: Position,
    end: Position,
}

#[derive(Serialize)]
struct Diagnostic {
    range: Range,
    severity: u8,
    code: &'static str,
    source: &'static str,
    message: String,
}

#[derive(Deserialize)]
struct Change {
    range: Option<Range>,
    text: String,
}

#[derive(Deserialize)]
struct TextDocument {
    uri: String,
    version: i32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Open {
    text_document: OpenDocument,
}

#[derive(Deserialize)]
struct OpenDocument {
    #[serde(flatten)]
    document: TextDocument,
    text: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Changes {
    text_document: TextDocument,
    content_changes: Vec<Change>,
}

#[derive(PartialEq)]
enum State {
    Starting,
    Running,
    Shutdown,
}

pub fn run(config: &Config, unity_dir: Option<&Path>) -> io::Result<bool> {
    let cwd = std::env::current_dir()?;
    let sources = unity_dir
        .map(|dir| unity::load(dir, &cwd, std::slice::from_ref(&cwd), false))
        .transpose()?;
    let syntax = Syntax::new();
    let mut parsers = syntax.parsers();
    let mut documents: HashMap<String, Document> = HashMap::new();
    let mut state = State::Starting;
    let mut input = BufReader::new(io::stdin().lock());
    let mut output = BufWriter::new(io::stdout().lock());

    while let Some(body) = read_message(&mut input)? {
        let mut message: Value = match serde_json::from_slice(&body) {
            Ok(message) => message,
            Err(_) => {
                send_error(&mut output, &Value::Null, -32700, "Invalid JSON")?;
                continue;
            }
        };
        let method = message.get_mut("method").map(Value::take);
        let method = method.as_ref().and_then(Value::as_str);
        let id = message.get("id");
        if message.get("jsonrpc").and_then(Value::as_str) != Some("2.0") || method.is_none() {
            send_error(
                &mut output,
                id.unwrap_or(&Value::Null),
                -32600,
                "Invalid request",
            )?;
            continue;
        }
        let method = method.expect("validated method");
        if let Some(id) = id {
            match (&state, method) {
                (State::Starting, "initialize") => {
                    state = State::Running;
                    send(
                        &mut output,
                        &json!({"jsonrpc": "2.0", "id": id, "result": {"capabilities": {
                            "positionEncoding": "utf-16",
                            "textDocumentSync": {"openClose": true, "change": 2}
                        }}}),
                    )?;
                }
                (State::Running, "shutdown") => {
                    state = State::Shutdown;
                    send(
                        &mut output,
                        &json!({"jsonrpc": "2.0", "id": id, "result": null}),
                    )?;
                }
                (State::Starting, _) => {
                    send_error(&mut output, id, -32002, "Server has yet to initialize")?
                }
                (State::Shutdown, _) | (_, "initialize") => {
                    send_error(&mut output, id, -32600, "Invalid request")?
                }
                _ => send_error(&mut output, id, -32601, "Method not found")?,
            }
            continue;
        }
        if method == "exit" {
            return Ok(state != State::Shutdown);
        }
        if state != State::Running {
            continue;
        }
        let params = message
            .get_mut("params")
            .map(Value::take)
            .unwrap_or(Value::Null);
        let (uri, version, text) = match method {
            "textDocument/didOpen" => {
                let Some(Open {
                    text_document: OpenDocument { document, text },
                }) = parameters(params)
                else {
                    continue;
                };
                (document.uri, document.version, text)
            }
            "textDocument/didChange" => {
                let Some(Changes {
                    text_document,
                    content_changes,
                }) = parameters(params)
                else {
                    continue;
                };
                let Some(document) = documents.get(&text_document.uri) else {
                    continue;
                };
                if text_document.version <= document.version {
                    continue;
                }
                let Some(text) = apply_changes(&document.text, content_changes) else {
                    eprintln!(
                        "rug-scan: invalid textDocument/didChange range for {}",
                        text_document.uri
                    );
                    documents.remove(&text_document.uri);
                    publish(
                        &mut output,
                        &text_document.uri,
                        Some(text_document.version),
                        Vec::new(),
                    )?;
                    continue;
                };
                (text_document.uri, text_document.version, text)
            }
            "textDocument/didClose" => {
                if let Some(uri) = params.pointer("/textDocument/uri").and_then(Value::as_str) {
                    if documents.remove(uri).is_some() {
                        publish(&mut output, uri, None, Vec::new())?;
                    }
                }
                continue;
            }
            _ => continue,
        };
        let Some(path) = file_path(&uri, &cwd) else {
            continue;
        };
        if path.extension().is_none_or(|ext| ext != "cs") {
            continue;
        }
        let defines = match &sources {
            Some(sources) => match sources.get(&path) {
                Some(defines) => Some(defines.as_ref()),
                None => continue,
            },
            None => None,
        };
        let previous = documents.remove(&uri);
        let source = strip_bom(&text);
        let (parsed_document, findings) = if may_have_findings(source) {
            let parsed = preprocess(source, defines);
            let (edited, mut recovery_tree) = previous
                .and_then(|document| {
                    let ParsedDocument {
                        mut tree,
                        mut recovery,
                        preprocessed,
                    } = document.parsed?;
                    let old = preprocessed
                        .as_deref()
                        .unwrap_or_else(|| strip_bom(&document.text));
                    if let Some(edit) = source_edit(old, &parsed) {
                        tree.edit(&edit);
                        if let Some(recovery) = &mut recovery {
                            recovery.edit(&edit);
                        }
                    }
                    Some((Some(tree), recovery))
                })
                .unwrap_or_default();
            let tree = parsers
                .primary
                .parse(parsed.as_ref(), edited.as_ref())
                .ok_or_else(|| io::Error::other("parse failed"))?;
            let findings = analyze(
                &mut parsers,
                &tree,
                &parsed,
                source,
                &syntax,
                config,
                Some(&mut recovery_tree),
                false,
            );
            let preprocessed = match parsed {
                Cow::Owned(bytes) => Some(bytes),
                Cow::Borrowed(_) => None,
            };
            (
                Some(ParsedDocument {
                    tree,
                    recovery: recovery_tree,
                    preprocessed,
                }),
                findings,
            )
        } else {
            (None, Vec::new())
        };
        let diagnostics = diagnostics(&text, source, findings)?;
        publish(&mut output, &uri, Some(version), diagnostics)?;
        documents.insert(
            uri,
            Document {
                text,
                version,
                parsed: parsed_document,
            },
        );
    }
    Ok(false)
}

fn parameters<T: serde::de::DeserializeOwned>(value: Value) -> Option<T> {
    serde_json::from_value(value)
        .map_err(|error| eprintln!("rug-scan: invalid LSP notification: {error}"))
        .ok()
}

fn strip_bom(text: &str) -> &[u8] {
    text.strip_prefix('\u{feff}').unwrap_or(text).as_bytes()
}

fn apply_changes(original: &str, changes: Vec<Change>) -> Option<String> {
    let mut text = Cow::Borrowed(original);
    for change in changes {
        if let Some(range) = change.range {
            let starts = editor_lines(&text);
            let start = editor_offset(&text, &starts, &range.start)?;
            let end = editor_offset(&text, &starts, &range.end)?;
            if start > end {
                return None;
            }
            text.to_mut().replace_range(start..end, &change.text);
        } else {
            text = Cow::Owned(change.text);
        }
    }
    Some(text.into_owned())
}

fn editor_lines(text: &str) -> Vec<usize> {
    let mut starts = vec![0];
    let mut bytes = text.bytes().enumerate().peekable();
    while let Some((index, byte)) = bytes.next() {
        if byte == b'\r' && bytes.peek().is_some_and(|&(_, next)| next == b'\n') {
            starts.push(index + 2);
            bytes.next();
        } else if matches!(byte, b'\n' | b'\r') {
            starts.push(index + 1);
        }
    }
    starts
}

fn editor_offset(text: &str, starts: &[usize], position: &Position) -> Option<usize> {
    let start = *starts.get(position.line)?;
    let end = starts.get(position.line + 1).copied().unwrap_or(text.len());
    let line = text[start..end].trim_end_matches(['\r', '\n']);
    utf16_offset(line, position.character)
        .or_else(|| (position.character > line.encode_utf16().count()).then_some(line.len()))
        .map(|offset| start + offset)
}

fn utf16_offset(text: &str, character: usize) -> Option<usize> {
    let mut units = 0;
    for (offset, ch) in text.char_indices() {
        if units == character {
            return Some(offset);
        }
        units += ch.len_utf16();
        if units > character {
            return None;
        }
    }
    (units == character).then_some(text.len())
}

fn diagnostics(
    text: &str,
    source: &[u8],
    mut findings: Vec<PendingFinding>,
) -> io::Result<Vec<Diagnostic>> {
    if findings.is_empty() {
        return Ok(Vec::new());
    }
    let source_start = text.len() - source.len();
    let editor_lines = editor_lines(text);
    findings.sort_by_key(|finding| (finding.byte_offset, finding.rule));
    findings
        .into_iter()
        .map(|finding| {
            let offset = finding.byte_offset + source_start;
            if offset > text.len() || !text.is_char_boundary(offset) {
                return Err(io::Error::other("diagnostic outside its document"));
            }
            let line = editor_lines.partition_point(|&start| start <= offset) - 1;
            let character = text[editor_lines[line]..offset].encode_utf16().count();
            let width = text[offset..]
                .chars()
                .next()
                .filter(|&c| c != '\r' && c != '\n')
                .map_or(0, char::len_utf16);
            Ok(Diagnostic {
                range: Range {
                    start: Position { line, character },
                    end: Position {
                        line,
                        character: character + width,
                    },
                },
                severity: 2,
                code: finding.rule,
                source: "rug-scan",
                message: finding.message,
            })
        })
        .collect()
}

fn file_path(uri: &str, cwd: &Path) -> Option<PathBuf> {
    let uri = uri.strip_prefix("file://")?;
    let (host, path) = uri.split_at(uri.find('/')?);
    if path.contains(['?', '#']) {
        return None;
    }
    let path = decode_path(path)?;
    let path = if host.is_empty() || host.eq_ignore_ascii_case("localhost") {
        if cfg!(windows) {
            path.strip_prefix('/')?.to_owned()
        } else {
            path
        }
    } else if cfg!(windows) && !host.contains(['\\', ':', '@', '?', '#']) {
        format!("//{host}{path}")
    } else {
        return None;
    };
    let path = Path::new(&path);
    path.is_absolute().then(|| absolute_path(path, cwd))
}

fn decode_path(path: &str) -> Option<String> {
    let mut bytes = path.bytes();
    let mut result = Vec::with_capacity(path.len());
    while let Some(byte) = bytes.next() {
        let decoded = if byte == b'%' {
            let high = char::from(bytes.next()?).to_digit(16)?;
            let low = char::from(bytes.next()?).to_digit(16)?;
            (high * 16 + low) as u8
        } else {
            byte
        };
        if decoded == 0 {
            return None;
        }
        result.push(decoded);
    }
    String::from_utf8(result).ok()
}

fn read_message(input: &mut impl BufRead) -> io::Result<Option<Vec<u8>>> {
    const MAX_HEADERS: u64 = 8192;
    const MAX_MESSAGE: usize = 32 * 1024 * 1024;
    let invalid = || io::Error::new(io::ErrorKind::InvalidData, "invalid LSP message header");
    let mut length = None;
    let mut line = String::new();
    let mut headers = input.take(MAX_HEADERS);
    loop {
        line.clear();
        if headers.read_line(&mut line)? == 0 {
            if headers.limit() == MAX_HEADERS {
                return Ok(None);
            }
            return Err(invalid());
        }
        if line == "\r\n" {
            break;
        }
        let (name, value) = line
            .strip_suffix("\r\n")
            .and_then(|line| line.split_once(':'))
            .ok_or_else(invalid)?;
        if name.eq_ignore_ascii_case("Content-Length") {
            if length.is_some() {
                return Err(invalid());
            }
            length = value
                .trim()
                .parse::<usize>()
                .ok()
                .filter(|&size| size <= MAX_MESSAGE);
            if length.is_none() {
                return Err(invalid());
            }
        }
    }
    let mut bytes = vec![0; length.ok_or_else(invalid)?];
    input.read_exact(&mut bytes)?;
    Ok(Some(bytes))
}

fn send(output: &mut impl Write, message: &impl Serialize) -> io::Result<()> {
    let bytes = serde_json::to_vec(message)?;
    write!(output, "Content-Length: {}\r\n\r\n", bytes.len())?;
    output.write_all(&bytes)?;
    output.flush()
}

fn send_error(output: &mut impl Write, id: &Value, code: i32, message: &str) -> io::Result<()> {
    send(
        output,
        &json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}}),
    )
}

fn publish(
    output: &mut impl Write,
    uri: &str,
    version: Option<i32>,
    diagnostics: Vec<Diagnostic>,
) -> io::Result<()> {
    #[derive(Serialize)]
    struct Params<'a> {
        uri: &'a str,
        #[serde(skip_serializing_if = "Option::is_none")]
        version: Option<i32>,
        diagnostics: Vec<Diagnostic>,
    }
    #[derive(Serialize)]
    struct Notification<'a> {
        jsonrpc: &'static str,
        method: &'static str,
        params: Params<'a>,
    }
    send(
        output,
        &Notification {
            jsonrpc: "2.0",
            method: "textDocument/publishDiagnostics",
            params: Params {
                uri,
                version,
                diagnostics,
            },
        },
    )
}
