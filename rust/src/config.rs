use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, fs, io, path::Path};

pub const FILE_NAME: &str = ".rugscan.json";

#[derive(Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub struct Config {
    pub assertions: BTreeSet<String>,
}

impl Config {
    pub fn load(explicit: Option<&Path>) -> io::Result<Self> {
        let path = explicit.unwrap_or(Path::new(FILE_NAME));
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(error) if explicit.is_none() && error.kind() == io::ErrorKind::NotFound => {
                return Ok(Self::default());
            }
            Err(error) => {
                return Err(io::Error::new(
                    error.kind(),
                    format!("{}: {error}", path.display()),
                ))
            }
        };
        let parse = || -> io::Result<Self> {
            let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
            if bytes
                .iter()
                .copied()
                .find(|byte| !byte.is_ascii_whitespace())
                != Some(b'{')
            {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "config must be a JSON object",
                ));
            }
            let config: Self = serde_json::from_slice(bytes)?;
            if let Some(name) = config.assertions.iter().find(|name| !valid_name(name)) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("invalid assertion name {name:?}"),
                ));
            }
            Ok(config)
        };
        parse()
            .map_err(|error| io::Error::new(error.kind(), format!("{}: {error}", path.display())))
    }
}

fn valid_name(name: &str) -> bool {
    name.split('.').all(|part| {
        let mut bytes = part.bytes();
        bytes
            .next()
            .is_some_and(|byte| byte.is_ascii_alphabetic() || byte == b'_')
            && bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
    })
}
