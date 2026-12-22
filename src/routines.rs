//! Only these typed local actions can run unattended. No agent/tool dispatch here.
use crate::{engine, local::Endpoint, now};
use anyhow::{Context, Result, ensure};
use chrono::{Local, TimeZone};
use croner::Cron;
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use std::time::Duration;

#[derive(Debug)]
pub struct Proposal {
    pub when: String,
    pub action: String,
    pub message: String,
}
// Built once per check and dropped right away, so the size gap between variants costs nothing.
#[allow(clippy::large_enum_variant)]
enum Trigger {
    Clock(Cron),
    Disk(u64),
    Ram(u64),
}
#[test]
fn catchup_and_threshold_are_not_replayed() -> Result<()> {
    let mut db = Connection::open_in_memory()?;
    init(&db)?;
    let at = now();
    let mut sample = Sample {
        disk: Some(1000),
        ram: 800_000_000,
    };
    for when in ["* * * * *", "disk_below_gb:5"] {
        Proposal::parse(&json!({"action":"system_check","message":"free","when":when}))?
            .save(&db, at)?;
    }
    assert_eq!(due(&mut db, at + 3600, &sample)?.len(), 2);
    assert!(due(&mut db, at + 3600, &sample)?.is_empty());
    assert_eq!(due(&mut db, at + 3660, &sample)?.len(), 1);
    sample.disk = Some(9_000_000_000);
    assert_eq!(due(&mut db, at + 3720, &sample)?.len(), 1);
    sample.disk = Some(1);
    assert_eq!(due(&mut db, at + 3780, &sample)?.len(), 2);
    assert!(
        Proposal::parse(&json!({"action":"run_command","message":"anything","when":"* * * * *"}))
            .is_err()
    );
    Ok(())
}
fn trigger(s: &str) -> Result<Trigger> {
    ensure!(s.len() <= 64, "Schedule too long");
    if let Some((name, val)) = s.split_once(':') {
        let limit: u64 = val.parse()?;
        ensure!((1..=1_000_000).contains(&limit), "Threshold out of range");
        return Ok(match name {
            "disk_below_gb" => Trigger::Disk(limit * 1_000_000_000),
            "ram_below_mb" => Trigger::Ram(limit * 1_000_000),
            _ => anyhow::bail!("Unknown threshold"),
        });
    }
    ensure!(
        s.split_whitespace().count() == 5
            && s.bytes()
                .all(|b| b.is_ascii_digit() || b" *,-/".contains(&b)),
        "Use five numeric cron fields, e.g. 0 9 * * *"
    );
    Ok(Trigger::Clock(s.parse()?))
}
fn next(t: &Trigger, at: i64) -> Result<i64> {
    match t {
        Trigger::Clock(c) => Ok(c
            .find_next_occurrence(
                &Local
                    .timestamp_opt(at, 0)
                    .single()
                    .context("Invalid time")?,
                false,
            )?
            .timestamp()),
        _ => Ok(at + 60),
    }
}
fn stamp(time: i64) -> String {
    Local
        .timestamp_opt(time, 0)
        .single()
        .map(|d| d.format("%a %b %d %H:%M").to_string())
        .unwrap_or_default()
}
// Only override model timing for an unambiguous, standalone recurrence.
fn explicit_time(request: &str) -> Result<Option<String>> {
    let text = request
        .trim()
        .trim_end_matches(['.', '!', '?'])
        .to_ascii_lowercase();
    let words: Vec<_> = text.split_whitespace().collect();
    let Some(i) = words.iter().position(|s| matches!(*s, "every" | "daily")) else {
        return Ok(None);
    };
    if words[..i].iter().any(|s| {
        matches!(
            *s,
            "below"
                | "above"
                | "under"
                | "if"
                | "when"
                | "weekdays"
                | "between"
                | "until"
                | "except"
        )
    }) {
        return Ok(None);
    }
    match &words[i..] {
        ["every", n, "minutes" | "minute" | "min" | "mins"] => {
            let n: u32 = n.parse().context("Specify a numeric minute interval")?;
            ensure!(
                n > 0 && n <= 60 && 60 % n == 0,
                "Use a minute interval that divides one hour evenly"
            );
            Ok(Some(if n == 60 {
                "0 * * * *".into()
            } else {
                format!("*/{n} * * * *")
            }))
        }
        ["daily", "at", time @ ..] | ["every", "day", "at", time @ ..] => {
            if time.len() > 2 {
                return Ok(None);
            }
            let raw = time.concat();
            let Some(clock) = raw.strip_suffix("am").or_else(|| raw.strip_suffix("pm")) else {
                return Ok(None);
            };
            let (h, m) = clock.split_once(':').unwrap_or((clock, "0"));
            let (h, m) = (h.parse::<u32>()?, m.parse::<u32>()?);
            ensure!((1..=12).contains(&h) && m < 60, "Invalid local clock time");
            let hour = h % 12 + if raw.ends_with("pm") { 12 } else { 0 };
            Ok(Some(format!("{m} {hour} * * *")))
        }
        _ => Ok(None),
    }
}
#[test]
fn correct_model_timing_before_approval() -> Result<()> {
    for (q, wrong, right) in [
        ("Stretch every day at 2 PM", "0 2 * * *", "0 14 * * *"),
        (
            "Check memory every 15 minutes",
            "ram_below_mb:500",
            "*/15 * * * *",
        ),
        ("Stretch daily at 12:30am", "0 12 * * *", "30 0 * * *"),
        ("Stretch daily at 12 PM", "0 0 * * *", "0 12 * * *"),
    ] {
        let p = Proposal::from_request(
            q,
            &json!({"action":"reminder","message":"Test","when":wrong}),
        )?;
        assert_eq!(p.when, right);
    }
    assert!(explicit_time("Check every 17 minutes").is_err());
    assert_eq!(explicit_time("Check every 10 minutes on weekdays")?, None);
    Ok(())
}
impl Proposal {
    pub fn from_request(request: &str, args: &Value) -> Result<Self> {
        if let Some(when) = explicit_time(request)? {
            ensure!(args.is_object(), "Expected routine fields");
            let mut corrected = args.clone();
            corrected["when"] = json!(when);
            Self::parse(&corrected)
        } else {
            Self::parse(args)
        }
    }
    pub fn parse(args: &Value) -> Result<Self> {
        let get = |k| crate::tools::arg(args, k).to_owned();
        let p = Self {
            when: get("when"),
            action: get("action"),
            message: get("message"),
        };
        ensure!(
            matches!(p.action.as_str(), "reminder" | "system_check" | "report"),
            "Only reminder, system_check or report"
        );
        ensure!(
            !p.message.is_empty()
                && p.message.len() <= 160
                && !p.message.chars().any(char::is_control),
            "Use a short title"
        );
        next(&trigger(&p.when)?, now())?;
        Ok(p)
    }
    pub fn preview(&self) -> String {
        let when = match trigger(&self.when) {
            Ok(Trigger::Clock(c)) => {
                let mut t = now();
                let mut times = vec![];
                let clock = Trigger::Clock(c);
                for _ in 0..2 {
                    if let Ok(x) = next(&clock, t) {
                        times.push(stamp(x));
                        t = x
                    }
                }
                format!("Local time: {}\nNext: {}", self.when, times.join(", "))
            }
            Ok(Trigger::Disk(n)) => {
                format!("When Twyn's drive drops below {} GB", n / 1_000_000_000)
            }
            _ => format!(
                "When available RAM drops below {} MB",
                self.when.split(':').next_back().unwrap_or_default()
            ),
        };
        format!("{when}\nAction: {}\nLabel: {}", self.action, self.message)
    }
    pub fn save(&self, db: &Connection, at: i64) -> Result<()> {
        crate::lockdown::require_online()?;
        let t = trigger(&self.when)?;
        let due = if matches!(t, Trigger::Clock(_)) {
            next(&t, at)?
        } else {
            at
        };
        let added = db
            .execute(
                "INSERT INTO routine(spec,action,label,due) SELECT ?,?,?,?
             WHERE (SELECT count(*) FROM routine)<32",
                params![self.when, self.action, self.message, due],
            )
            .map_err(|e| {
                if e.sqlite_error().is_some_and(|err| {
                    err.extended_code.get() == rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE
                }) {
                    anyhow::anyhow!("This routine already exists. Check whether it is paused.")
                } else {
                    e.into()
                }
            })?;
        ensure!(added == 1, "Limit of 32 routines reached");
        Ok(())
    }
}
pub fn init(db: &Connection) -> Result<()> {
    db.busy_timeout(Duration::from_secs(2))?;
    db.execute_batch("CREATE TABLE IF NOT EXISTS routine(id INTEGER PRIMARY KEY AUTOINCREMENT,spec TEXT NOT NULL,action TEXT NOT NULL,label TEXT NOT NULL,due INTEGER NOT NULL,paused INTEGER DEFAULT 0,latched INTEGER DEFAULT 0,UNIQUE(spec,action,label));
 CREATE TABLE IF NOT EXISTS routine_log(id INTEGER PRIMARY KEY AUTOINCREMENT,job INTEGER,at INTEGER,result TEXT);")?;
    Ok(())
}

struct Sample {
    disk: Option<u64>,
    ram: u64,
}
impl Sample {
    fn collect() -> Self {
        let mut sys = sysinfo::System::new();
        sys.refresh_memory();
        Self {
            disk: fs2::available_space(engine::data_dir()).ok(),
            ram: sys.available_memory(),
        }
    }
    fn text(&self) -> String {
        format!(
            "Free disk: {} · available RAM: {} MB",
            self.disk
                .map(|d| format!("{:.1} GB", d as f64 / 1e9))
                .unwrap_or_else(|| "unknown".into()),
            self.ram / 1_000_000
        )
    }
}

struct Fired {
    id: i64,
    text: String,
    ai: bool,
}
// Claim and log in one transaction. Coalesce missed runs after sleep; never replay a backlog.
fn due(db: &mut Connection, at: i64, sample: &Sample) -> Result<Vec<Fired>> {
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let rows = tx
        .prepare("SELECT id,spec,action,label,latched FROM routine WHERE paused=0 AND due<=?")?
        .query_map([at], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, bool>(4)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut jobs = vec![];
    for (id, spec, action, label, latch) in rows {
        let t = trigger(&spec)?;
        let low = match &t {
            Trigger::Clock(_) => false,
            Trigger::Disk(n) => sample.disk.map_or(latch, |d| d < *n),
            Trigger::Ram(n) => sample.ram < *n,
        };
        tx.execute(
            "UPDATE routine SET due=?,latched=? WHERE id=?",
            params![next(&t, at)?, low, id],
        )?;
        if !matches!(t, Trigger::Clock(_)) && (!low || latch) {
            continue;
        }
        let text = if action == "reminder" {
            label
        } else {
            format!("{label} · {}", sample.text())
        };
        tx.execute(
            "INSERT INTO routine_log(job,at,result) VALUES(?,?,?)",
            params![id, at, text],
        )?;
        jobs.push(Fired {
            id: tx.last_insert_rowid(),
            text,
            ai: action == "report",
        });
    }
    tx.execute(
        "DELETE FROM routine_log WHERE id <= (SELECT max(id) FROM routine_log)-200",
        [],
    )?;
    tx.commit()?;
    Ok(jobs)
}
async fn summarize(at: Endpoint, stats: String) -> Result<String> {
    crate::servers::require_allowed(&at.url)?;
    let v:Value=crate::local::direct_client()?.post(format!("{}/v1/chat/completions",at.url)).timeout(Duration::from_secs(45)).bearer_auth(&at.key).json(&at.request(json!({"messages":[{"role":"user","content":format!("Explain these measurements in one short sentence without guessing totals: {stats}")}],"max_tokens":90,"temperature":0}))).send().await?.error_for_status()?.json().await?;
    Ok(crate::local::prose(
        v["choices"][0]["message"]["content"]
            .as_str()
            .context("No summary")?,
        0,
    )
    .chars()
    .filter(|c| !c.is_control())
    .take(400)
    .collect())
}
/// Runs due routines in the background, at most once a second.
#[derive(Default)]
pub struct Ticker {
    /// The latest thing a routine wants the user to see.
    pub alert: String,
    last: i64,
    summary: Option<tokio::task::JoinHandle<(Vec<i64>, String)>>,
}
impl Ticker {
    /// Run whatever is due. Returns true when something happened that the user should see.
    pub async fn tick(&mut self, db: &mut Connection, endpoint: Option<Endpoint>) -> Result<bool> {
        if crate::lockdown::enabled() {
            if let Some(task) = self.summary.take() {
                task.abort();
            }
            return Ok(false);
        }
        let at = now();
        if self.last == at {
            return Ok(false);
        }
        self.last = at;
        let mut changed = false;
        if self.summary.as_ref().is_some_and(|s| s.is_finished())
            && let Ok((ids, text)) = self.summary.take().unwrap().await
        {
            for id in ids {
                db.execute(
                    "UPDATE routine_log SET result=result||? WHERE id=?",
                    params![format!(" · {text}"), id],
                )?;
            }
            changed = true;
        }
        if db
            .prepare_cached("SELECT 1 FROM routine WHERE paused=0 AND due<=?")?
            .exists([at])?
        {
            let sample = Sample::collect();
            let jobs = due(db, at, &sample)?;
            let mut ids = vec![];
            for job in jobs {
                self.alert = job.text;
                changed = true;
                if job.ai {
                    ids.push(job.id)
                }
            }
            if !ids.is_empty()
                && self.summary.is_none()
                && let Some(ep) = endpoint
            {
                self.summary = Some(tokio::spawn(async move {
                    (
                        ids,
                        crate::lockdown::online(summarize(ep, sample.text()))
                            .await
                            .and_then(|v| v)
                            .unwrap_or_else(|_| "Summary unavailable".into()),
                    )
                }));
            }
        }
        Ok(changed)
    }
}

/// A saved routine, for listing.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Routine {
    pub id: i64,
    pub paused: bool,
    pub spec: String,
    pub action: String,
    pub label: String,
    /// When it next runs, as local time.
    pub next: String,
}

/// Every saved routine, newest first.
pub fn list(db: &Connection) -> Result<Vec<Routine>> {
    Ok(db
        .prepare("SELECT id,paused,spec,action,label,due FROM routine ORDER BY id DESC")?
        .query_map([], |r| {
            Ok(Routine {
                id: r.get(0)?,
                paused: r.get(1)?,
                spec: r.get(2)?,
                action: r.get(3)?,
                label: r.get(4)?,
                next: stamp(r.get(5)?),
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?)
}

/// What routines did recently, newest first: (when, what happened).
pub fn activity(db: &Connection, limit: u32) -> Result<Vec<(String, String)>> {
    Ok(db
        .prepare("SELECT at,result FROM routine_log ORDER BY id DESC LIMIT ?")?
        .query_map([limit], |r| Ok((stamp(r.get(0)?), r.get(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?)
}

/// Pause a routine, or resume it from now.
pub fn toggle(db: &Connection, id: i64) -> Result<()> {
    let paused: bool = db.query_row("SELECT paused FROM routine WHERE id=?", [id], |r| r.get(0))?;
    set_paused(db, id, !paused)
}

/// A stale view must never reverse a pause or move an already active job's due time.
pub fn set_paused(db: &Connection, id: i64, paused: bool) -> Result<()> {
    crate::lockdown::require_online()?;
    let changed = if paused {
        db.execute("UPDATE routine SET paused=1 WHERE id=? AND paused=0", [id])?
    } else {
        let spec: String =
            db.query_row("SELECT spec FROM routine WHERE id=?", [id], |r| r.get(0))?;
        db.execute(
            "UPDATE routine SET paused=0,due=?,latched=0 WHERE id=? AND paused=1",
            params![next(&trigger(&spec)?, now())?, id],
        )?
    };
    ensure!(changed == 1, "Routine changed. Refresh the list.");
    Ok(())
}

pub fn delete(db: &Connection, id: i64) -> Result<()> {
    crate::lockdown::require_online()?;
    ensure!(
        db.execute("DELETE FROM routine WHERE id=?", [id])? == 1,
        "Routine no longer exists"
    );
    Ok(())
}

/// A dropped reply means the outcome is unknown, even if the UI already wrote to SQLite.
#[derive(Debug, PartialEq, Eq)]
pub enum Decision {
    Saved,
    Declined,
    ReviewRequired,
    Failed(String),
}
pub type Reply = tokio::sync::oneshot::Sender<Decision>;

/// Give the UI and the tool dispatcher the same result of a single save attempt.
pub fn decide(db: &Connection, p: &Proposal, approve: bool, reply: Reply) -> Result<bool> {
    ensure!(
        !reply.is_closed(),
        "Routine request expired. Nothing saved."
    );
    if !approve {
        let _ = reply.send(Decision::Declined);
        return Ok(false);
    }
    if let Err(e) = p.save(db, now()) {
        let message = format!("Could not save routine: {e}");
        let _ = reply.send(Decision::Failed(message.clone()));
        anyhow::bail!(message);
    }
    let _ = reply.send(Decision::Saved);
    Ok(true)
}

#[test]
fn approvals_report_save_failure_without_replacing_jobs() -> Result<()> {
    use tokio::sync::oneshot::channel;
    let db = Connection::open_in_memory()?;
    init(&db)?;
    let p = Proposal::parse(&json!({"when":"* * * * *","action":"reminder","message":"Test"}))?;
    let (tx, mut rx) = channel();
    assert!(!decide(&db, &p, false, tx)?);
    assert_eq!(rx.try_recv()?, Decision::Declined);
    let (tx, rx) = channel();
    drop(rx);
    assert!(decide(&db, &p, true, tx).is_err());
    assert!(list(&db)?.is_empty());
    let (tx, mut rx) = channel();
    assert!(decide(&db, &p, true, tx)?);
    assert_eq!(rx.try_recv()?, Decision::Saved);
    let id = list(&db)?[0].id;
    set_paused(&db, id, true)?;
    let (tx, mut rx) = channel();
    let err = decide(&db, &p, true, tx).unwrap_err().to_string();
    assert!(err.contains("already exists"));
    assert_eq!(rx.try_recv()?, Decision::Failed(err));
    let rows = list(&db)?;
    assert_eq!(rows.len(), 1);
    assert!(rows[0].paused && rows[0].id == id);
    db.execute_batch("PRAGMA query_only = ON")?;
    let (tx, mut rx) = channel();
    let other = Proposal {
        message: "Another".into(),
        ..p
    };
    let err = decide(&db, &other, true, tx).unwrap_err().to_string();
    assert_eq!(rx.try_recv()?, Decision::Failed(err));
    assert_eq!(list(&db)?.len(), 1);
    Ok(())
}

#[test]
fn management_keeps_due_jobs_and_results() -> Result<()> {
    let mut db = Connection::open_in_memory()?;
    init(&db)?;
    let at = now();
    for label in ["first", "second"] {
        Proposal::parse(&json!({"when":"* * * * *","action":"reminder","message":label}))?
            .save(&db, at - 120)?;
    }
    let rows = list(&db)?;
    let sample = Sample { disk: None, ram: 0 };
    set_paused(&db, rows[0].id, true)?;
    assert!(set_paused(&db, rows[1].id, false).is_err());
    assert_eq!(due(&mut db, at, &sample)?.len(), 1);
    assert_eq!(activity(&db, 1)?[0].1, "first");
    set_paused(&db, rows[0].id, false)?;
    delete(&db, rows[1].id)?;
    assert!(delete(&db, rows[1].id).is_err());
    assert!(due(&mut db, at, &sample)?.is_empty());
    assert_eq!(due(&mut db, at + 120, &sample)?.len(), 1);
    assert_eq!(activity(&db, 2)?[0].1, "second");
    Ok(())
}
