//! Local: the title's own achievement unlocks and progress, kept in a file
//! that achievement trackers read (the Goldberg Steam emulator's
//! `achievements.json` shape, which the "Achievements" app watches).
//!
//! The title's Xbox Live code reports each change as a `progressUpdate`
//! POST to `achievements.xboxlive.com/.../update`, and asks the user for a
//! token for it first ([`crate::modules::xuser`]). The token is still
//! refused and nothing goes out; the body (achievement id and percent
//! complete) is read here. At each load of a save the title reports its
//! whole state again, so earlier unlocks come in too.
//!
//! The file: `<title data folder>\achievements\achievements.json`, or
//! `LARP_ACHIEVEMENTS_DIR\achievements.json`; `LARP_ACHIEVEMENTS=0` turns
//! it off. One entry per achievement id (the title's numbers, "1".."55"):
//! `{"earned": bool, "earned_time": unix seconds, "progress": percent,
//! "max_progress": 100}`. An earned entry keeps its first time.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Entry {
    earned: bool,
    earned_time: u64,
    progress: u32,
}

static STATE: Mutex<Option<BTreeMap<String, Entry>>> = Mutex::new(None);

/// The (id, percent complete) pairs of a `progressUpdate` body.
pub(crate) fn parse_update(body: &str) -> Vec<(String, u32)> {
    let mut out = Vec::new();
    let mut rest = body;
    while let Some(at) = rest.find("\"id\"") {
        rest = &rest[at + 4..];
        let Some(id) = quoted_after_colon(rest) else { continue };
        let Some(p) = rest.find("\"percentComplete\"") else { break };
        let after = &rest[p + "\"percentComplete\"".len()..];
        let digits: String =
            after.trim_start_matches([' ', ':']).chars().take_while(|c| c.is_ascii_digit()).collect();
        if let Ok(pct) = digits.parse::<u32>()
            && !id.is_empty()
            && id.chars().all(|c| c.is_ascii_alphanumeric())
        {
            out.push((id, pct.min(100)));
        }
        rest = after;
    }
    out
}

fn quoted_after_colon(s: &str) -> Option<String> {
    let s = s.trim_start().strip_prefix(':')?.trim_start().strip_prefix('"')?;
    Some(s[..s.find('"')?].to_owned())
}

/// Whether the request is the title reporting achievement progress.
pub(crate) fn is_update_url(url: &str) -> bool {
    url.contains("achievements.xboxlive.com") && url.ends_with("/update")
}

fn enabled() -> bool {
    !matches!(
        std::env::var("LARP_ACHIEVEMENTS").map(|v| v.trim().to_ascii_lowercase()).as_deref(),
        Ok("0" | "off" | "false" | "no")
    )
}

