use super::{Finding, RULES};
use std::collections::HashMap;
#[cfg(unix)]
use std::ffi::OsStr;
#[cfg(windows)]
use std::ffi::OsString;
use std::fs::{self, File, Metadata, OpenOptions};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{self, BufReader, BufWriter, Read, Write};
#[cfg(unix)]
use std::os::unix::{ffi::OsStrExt, fs::MetadataExt};
#[cfg(windows)]
use std::os::windows::{
    ffi::{OsStrExt, OsStringExt},
    fs::MetadataExt,
};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[cfg(unix)]
const MAGIC: &[u8; 8] = b"RUGCAC2U";
#[cfg(windows)]
const MAGIC: &[u8; 8] = b"RUGCAC2W";
const SECOND: i128 = 1_000_000_000;
const MAX_CACHE_BYTES: u64 = 512 * 1024 * 1024;
const MAX_TEXT_BYTES: usize = 1024 * 1024;

#[derive(Debug, PartialEq, Eq)]
struct Key {
    size: u64,
    mtime: i128,
    identity: u64,
}

impl Key {
    fn new(metadata: &Metadata) -> io::Result<Self> {
        Ok(Self {
            size: metadata.len(),
            mtime: timestamp(metadata.modified()?)?,
            #[cfg(unix)]
            identity: metadata.ino(),
            #[cfg(windows)]
            identity: metadata.creation_time(),
        })
    }

    fn older_than(&self, write_time: i128) -> bool {
        self.mtime < write_time - SECOND
    }

    fn for_scan(metadata: &Metadata, defines: Option<u64>) -> io::Result<Self> {
        let mut key = Self::new(metadata)?;
        if let Some(defines) = defines {
            // Preserve the cache layout while tying this file's findings to its compiler defines.
            let mut hash = DefaultHasher::new();
            (key.identity, defines).hash(&mut hash);
            key.identity = hash.finish();
        }
        Ok(key)
    }
}

struct Entry {
    key: Key,
    findings: Vec<Finding>,
    fresh: bool,
}

pub struct Cache {
    write_time: i128,
    entries: HashMap<PathBuf, Entry>,
    dirty: bool,
}

pub fn same_metadata(before: &Metadata, after: &Metadata) -> io::Result<bool> {
    Ok(Key::new(before)? == Key::new(after)?)
}

