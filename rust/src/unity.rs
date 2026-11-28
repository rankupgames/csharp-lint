use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::absolute_path;

pub struct Defines {
    pub names: BTreeSet<String>,
    pub fingerprint: u64,
}

/// Reads Unity's generated, one-argument-per-line compiler response files.
/// Source arguments are relative to the compiler's working directory, the Unity project root.
pub fn load(dir: &Path, root: &Path, inputs: &[PathBuf]) -> io::Result<HashMap<PathBuf, Arc<Defines>>> {
    let mut inputs: Vec<_> = inputs.iter().map(|path| (absolute_path(path, root), false)).collect();
    let mut sources: HashMap<_, Arc<Defines>> = HashMap::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if !entry.file_type()?.is_file() || path.extension().and_then(|ext| ext.to_str()) != Some("rsp")
            || path.to_string_lossy().ends_with(".mvfrm.rsp")
        {
            continue;
        }
        let mut names = BTreeSet::new();
        let mut files = Vec::new();
        let response = fs::read_to_string(&path)?;
        for line in response.trim_start_matches('\u{feff}').lines().map(str::trim) {
            if let Some(value) = ["-define:", "/define:", "-d:", "/d:"]
                .iter()
                .find_map(|prefix| line.strip_prefix(prefix))
            {
                for name in unquote(value).split([',', ';']).map(str::trim) {
                    let mut bytes = name.bytes();
                    if !bytes.next().is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
                        || !bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_')
                        || matches!(name, "true" | "false")
                    {
                        return Err(invalid(&path, format!("invalid compiler define {name:?}")));
                    }
                    names.insert(name.to_owned());
                }
            } else if line.starts_with('@') {
                return Err(invalid(&path, "nested response files are unsupported"));
            } else if let Some(source) = source_argument(line) {
                let normalized = if source.contains('\\') {
                    Cow::Owned(source.replace('\\', "/"))
                } else {
                    Cow::Borrowed(source)
                };
                let source_path = absolute_path(Path::new(normalized.as_ref()), root);
                let mut selected = false;
                for (input, matched) in &mut inputs {
                    if source_path.starts_with(input) {
                        *matched = true;
                        selected = true;
                    }
                }
                if selected {
                    files.push(source_path);
                }
            }
        }
        if files.is_empty() {
            continue;
        }
        let mut hash = DefaultHasher::new();
        names.hash(&mut hash);
        let defines = Arc::new(Defines { names, fingerprint: hash.finish() });
        for file in files {
            match sources.entry(file) {
                std::collections::hash_map::Entry::Vacant(entry) => {
                    entry.insert(Arc::clone(&defines));
                }
                std::collections::hash_map::Entry::Occupied(entry) if entry.get().names != defines.names => {
                    return Err(invalid(&path, format!("conflicting defines for {}", entry.key().display())));
                }
                _ => {}
            }
        }
    }
    if let Some((input, _)) = inputs.iter().find(|(_, matched)| !matched) {
        return Err(invalid(dir, format!("no compiled C# sources match {}", input.display())));
    }
    Ok(sources)
}

pub fn source_metadata(path: &Path) -> io::Result<fs::Metadata> {
    let metadata = fs::symlink_metadata(path)
        .map_err(|error| io::Error::new(error.kind(), format!("{}: {error}", path.display())))?;
    if !metadata.is_file() {
        return Err(invalid(path, "not a regular C# file"));
    }
    Ok(metadata)
}

fn source_argument(line: &str) -> Option<&str> {
    let source = unquote(line);
    let is_switch = source == line && (line.starts_with(['-', '#'])
        || line.strip_prefix('/').and_then(|arg| arg.split_once(':'))
            .is_some_and(|(name, _)| !name.contains(['/', '\\'])));
    (!is_switch && source.ends_with(".cs") && !source.contains('"')).then_some(source)
}

fn unquote(value: &str) -> &str {
    value.strip_prefix('"').and_then(|rest| rest.strip_suffix('"')).unwrap_or(value)
}

fn invalid(path: &Path, reason: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("{}: {reason}", path.display()))
}