fn file() -> Option<PathBuf> {
    let dir = match std::env::var_os("LARP_ACHIEVEMENTS_DIR").filter(|v| !v.is_empty()) {
        Some(d) => PathBuf::from(d),
        None => crate::runtime::title().storage.parent()?.join("achievements"),
    };
    Some(dir.join("achievements.json"))
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Reads a file this module wrote (one entry per line).
fn read(text: &str) -> BTreeMap<String, Entry> {
    let mut map = BTreeMap::new();
    for line in text.lines() {
        let line = line.trim();
        let Some(id) = line.strip_prefix('"').and_then(|l| l.split('"').next()) else { continue };
        if id.is_empty() {
            continue;
        }
        let num = |key: &str| -> u64 {
            line.find(key)
                .map(|at| {
                    line[at + key.len()..]
                        .trim_start_matches([' ', ':'])
                        .chars()
                        .take_while(|c| c.is_ascii_digit())
                        .collect::<String>()
                })
                .and_then(|d| d.parse().ok())
                .unwrap_or(0)
        };
        let earned = line.contains("\"earned\": true");
        map.insert(
            id.to_owned(),
            Entry { earned, earned_time: num("\"earned_time\""), progress: num("\"progress\"") as u32 },
        );
    }
    map
}

fn write(map: &BTreeMap<String, Entry>) -> String {
    let mut ids: Vec<&String> = map.keys().collect();
    ids.sort_by_key(|id| (id.parse::<u64>().unwrap_or(u64::MAX), (*id).clone()));
    let mut s = String::from("{\n");
    for (i, id) in ids.iter().enumerate() {
        let e = map[*id];
        s.push_str(&format!(
            "  \"{id}\": {{\"earned\": {}, \"earned_time\": {}, \"progress\": {}, \"max_progress\": 100}}{}\n",
            e.earned,
            e.earned_time,
            e.progress,
            if i + 1 < ids.len() { "," } else { "" }
        ));
    }
    s.push_str("}\n");
    s
}

/// Folds `updates` into `map` at time `t`; the ids whose entry changed.
fn fold(map: &mut BTreeMap<String, Entry>, updates: &[(String, u32)], t: u64) -> Vec<(String, Entry)> {
    let mut changed = Vec::new();
    for (id, pct) in updates {
        let old = map.get(id).copied().unwrap_or(Entry { earned: false, earned_time: 0, progress: 0 });
        let earned = old.earned || *pct >= 100;
        let new = Entry {
            earned,
            earned_time: if old.earned { old.earned_time } else if earned { t } else { 0 },
            progress: old.progress.max(*pct),
        };
        if new != old {
            map.insert(id.clone(), new);
            changed.push((id.clone(), new));
        }
    }
    changed
}

/// The title reported `body` to `url`: kept, if it is achievement progress.
pub(crate) fn reported(url: &str, body: &str) {
    if !is_update_url(url) || !enabled() {
        return;
    }
    let updates = parse_update(body);
    if updates.is_empty() {
        return;
    }
    let Some(path) = file() else { return };
    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    let map = guard.get_or_insert_with(|| std::fs::read_to_string(&path).map(|t| read(&t)).unwrap_or_default());
    let changed = fold(map, &updates, now());
    if changed.is_empty() {
        return;
    }
    for (id, e) in &changed {
        if e.earned {
            tracing::info!(id, "achievement unlocked (the title's own)");
        } else {
            tracing::info!(id, percent = e.progress, "achievement progress (the title's own)");
        }
    }
    let text = write(map);
    let result = path
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| {
            let tmp = path.with_extension("json.tmp");
            std::fs::write(&tmp, text)?;
            std::fs::rename(&tmp, &path)
        });
    if let Err(e) = result {
        tracing::warn!(path = %path.display(), error = %e, "achievements: the file could not be written");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BODY: &str = r#"{"action":"progressUpdate","serviceConfigId":"00000000-0000-0000-0000-00007952987a","titleId":2035456122,"userId":"2533274790395905","achievements":[{"id":"47","percentComplete":22}]}"#;

    #[test]
    fn a_progress_update_names_its_ids_and_percents() {
        assert_eq!(parse_update(BODY), [("47".to_owned(), 22)]);
        let two = r#"{"achievements":[{"id":"1","percentComplete":100},{"id": "13", "percentComplete": 25}]}"#;
        assert_eq!(parse_update(two), [("1".to_owned(), 100), ("13".to_owned(), 25)]);
        assert!(parse_update("{}").is_empty());
    }

    #[test]
    fn only_the_update_url_counts() {
        assert!(is_update_url(
            "https://achievements.xboxlive.com/users/xuid(1)/achievements/00000000-0000-0000-0000-00007952987a/update"
        ));
        assert!(!is_update_url("https://userpresence.xboxlive.com/users/me/devices/current/titles/current"));
    }

    #[test]
    fn an_unlock_keeps_its_first_time_and_progress_never_goes_back() {
        let mut map = BTreeMap::new();
        assert_eq!(fold(&mut map, &[("47".into(), 21)], 10).len(), 1);
        assert_eq!(fold(&mut map, &[("47".into(), 21)], 11).len(), 0);
        fold(&mut map, &[("47".into(), 22), ("1".into(), 100)], 12);
        assert_eq!(map["47"], Entry { earned: false, earned_time: 0, progress: 22 });
        assert_eq!(map["1"], Entry { earned: true, earned_time: 12, progress: 100 });
        assert!(fold(&mut map, &[("1".into(), 100), ("47".into(), 5)], 99).is_empty());
        assert_eq!(map["1"].earned_time, 12);
    }

    #[test]
    fn the_file_reads_back_as_written() {
        let mut map = BTreeMap::new();
        fold(&mut map, &[("2".into(), 100), ("10".into(), 30), ("1".into(), 100)], 1_765_000_000);
        let text = write(&map);
        assert!(text.find("\"1\"").unwrap() < text.find("\"2\"").unwrap());
        assert!(text.find("\"2\"").unwrap() < text.find("\"10\"").unwrap());
        assert_eq!(read(&text), map);
        assert!(text.contains("\"10\": {\"earned\": false, \"earned_time\": 0, \"progress\": 30, \"max_progress\": 100}"));
    }
}
