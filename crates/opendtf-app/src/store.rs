//! Settings files that must survive damage: `preferences.json` (the
//! two-way alignment and the pass counter live there), the queue's
//! `queue.json` and `history.json`.
//!
//! Loading never silently throws a file away:
//! - A good file is copied to `<name>.bak` (the last good copy).
//! - A file that doesn't parse is kept as `<name>.bad-<unix seconds>`; the
//!   fields that still read are kept (per field, list entries one by one),
//!   the rest come from the `.bak` copy or the defaults, and the recovered
//!   settings are written back.
//! - A file written by a newer OpenDTF (its `version` is higher) is copied
//!   to `<name>.from-v<N>` before anything can overwrite it, and loads what
//!   this version understands.
//!
//! Each of these leaves a one-time warning for the app to show
//! ([`take_warnings`]).

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

/// A loaded file and what went wrong reading it (for the user).
#[derive(Debug)]
pub struct Loaded<T> {
    pub value: T,
    pub warning: Option<String>,
}

static WARNINGS: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Leave a warning for the app to show once.
pub fn warn(w: String) {
    if let Ok(mut v) = WARNINGS.lock()
        && !v.contains(&w)
    {
        v.push(w);
    }
}

/// The warnings left since the last call.
pub fn take_warnings() -> Vec<String> {
    WARNINGS
        .lock()
        .map(|mut v| std::mem::take(&mut *v))
        .unwrap_or_default()
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    path.with_file_name(format!("{name}{suffix}"))
}

/// `<name>.bak`: the last copy that loaded cleanly.
pub fn bak_path(path: &Path) -> PathBuf {
    with_suffix(path, ".bak")
}

fn unix_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Move a damaged file aside as `<name>.bad-<unix seconds>` (never over an
/// earlier one). Returns its new name.
fn quarantine(path: &Path) -> Option<PathBuf> {
    let to = bad_path(path);
    std::fs::rename(path, &to).ok().map(|()| to)
}

/// A free `<name>.bad-<unix seconds>` name.
fn bad_path(path: &Path) -> PathBuf {
    let t = unix_secs();
    let mut to = with_suffix(path, &format!(".bad-{t}"));
    let mut n = 2;
    while to.exists() {
        to = with_suffix(path, &format!(".bad-{t}-{n}"));
        n += 1;
    }
    to
}

/// Copy a damaged file aside as `<name>.bad-<unix seconds>` (it stays in
/// place for its owner to rewrite). Returns the copy's name.
pub fn keep_bad_copy(path: &Path) -> Option<PathBuf> {
    let to = bad_path(path);
    std::fs::copy(path, &to).ok().map(|_| to)
}

/// Copy a file from a newer OpenDTF aside as `<name>.from-v<version>`.
pub fn keep_newer_copy(path: &Path, version: u64) -> Option<PathBuf> {
    let to = with_suffix(path, &format!(".from-v{version}"));
    std::fs::copy(path, &to).ok().map(|_| to)
}

fn file_label(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| p.display().to_string())
}

fn version_of(v: &Value) -> u64 {
    v.get("version").and_then(Value::as_u64).unwrap_or(0)
}

/// Keep what reads from `bad` on top of `base`: each top-level field that
/// deserializes, and for a list that doesn't as a whole, the entries that
/// do. Returns the value and the fields (some of) which were dropped.
fn salvage<T: DeserializeOwned>(base: Value, bad: &Value) -> (Option<T>, Vec<String>) {
    let mut merged = match base {
        Value::Object(m) => m,
        _ => serde_json::Map::new(),
    };
    let mut dropped = Vec::new();
    if let Value::Object(fields) = bad {
        for (k, v) in fields {
            let prev = merged.insert(k.clone(), v.clone());
            if T::deserialize(&Value::Object(merged.clone())).is_ok() {
                continue;
            }
            if let Value::Array(items) = v {
                let mut kept: Vec<Value> = Vec::new();
                for it in items {
                    let mut trial = kept.clone();
                    trial.push(it.clone());
                    merged.insert(k.clone(), Value::Array(trial.clone()));
                    if T::deserialize(&Value::Object(merged.clone())).is_ok() {
                        kept = trial;
                    }
                }
                if kept.len() < items.len() {
                    dropped.push(k.clone());
                }
                merged.insert(k.clone(), Value::Array(kept));
                if T::deserialize(&Value::Object(merged.clone())).is_ok() {
                    continue;
                }
            }
            dropped.push(k.clone());
            match prev {
                Some(p) => merged.insert(k.clone(), p),
                None => merged.remove(k),
            };
        }
    }
    dropped.dedup();
    (T::deserialize(&Value::Object(merged)).ok(), dropped)
}

