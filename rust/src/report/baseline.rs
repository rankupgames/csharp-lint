use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Document {
    schema_version: u32,
    fingerprint_version: u32,
    entries: Vec<Entry>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Entry {
    fingerprint: String,
    rule_id: String,
    first_seen_version: String,
    reason: String,
    owner: Option<String>,
    expires_on: Option<String>,
}

pub(super) struct Baseline(HashMap<String, Entry>);

impl Baseline {
    pub(super) fn load(path: &Path) -> io::Result<Self> {
        Self::read(path)
            .map_err(|error| io::Error::new(error.kind(), format!("{}: {error}", path.display())))
    }

    fn read(path: &Path) -> io::Result<Self> {
        let bytes = fs::read(path)?;
        let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
        let value: Value = serde_json::from_slice(bytes)?;
        if !value.is_object()
            || !value["entries"]
                .as_array()
                .is_some_and(|entries| entries.iter().all(Value::is_object))
        {
            return Err(invalid(
                "baseline requires an object with an array of review objects",
            ));
        }
        let document: Document = serde_json::from_slice(bytes)?;
        if document.schema_version != 1 || document.fingerprint_version != 1 {
            return Err(invalid(
                "unsupported baseline version; regenerate fingerprints and review each entry",
            ));
        }
        let today = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(io::Error::other)?
            .as_secs()
            / 86_400;
        let mut entries = HashMap::new();
        // Check duplicates even when one entry is expired.
        for entry in document.entries {
            let anchor = entry.fingerprint.strip_suffix(":1");
            if !anchor.is_some_and(|key| {
                key.len() == 16 && key.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
            }) {
                return Err(invalid(format!(
                    "invalid or ambiguous baseline fingerprint {:?}",
                    entry.fingerprint
                )));
            }
            if !entry
                .rule_id
                .strip_prefix("RUG")
                .is_some_and(|id| id.len() == 4 && id.bytes().all(|b| b.is_ascii_digit()))
                || entry.first_seen_version.trim().is_empty()
                || entry.reason.trim().is_empty()
                || entry
                    .owner
                    .as_ref()
                    .is_some_and(|owner| owner.trim().is_empty())
            {
                return Err(invalid(format!(
                    "invalid review metadata for {}",
                    entry.fingerprint
                )));
            }
            if let Some(date) = &entry.expires_on {
                expiration_day(date)
                    .ok_or_else(|| invalid(format!("invalid expiresOn date {date:?}")))?;
            }
            let key = entry.fingerprint.clone();
            if entries.insert(key.clone(), entry).is_some() {
                return Err(invalid(format!("duplicate baseline fingerprint {key}")));
            }
        }
        entries.retain(|_, entry| {
            entry
                .expires_on
                .as_deref()
                .and_then(expiration_day)
                .is_none_or(|day| day > today)
        });
        Ok(Self(entries))
    }

    pub(super) fn review(&self, fingerprint: &str, rule_id: &str) -> Option<Value> {
        let entry = self
            .0
            .get(fingerprint)
            .filter(|entry| entry.rule_id == rule_id)?;
        let mut properties = json!({"firstSeenVersion": entry.first_seen_version});
        if let Some(owner) = &entry.owner {
            properties["owner"] = json!(owner);
        }
        if let Some(date) = &entry.expires_on {
            properties["expiresOn"] = json!(date);
        }
        Some(
            json!({"kind": "external", "status": "accepted", "justification": entry.reason, "properties": properties}),
        )
    }
}

fn expiration_day(date: &str) -> Option<u64> {
    let bytes = date.as_bytes();
    if bytes.len() != 10
        || bytes[4] != b'-'
        || bytes[7] != b'-'
        || !bytes
            .iter()
            .enumerate()
            .all(|(i, b)| matches!(i, 4 | 7) || b.is_ascii_digit())
    {
        return None;
    }
    let year: u64 = date[..4].parse().ok()?;
    let month: usize = date[5..7].parse().ok()?;
    let day: u64 = date[8..].parse().ok()?;
    let leap_years = |year| year / 4 - year / 100 + year / 400;
    let leap = leap_years(year) > leap_years(year.saturating_sub(1));
    let months = [
        31,
        if leap { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    let month = month.checked_sub(1)?;
    if year < 1 || day == 0 || day > *months.get(month)? {
        return None;
    }
    let days_before_year = |year| 365 * (year - 1) + leap_years(year - 1);
    Some(
        (days_before_year(year) + months[..month].iter().sum::<u64>() + day - 1)
            .saturating_sub(days_before_year(1970)),
    )
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}