impl Cache {
    pub fn load(path: &Path, build_id: &str) -> io::Result<Self> {
        let empty = Self {
            write_time: 0,
            entries: HashMap::new(),
            dirty: true,
        };
        let file = match File::open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(empty),
            Err(error) => return Err(error),
        };
        let length = file.metadata()?.len();
        if length > MAX_CACHE_BYTES {
            return Err(invalid("cache exceeds size limit"));
        }
        let mut input = Input {
            reader: BufReader::new(file),
            remaining: length,
        };
        if input.array::<8>()? != *MAGIC {
            return Err(invalid("invalid cache header"));
        }
        let saved_build = input.text()?;
        let write_time = i128::from_le_bytes(input.array()?);
        if write_time < SECOND || write_time > now()? {
            return Err(invalid("invalid cache write time"));
        }
        let count = input.count(44)?;
        let mut cache = Self {
            write_time,
            entries: HashMap::new(),
            dirty: false,
        };
        for _ in 0..count {
            let bytes = input.bytes()?;
            #[cfg(unix)]
            let path = PathBuf::from(OsStr::from_bytes(&bytes));
            #[cfg(windows)]
            let path = {
                if bytes.len() % 2 != 0 {
                    return Err(invalid("invalid cache path encoding"));
                }
                let wide: Vec<_> = bytes
                    .chunks_exact(2)
                    .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                    .collect();
                PathBuf::from(OsString::from_wide(&wide))
            };
            if !path.is_absolute()
                || path.components().any(|part| {
                    matches!(
                        part,
                        std::path::Component::ParentDir | std::path::Component::CurDir
                    )
                })
            {
                return Err(invalid("cache path is not absolute and normalized"));
            }
            let key = Key {
                size: u64::from_le_bytes(input.array()?),
                mtime: i128::from_le_bytes(input.array()?),
                identity: u64::from_le_bytes(input.array()?),
            };
            let findings_count = input.count(21)?;
            let mut findings = Vec::new();
            for _ in 0..findings_count {
                let line = usize::try_from(u64::from_le_bytes(input.array()?))
                    .map_err(|_| invalid("cache line overflow"))?;
                let col = usize::try_from(u64::from_le_bytes(input.array()?))
                    .map_err(|_| invalid("cache column overflow"))?;
                if line == 0 || col == 0 {
                    return Err(invalid("invalid cache position"));
                }
                let rule = *RULES
                    .get(usize::from(input.array::<1>()?[0]))
                    .ok_or_else(|| invalid("unknown cache rule"))?;
                findings.push(Finding {
                    line,
                    col,
                    rule,
                    message: input.text()?,
                    suppression: None,
                });
            }
            if cache
                .entries
                .insert(
                    path,
                    Entry {
                        key,
                        findings,
                        fresh: false,
                    },
                )
                .is_some()
            {
                return Err(invalid("duplicate cache path"));
            }
        }
        if input.remaining != 0 {
            return Err(invalid("trailing cache data"));
        }
        if saved_build == build_id {
            Ok(cache)
        } else {
            Ok(empty)
        }
    }

    pub fn lookup(
        &self,
        path: &Path,
        metadata: &Metadata,
        defines: Option<u64>,
    ) -> io::Result<Option<&[Finding]>> {
        let key = Key::for_scan(metadata, defines)?;
        Ok(self
            .entries
            .get(path)
            .filter(|entry| entry.key == key && entry.key.older_than(self.write_time))
            .map(|entry| entry.findings.as_slice()))
    }

    pub fn insert(
        &mut self,
        path: &Path,
        metadata: &Metadata,
        defines: Option<u64>,
        findings: Vec<Finding>,
    ) -> io::Result<()> {
        self.entries.insert(
            path.to_owned(),
            Entry {
                key: Key::for_scan(metadata, defines)?,
                findings,
                fresh: true,
            },
        );
        self.dirty = true;
        Ok(())
    }

    // The scan is finished. Retain fresh entries and publish the cache once.
    pub fn save(mut self, path: &Path, build_id: &str) -> io::Result<()> {
        if !self.dirty {
            return Ok(());
        }
        let write_time = now()?;
        // Never make an old racy entry trustworthy merely by rewriting the cache.
        self.entries
            .retain(|_, entry| entry.fresh || entry.key.older_than(self.write_time));
        let parent = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let name = path
            .file_name()
            .ok_or_else(|| invalid("cache path has no filename"))?;
        let mut temporary_name = name.to_os_string();
        temporary_name.push(format!(".{}.{}.tmp", std::process::id(), write_time));
        let temporary = parent.join(temporary_name);
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)?;
        let result: io::Result<()> = (|| {
            let mut output = BufWriter::new(file);
            output.write_all(MAGIC)?;
            write_bytes(&mut output, build_id.as_bytes())?;
            output.write_all(&write_time.to_le_bytes())?;
            output.write_all(&(self.entries.len() as u64).to_le_bytes())?;
            for (path, entry) in &self.entries {
                #[cfg(unix)]
                write_bytes(&mut output, path.as_os_str().as_bytes())?;
                #[cfg(windows)]
                write_bytes(
                    &mut output,
                    &path
                        .as_os_str()
                        .encode_wide()
                        .flat_map(u16::to_le_bytes)
                        .collect::<Vec<_>>(),
                )?;
                output.write_all(&entry.key.size.to_le_bytes())?;
                output.write_all(&entry.key.mtime.to_le_bytes())?;
                output.write_all(&entry.key.identity.to_le_bytes())?;
                output.write_all(&(entry.findings.len() as u64).to_le_bytes())?;
                for finding in &entry.findings {
                    output.write_all(&(finding.line as u64).to_le_bytes())?;
                    output.write_all(&(finding.col as u64).to_le_bytes())?;
                    let rule = RULES
                        .iter()
                        .position(|&rule| rule == finding.rule)
                        .ok_or_else(|| invalid("unknown finding rule"))?
                        as u8;
                    output.write_all(&[rule])?;
                    write_bytes(&mut output, finding.message.as_bytes())?;
                }
            }
            output.flush()?;
            output.get_ref().sync_all()?;
            fs::rename(&temporary, path)?;
            Ok(())
        })();
        if let Err(error) = result {
            if let Err(cleanup) = fs::remove_file(&temporary) {
                return Err(io::Error::new(
                    error.kind(),
                    format!(
                        "{error}; failed to remove {}: {cleanup}",
                        temporary.display()
                    ),
                ));
            }
            return Err(error);
        }
        Ok(())
    }
}

struct Input {
    reader: BufReader<File>,
    remaining: u64,
}

impl Input {
    fn array<const N: usize>(&mut self) -> io::Result<[u8; N]> {
        if self.remaining < N as u64 {
            return Err(invalid("truncated cache"));
        }
        let mut bytes = [0; N];
        self.reader.read_exact(&mut bytes)?;
        self.remaining -= N as u64;
        Ok(bytes)
    }

    fn count(&mut self, minimum_bytes: u64) -> io::Result<u64> {
        let count = u64::from_le_bytes(self.array()?);
        if count > self.remaining / minimum_bytes {
            return Err(invalid("invalid cache count"));
        }
        Ok(count)
    }

    fn bytes(&mut self) -> io::Result<Vec<u8>> {
        let size = u32::from_le_bytes(self.array()?) as usize;
        if size > MAX_TEXT_BYTES || size as u64 > self.remaining {
            return Err(invalid("invalid cache string length"));
        }
        let mut bytes = vec![0; size];
        self.reader.read_exact(&mut bytes)?;
        self.remaining -= size as u64;
        Ok(bytes)
    }

    fn text(&mut self) -> io::Result<String> {
        String::from_utf8(self.bytes()?).map_err(|_| invalid("invalid cache UTF-8"))
    }
}

fn write_bytes(output: &mut impl Write, bytes: &[u8]) -> io::Result<()> {
    if bytes.len() > MAX_TEXT_BYTES {
        return Err(invalid("cache string exceeds size limit"));
    }
    output.write_all(&(bytes.len() as u32).to_le_bytes())?;
    output.write_all(bytes)
}

fn now() -> io::Result<i128> {
    timestamp(SystemTime::now())
}

fn timestamp(time: SystemTime) -> io::Result<i128> {
    let (duration, sign) = match time.duration_since(UNIX_EPOCH) {
        Ok(duration) => (duration, 1),
        Err(error) => (error.duration(), -1),
    };
    i128::try_from(duration.as_nanos())
        .map(|value| value * sign)
        .map_err(|_| invalid("cache time overflow"))
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}