/// The `.bak` copy, if it reads cleanly.
fn read_bak<T: DeserializeOwned>(path: &Path) -> Option<(Value, T)> {
    let t = std::fs::read_to_string(bak_path(path)).ok()?;
    let v: Value = serde_json::from_str(&t).ok()?;
    let x = T::deserialize(&v).ok()?;
    Some((v, x))
}

/// Load `path` (see the module notes). `what` names it for the user
/// ("Preferences", "The print queue"); `max_version` is the newest format
/// this build writes.
pub fn load_json<T>(path: &Path, max_version: u32, what: &str) -> Loaded<T>
where
    T: Serialize + DeserializeOwned + Default,
{
    let text = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Loaded {
                value: T::default(),
                warning: None,
            };
        }
        Err(e) => {
            // Unreadable (permissions…): leave it alone, use the last good copy.
            let (value, from) = match read_bak::<T>(path) {
                Some((_, x)) => (x, "the last good copy"),
                None => (T::default(), "the defaults"),
            };
            return Loaded {
                value,
                warning: Some(format!(
                    "{what} couldn't be read ({}: {e}); using {from} for now.",
                    file_label(path)
                )),
            };
        }
    };
    let parsed: Option<Value> = serde_json::from_slice(&text).ok();
    let base = || {
        read_bak::<T>(path)
            .map(|(v, _)| v)
            .or_else(|| serde_json::to_value(T::default()).ok())
            .unwrap_or(Value::Null)
    };
    let Some(v) = parsed else {
        // Not JSON at all (cut short, overwritten): the last good copy.
        let kept = quarantine(path);
        let (value, from) = match read_bak::<T>(path) {
            Some((_, x)) => (x, "restored from the last good copy"),
            None => (T::default(), "reset to the defaults"),
        };
        write_back(path, &value);
        return Loaded {
            value,
            warning: Some(format!(
                "{what} was damaged and has been {from}.{}",
                kept_note(kept.as_deref())
            )),
        };
    };
    let version = version_of(&v);
    if version > max_version as u64 {
        // Written by a newer OpenDTF: keep the original before any save.
        let copy = with_suffix(path, &format!(".from-v{version}"));
        let kept = std::fs::write(&copy, &text).ok().map(|()| copy);
        let (value, _) = salvage::<T>(base(), &v);
        return Loaded {
            value: value.unwrap_or_default(),
            warning: Some(format!(
                "{what} was saved by a newer version of OpenDTF. This version loaded the \
                 settings it understands; saving here may drop newer ones.{}",
                kept_note(kept.as_deref())
            )),
        };
    }
    match T::deserialize(&v) {
        Ok(x) => {
            let _ = std::fs::write(bak_path(path), &text);
            Loaded {
                value: x,
                warning: None,
            }
        }
        Err(e) => {
            let kept = quarantine(path);
            let (value, dropped) = salvage::<T>(base(), &v);
            let value = value.unwrap_or_default();
            write_back(path, &value);
            let lost = if dropped.is_empty() {
                String::new()
            } else {
                format!(" Reset: {}.", dropped.join(", "))
            };
            Loaded {
                value,
                warning: Some(format!(
                    "{what} was damaged ({e}); everything that could be read was kept.{lost}{}",
                    kept_note(kept.as_deref())
                )),
            }
        }
    }
}

