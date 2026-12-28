//! A record of every step, kept on this computer: one line of JSON written before acting and one after.
//! It never holds typed text, window titles, key names, error messages, or names that are really someone's content.

use crate::choose::{label, role_name};
use crate::words::tame;
use deepdive_types::{Element, JobId, Role};
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HistoryRow {
    pub id: u64,
    /// Milliseconds since 1970, UTC.
    pub at: u64,
    pub job: JobId,
    /// "press", "type", "keys", "open", "undo" and so on.
    pub kind: String,
    pub app: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub control: String,
    /// How the control was chosen: "exact", "model", "planned" and so on.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub how: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub confidence: Option<f32>,
    pub look_ms: u32,
    pub choose_ms: u32,
    pub act_ms: u32,
    pub seen_ms: u32,
    /// "done", "not done", "unknown", "preview", "passed" or "failed". "started" only if DeepDive ended in between.
    pub result: String,
    /// A short code such as "refused" or "stale"; never a message.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub why: String,
}

pub fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// The control's kind and, unless it is likely to be content (a file, an email, a web page), its name.
pub fn safe_name(e: &Element) -> String {
    let own = !e.web && matches!(e.role, Role::Button | Role::Checkbox | Role::Radio | Role::MenuItem | Role::Slider | Role::Field | Role::Dropdown);
    let name = label(e);
    if own && !name.is_empty() { format!("{} \"{}\"", role_name(e.role), tame(&name, 40)) } else { role_name(e.role).into() }
}

/// Days since 1970 to year, month, day (Howard Hinnant's method).
fn date(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, doy - (153 * mp + 2) / 5 + 1)
}

fn file_name(day: i64) -> String {
    let (y, m, d) = date(day);
    format!("{y:04}-{m:02}-{d:02}.jsonl")
}

pub struct Log {
    folder: PathBuf,
}

static NEXT: AtomicU64 = AtomicU64::new(0);

impl Log {
    pub fn new(home: &Path) -> Self {
        Self { folder: home.join("runs") }
    }

    pub fn new_id() -> u64 {
        now_ms() * 1000 + NEXT.fetch_add(1, Ordering::Relaxed) % 1000
    }

    /// Called before acting and again, with the same id, when the outcome is known.
    pub fn write(&self, row: &HistoryRow) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.folder)?;
        let path = self.folder.join(file_name((row.at / 86_400_000) as i64));
        let mut line = serde_json::to_string(row)?;
        line.push('\n');
        // One write, so two DeepDives cannot mix their lines.
        std::fs::OpenOptions::new().create(true).append(true).open(path)?.write_all(line.as_bytes())
    }

    /// Our own log files, oldest first.
    fn files(&self) -> Vec<String> {
        let ours = |n: &String| n.len() == 16 && n.ends_with(".jsonl") && n[..10].bytes().enumerate().all(|(i, b)| if i == 4 || i == 7 { b == b'-' } else { b.is_ascii_digit() });
        let mut out: Vec<String> = std::fs::read_dir(&self.folder).into_iter().flatten().flatten().filter_map(|f| f.file_name().into_string().ok()).filter(ours).collect();
        out.sort();
        out
    }

    /// Deletes our logs from more than `days` days ago. Nothing else in the folder is touched.
    pub fn tidy(&self, days: u32) {
        let first = file_name((now_ms() / 86_400_000) as i64 - i64::from(days));
        for f in self.files().iter().filter(|f| **f < first) {
            let _ = std::fs::remove_file(self.folder.join(f));
        }
    }

    /// The latest steps, newest first.
    pub fn read(&self, limit: usize) -> Vec<HistoryRow> {
        let mut out: Vec<HistoryRow> = vec![];
        for f in self.files().iter().rev() {
            let text = std::fs::read_to_string(self.folder.join(f)).unwrap_or_default();
            // From the end, so the finished line of a step comes before its "started" line.
            for row in text.lines().rev().filter_map(|l| serde_json::from_str::<HistoryRow>(l).ok()) {
                if out.iter().any(|r| r.id == row.id) {
                    continue;
                }
                out.push(row);
            }
            // A little more than asked, because rows are ordered by when they ended.
            if out.len() >= limit.saturating_add(8) {
                break;
            }
        }
        out.sort_by_key(|r| std::cmp::Reverse(r.id));
        out.truncate(limit);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::{el, folder};

    #[test]
    fn dates() {
        for (day, want) in [(0, "1970-01-01.jsonl"), (11_016, "2000-02-29.jsonl"), (20_812, "2026-12-25.jsonl"), (20_819, "2027-01-01.jsonl")] {
            assert_eq!(file_name(day), want);
        }
    }

    #[test]
    fn started_then_finished_is_one_row() {
        let dir = folder();
        let log = Log::new(&dir.path());
        let mut a = HistoryRow { id: Log::new_id(), at: now_ms(), kind: "press".into(), result: "started".into(), ..Default::default() };
        log.write(&a).unwrap();
        assert_eq!(log.read(9)[0].result, "started");
        let b = HistoryRow { id: a.id + 1000, result: "started".into(), ..a.clone() };
        log.write(&b).unwrap();
        a.result = "done".into();
        log.write(&a).unwrap();
        let rows = log.read(9);
        assert_eq!(rows.iter().map(|r| r.result.as_str()).collect::<Vec<_>>(), ["started", "done"]);
        assert_eq!(log.read(1).len(), 1);
    }

    #[test]
    fn only_our_old_logs_go() {
        let dir = folder();
        let log = Log::new(&dir.path());
        let runs = dir.path().join("runs");
        std::fs::create_dir_all(&runs).unwrap();
        let today = file_name((now_ms() / 86_400_000) as i64);
        for f in ["2020-01-01.jsonl", "notes.txt", "20200101-120000.jsonl", "2020-01-01.jsonl.bak", &today] {
            std::fs::write(runs.join(f), "").unwrap();
        }
        log.tidy(14);
        let mut left: Vec<_> = std::fs::read_dir(&runs).unwrap().map(|f| f.unwrap().file_name().into_string().unwrap()).collect();
        left.sort();
        let mut want = vec!["2020-01-01.jsonl.bak".to_string(), "20200101-120000.jsonl".into(), "notes.txt".into(), today];
        want.sort();
        assert_eq!(left, want);
    }

    #[test]
    fn content_is_not_named() {
        assert_eq!(safe_name(&el(1, Role::Button, "Bold")), "button \"Bold\"");
        assert_eq!(safe_name(&el(1, Role::ListItem, "Bob: your test results")), "item");
        assert_eq!(safe_name(&el(1, Role::Tab, "My bank")), "tab");
        assert_eq!(safe_name(&Element { web: true, ..el(1, Role::Button, "Message Bob") }), "button");
    }
}
