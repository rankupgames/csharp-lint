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

struct SourceFilter {
    path: PathBuf,
    resolved: Option<PathBuf>,
    matched: bool,
}

/// Reads Unity's generated, one-argument-per-line compiler response files.
/// Source arguments are relative to the compiler's working directory, the Unity project root.
pub fn load(
    dir: &Path,
    root: &Path,
    inputs: &[PathBuf],
    resolve_paths: bool,
) -> io::Result<HashMap<PathBuf, Arc<Defines>>> {
    let mut filters = Vec::with_capacity(inputs.len());
    for input in inputs {
        let path = absolute_path(input, root);
        let resolved = resolve_paths.then(|| fs::canonicalize(&path)).transpose()?;
        filters.push(SourceFilter {
            path,
            resolved,
            matched: false,
        });
    }
    let mut sources: HashMap<_, Arc<Defines>> = HashMap::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if !entry.file_type()?.is_file()
            || path.extension().and_then(|ext| ext.to_str()) != Some("rsp")
            || path.to_string_lossy().ends_with(".mvfrm.rsp")
        {
            continue;
        }
        let mut names = BTreeSet::new();
        let mut files = Vec::new();
        let response = fs::read_to_string(&path)?;
        for line in response
            .trim_start_matches('\u{feff}')
            .lines()
            .map(str::trim)
        {
            if let Some(value) = ["-define:", "/define:", "-d:", "/d:"]
                .iter()
                .find_map(|prefix| line.strip_prefix(prefix))
            {
                for name in unquote(value).split([',', ';']).map(str::trim) {
                    let mut bytes = name.bytes();
                    if !bytes
                        .next()
                        .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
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
                if select_source(&source_path, &mut filters) {
                    files.push(source_path);
                }
            }
        }
        if files.is_empty() {
            continue;
        }
        let mut hash = DefaultHasher::new();
        names.hash(&mut hash);
        let defines = Arc::new(Defines {
            names,
            fingerprint: hash.finish(),
        });
        for file in files {
            insert_source(&mut sources, file, Arc::clone(&defines), &path)?;
        }
    }
    if let Some(filter) = filters.iter().find(|filter| !filter.matched) {
        return Err(invalid(
            dir,
            format!("no compiled C# sources match {}", filter.path.display()),
        ));
    }
    Ok(sources)
}

fn select_source(path: &Path, filters: &mut [SourceFilter]) -> bool {
    let mut resolved = None;
    let mut selected = false;
    for filter in filters {
        if path.starts_with(&filter.path)
            || filter.resolved.as_ref().is_some_and(|input| {
                resolved
                    .get_or_insert_with(|| resolve_for_selection(path))
                    .as_ref()
                    .is_some_and(|source| source.starts_with(input))
            })
        {
            filter.matched = true;
            selected = true;
        }
    }
    selected
}

fn resolve_for_selection(path: &Path) -> Option<PathBuf> {
    // Keep missing descendants of a selected directory in the scan so validation reports them.
    path.ancestors().find_map(|ancestor| {
        let resolved = fs::canonicalize(ancestor).ok()?;
        let rest = path.strip_prefix(ancestor).expect("source ancestor");
        Some(resolved.join(rest))
    })
}

pub fn resolve_source_paths(
    sources: HashMap<PathBuf, Arc<Defines>>,
) -> io::Result<HashMap<PathBuf, Arc<Defines>>> {
    let mut resolved = HashMap::with_capacity(sources.len());
    for (path, defines) in sources {
        source_metadata(&path)?;
        insert_source(&mut resolved, fs::canonicalize(&path)?, defines, &path)?;
    }
    Ok(resolved)
}

fn insert_source(
    sources: &mut HashMap<PathBuf, Arc<Defines>>,
    file: PathBuf,
    defines: Arc<Defines>,
    origin: &Path,
) -> io::Result<()> {
    match sources.entry(file) {
        std::collections::hash_map::Entry::Vacant(entry) => {
            entry.insert(defines);
        }
        std::collections::hash_map::Entry::Occupied(entry)
            if entry.get().names != defines.names =>
        {
            return Err(invalid(
                origin,
                format!("conflicting defines for {}", entry.key().display()),
            ));
        }
        _ => {}
    }
    Ok(())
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
    let is_switch = source == line
        && (line.starts_with(['-', '#'])
            || line
                .strip_prefix('/')
                .and_then(|arg| arg.split_once(':'))
                .is_some_and(|(name, _)| !name.contains(['/', '\\'])));
    (!is_switch && source.ends_with(".cs") && !source.contains('"')).then_some(source)
}

fn unquote(value: &str) -> &str {
    value
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
        .unwrap_or(value)
}

fn invalid(path: &Path, reason: impl std::fmt::Display) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("{}: {reason}", path.display()),
    )
}