pub fn kept_note(kept: Option<&Path>) -> String {
    kept.map(|k| format!(" The original is kept as {}.", file_label(k)))
        .unwrap_or_default()
}

/// Write recovered settings back, so the next load is clean.
fn write_back<T: Serialize>(path: &Path, value: &T) {
    if let Ok(t) = serde_json::to_string_pretty(value) {
        let _ = crate::project::write_atomic(path, t.as_bytes());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;

    #[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
    #[serde(default)]
    struct F {
        version: u32,
        a: i32,
        list: Vec<[i32; 2]>,
        name: String,
    }

    fn dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("opendtf-store-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn files(d: &Path) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(d)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        v.sort();
        v
    }

    #[test]
    fn a_good_file_loads_and_leaves_a_bak() {
        let d = dir("good");
        let p = d.join("f.json");
        std::fs::write(&p, r#"{"version":1,"a":7}"#).unwrap();
        let l = load_json::<F>(&p, 1, "F");
        assert_eq!(l.value.a, 7);
        assert!(l.warning.is_none());
        assert!(bak_path(&p).is_file());
        // Missing: the defaults, no warning.
        let l = load_json::<F>(&d.join("none.json"), 1, "F");
        assert_eq!(l.value, F::default());
        assert!(l.warning.is_none());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_damaged_field_keeps_the_others_and_the_bad_file() {
        let d = dir("field");
        let p = d.join("f.json");
        std::fs::write(
            &p,
            r#"{"version":1,"a":"oops","list":[[1,2],"x",[3,4]],"name":"kept"}"#,
        )
        .unwrap();
        let l = load_json::<F>(&p, 1, "F");
        assert_eq!(l.value.name, "kept");
        assert_eq!(l.value.list, vec![[1, 2], [3, 4]], "good entries stay");
        assert_eq!(l.value.a, 0);
        let w = l.warning.unwrap();
        assert!(w.contains("a, list"), "{w}");
        let names = files(&d);
        assert!(
            names.iter().any(|n| n.starts_with("f.json.bad-")),
            "{names:?}"
        );
        // Written back: the next load is clean.
        let again = load_json::<F>(&p, 1, "F");
        assert!(again.warning.is_none());
        assert_eq!(again.value.name, "kept");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_truncated_file_comes_back_from_the_bak() {
        let d = dir("trunc");
        let p = d.join("f.json");
        std::fs::write(&p, r#"{"version":1,"a":5,"name":"good"}"#).unwrap();
        assert!(load_json::<F>(&p, 1, "F").warning.is_none());
        std::fs::write(&p, r#"{"version":1,"a":6,"na"#).unwrap();
        let l = load_json::<F>(&p, 1, "F");
        assert_eq!((l.value.a, l.value.name.as_str()), (5, "good"));
        assert!(l.warning.unwrap().contains("last good copy"));
        assert!(files(&d).iter().any(|n| n.starts_with("f.json.bad-")));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_newer_file_is_kept_aside_and_loads_what_it_can() {
        let d = dir("newer");
        let p = d.join("f.json");
        let newer = r#"{"version":9,"a":3,"future":{"x":1}}"#;
        std::fs::write(&p, newer).unwrap();
        let l = load_json::<F>(&p, 1, "F");
        assert_eq!(l.value.a, 3);
        assert!(l.warning.unwrap().contains("newer version"));
        assert_eq!(
            std::fs::read_to_string(d.join("f.json.from-v9")).unwrap(),
            newer
        );
        // The original itself is untouched until something saves.
        assert_eq!(std::fs::read_to_string(&p).unwrap(), newer);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn warnings_are_shown_once() {
        warn("store-test: one".into());
        warn("store-test: one".into());
        let w = take_warnings();
        assert_eq!(w.iter().filter(|x| x.starts_with("store-test")).count(), 1);
    }
}
