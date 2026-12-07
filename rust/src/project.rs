mod compiler;
mod msbuild;

use std::ffi::{OsStr, OsString};
use std::fs;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::report;

#[derive(Default)]
pub(super) struct Options {
    project: Option<PathBuf>,
    solution: Option<PathBuf>,
    configuration: Option<String>,
    platform: Option<String>,
    framework: Option<String>,
    no_cache: bool,
    clear_cache: bool,
}

pub(super) struct Selection<'a> {
    file: &'a Path,
    solution: bool,
}

impl Options {
    pub(super) fn read(
        &mut self,
        flag: &OsStr,
        args: &mut impl Iterator<Item = OsString>,
    ) -> io::Result<bool> {
        match flag.to_str() {
            Some("--project") => {
                self.project = Some(option(&self.project, "--project", args)?.into())
            }
            Some("--solution") => {
                self.solution = Some(option(&self.solution, "--solution", args)?.into())
            }
            Some("--configuration") => {
                self.configuration =
                    Some(text_option(&self.configuration, "--configuration", args)?)
            }
            Some("--platform") => {
                self.platform = Some(text_option(&self.platform, "--platform", args)?)
            }
            Some("--framework") => {
                self.framework = Some(text_option(&self.framework, "--framework", args)?)
            }
            Some("--no-cache") if !self.no_cache => self.no_cache = true,
            Some("--clear-cache") if !self.clear_cache => self.clear_cache = true,
            Some("--no-cache" | "--clear-cache") => {
                return Err(invalid(format!("duplicate {}", flag.to_string_lossy())))
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    pub(super) fn selection(&self) -> io::Result<Option<Selection<'_>>> {
        let (file, solution) = match (&self.project, &self.solution) {
            (Some(_), Some(_)) => return Err(invalid("choose either --project or --solution")),
            (Some(file), None) => (file, false),
            (None, Some(file)) => (file, true),
            (None, None) => {
                if self.configuration.is_some()
                    || self.platform.is_some()
                    || self.framework.is_some()
                    || self.no_cache
                    || self.clear_cache
                {
                    return Err(invalid("build options require --project or --solution"));
                }
                return Ok(None);
            }
        };
        let extension = file
            .extension()
            .and_then(OsStr::to_str)
            .unwrap_or("")
            .to_ascii_lowercase();
        if solution && !matches!(extension.as_str(), "sln" | "slnx") {
            return Err(invalid("--solution requires a .sln or .slnx file"));
        }
        if !solution && extension != "csproj" {
            return Err(invalid("--project requires a .csproj file"));
        }
        if solution && self.framework.is_some() {
            return Err(invalid("--framework requires --project"));
        }
        if self.no_cache && self.clear_cache {
            return Err(invalid("choose either --no-cache or --clear-cache"));
        }
        Ok(Some(Selection { file, solution }))
    }
}

fn option<T>(
    slot: &Option<T>,
    name: &str,
    args: &mut impl Iterator<Item = OsString>,
) -> io::Result<OsString> {
    if slot.is_some() {
        return Err(invalid(format!("duplicate {name}")));
    }
    args.next()
        .filter(|arg| !arg.is_empty() && !arg.to_string_lossy().starts_with("--"))
        .ok_or_else(|| invalid(format!("{name} requires a value")))
}

fn text_option(
    slot: &Option<String>,
    name: &str,
    args: &mut impl Iterator<Item = OsString>,
) -> io::Result<String> {
    option(slot, name, args)?
        .into_string()
        .ok()
        .filter(|value| !value.trim().is_empty() && !value.contains(['\r', '\n', '\0']))
        .ok_or_else(|| invalid(format!("{name} requires a nonempty Unicode value")))
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.into())
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct BuildContext {
    pub project: PathBuf,
    pub configuration: String,
    pub platform: String,
    pub framework: String,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CompilerFinding {
    pub path: PathBuf,
    pub rule_id: String,
    pub level: String,
    pub message: String,
    pub evidence: String,
    pub region: serde_json::Value,
    pub suppressions: Vec<serde_json::Value>,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Diagnostics {
    pub rules: Vec<serde_json::Value>,
    pub findings: Vec<CompilerFinding>,
}

pub(crate) struct ProjectResult {
    pub context: BuildContext,
    pub diagnostics: Diagnostics,
}

pub(super) fn run(
    selection: Selection<'_>,
    options: &Options,
    report: &report::Options,
    deny_warnings: bool,
    start: Instant,
) -> io::Result<bool> {
    let selected = canonical_file(selection.file)?;
    let cwd = strip_verbatim(fs::canonicalize(std::env::current_dir()?)?);
    let work = Scratch::create()?;
    let embedded = compiler::materialize_embedded(&work.0)?;
    let cache = if options.no_cache {
        None
    } else {
        let root = cache_root()?.join(format!("{:016x}", digest(&selected)));
        if options.clear_cache {
            match fs::remove_dir_all(&root) {
                Ok(()) => (),
                Err(error) if error.kind() == io::ErrorKind::NotFound => (),
                Err(error) => return Err(error),
            }
        }
        fs::create_dir_all(&root)?;
        Some(root)
    };
    let collection_started = Instant::now();
    let compilations = msbuild::collect(&selected, selection.solution, options, &work.0)?;
    let collection_time = collection_started.elapsed();
    let compile_started = Instant::now();
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(rayon::current_num_threads().clamp(1, 4))
        .build()
        .map_err(io::Error::other)?;
    let results: io::Result<Vec<_>> = pool.install(|| {
        compilations
            .into_par_iter()
            .map(|compilation| {
                compiler::analyze(compilation, cache.as_deref(), embedded.as_deref())
            })
            .collect()
    });
    let mut results = results?;
    results.sort_by(|(first, _), (second, _)| first.context.cmp(&second.context));
    let cached = results
        .iter()
        .filter(|(_, state)| *state == compiler::CacheState::Hit)
        .count();
    let bypassed = results
        .iter()
        .filter(|(_, state)| *state == compiler::CacheState::Bypass)
        .count();
    let results: Vec<_> = results.into_iter().map(|(result, _)| result).collect();
    let mut output = io::BufWriter::new(io::stdout().lock());
    let counts = report::write_projects(&mut output, report, &cwd, &results)?;
    let count = counts.active;
    eprintln!(
        "{} compilations, {count} findings, {cached} cached, {} misses, {bypassed} bypassed, MSBuild {} ms, Roslyn {} ms, total {} ms",
        results.len(), results.len() - cached - bypassed, collection_time.as_millis(),
        compile_started.elapsed().as_millis(), start.elapsed().as_millis(),
    );
    Ok(deny_warnings && counts.gating > 0)
}

fn digest(value: &impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish()
}

fn canonical_file(path: &Path) -> io::Result<PathBuf> {
    let path = fs::canonicalize(path).map(strip_verbatim)?;
    if !path.is_file() {
        return Err(invalid(format!("expected a file: {}", path.display())));
    }
    Ok(path)
}

fn strip_verbatim(path: PathBuf) -> PathBuf {
    #[cfg(windows)]
    if let Some(text) = path.to_str() {
        if let Some(unc) = text.strip_prefix(r"\\?\UNC\") {
            return PathBuf::from(format!(r"\\{unc}"));
        }
        if let Some(disk) = text.strip_prefix(r"\\?\") {
            return PathBuf::from(disk);
        }
    }
    path
}

fn cache_root() -> io::Result<PathBuf> {
    #[cfg(windows)]
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    #[cfg(not(windows))]
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")));
    let base = base.filter(|dir| dir.is_absolute()).ok_or_else(|| {
        io::Error::other("no per-user cache directory is available; use --no-cache")
    })?;
    Ok(base.join("rug-scan").join("semantic-v1"))
}

struct Scratch(PathBuf);

impl Scratch {
    fn create() -> io::Result<Self> {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(io::Error::other)?
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("rug-scan-{}-{unique}", std::process::id()));
        #[cfg(unix)]
        let builder = {
            use std::os::unix::fs::DirBuilderExt;
            let mut builder = fs::DirBuilder::new();
            builder.mode(0o700);
            builder
        };
        #[cfg(not(unix))]
        let builder = fs::DirBuilder::new();
        builder.create(&dir)?;
        Ok(Self(dir))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        if let Err(error) = fs::remove_dir_all(&self.0) {
            eprintln!(
                "failed to clean project scan directory {}: {error}",
                self.0.display()
            );
        }
    }
}
