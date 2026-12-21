//! Local agent receipts. No arguments, paths, prompts or tool output are stored here.
//! A dispatch is only permission to start: missing results stay unknown across restarts.
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, params};

/// One identity per user request, independent of provider call IDs and UI counters.
/// Task-local scope also covers nested search calls, never other simultaneous clients.
#[derive(Clone, Copy)]
pub struct Run {
    id: i64,
    chat: Option<i64>,
    surface: &'static str,
}

tokio::task_local! { static CURRENT: Run; }

impl Run {
    pub fn new(chat: Option<i64>, surface: &'static str) -> Result<Self> {
        ensure!(
            matches!(surface, "desktop" | "hud" | "terminal" | "ask" | "agent"),
            "Unknown client"
        );
        let mut bytes = [0; 8];
        getrandom::fill(&mut bytes)
            .map_err(|_| anyhow::anyhow!("Could not identify this request"))?;
        Ok(Self {
            id: i64::from_le_bytes(bytes),
            chat,
            surface,
        })
    }

    pub async fn track<F: std::future::Future>(self, task: F) -> F::Output {
        CURRENT.scope(self, task).await
    }

    /// A brand new HUD conversation gets its chat ID only when the reply is saved.
    pub fn bind_chat(self, db: &Connection, chat: i64) -> Result<()> {
        ensure!(
            self.chat.is_none() && self.surface == "hud",
            "Unexpected chat binding"
        );
        db.execute("UPDATE tool_activity SET chat_id=? WHERE run_id=? AND surface='hud' AND chat_id IS NULL AND EXISTS(SELECT 1 FROM chat WHERE id=? AND hud=1)",params![chat,self.id,chat])?;
        Ok(())
    }
}

pub(crate) fn init(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS tool_activity(
            id INTEGER PRIMARY KEY AUTOINCREMENT, started INTEGER NOT NULL,
            tool TEXT NOT NULL, admin INTEGER NOT NULL,
            state TEXT NOT NULL, finished INTEGER
        );",
    )?;
    // CLI and desktop may open an older profile together.
    let tx = rusqlite::Transaction::new_unchecked(db, rusqlite::TransactionBehavior::Immediate)?;
    if !tx
        .prepare("SELECT 1 FROM pragma_table_info('tool_activity') WHERE name='run_id'")?
        .exists([])?
    {
        tx.execute_batch(
            "ALTER TABLE tool_activity ADD COLUMN run_id INTEGER;
            ALTER TABLE tool_activity ADD COLUMN chat_id INTEGER;
            ALTER TABLE tool_activity ADD COLUMN surface TEXT;",
        )?;
    }
    tx.execute_batch("CREATE INDEX IF NOT EXISTS activity_run ON tool_activity(run_id);")?;
    tx.commit()?;
    Ok(())
}

pub(crate) struct Ticket {
    db: Connection,
    pub id: i64,
    run: i64,
}

impl Ticket {
    #[cfg(test)]
    fn insert(db: Connection, tool: &str, admin: bool) -> Result<Self> {
        Self::insert_for(db, tool, admin, Run::new(None, "agent")?)
    }
    fn insert_for(mut db: Connection, tool: &str, admin: bool, run: Run) -> Result<Self> {
        let tx = db.transaction()?;
        tx.execute(
            "INSERT INTO tool_activity(started,tool,admin,state,run_id,chat_id,surface) VALUES(?,?,?,'requested',?,?,?)",
            params![crate::now(), tool, admin,run.id,run.chat,run.surface],
        )?;
        let id = tx.last_insert_rowid();
        // Keep recent receipts. Never evict an active request from another window.
        if id % 64 == 0 {
            tx.execute(
                "DELETE FROM tool_activity WHERE id<=? AND (finished IS NOT NULL OR started<?)",
                params![id - 1000, crate::now() - 86400],
            )?;
        }
        tx.commit()?;
        Ok(Self {
            db,
            id,
            run: run.id,
        })
    }

    pub async fn request(name: &str, admin: bool) -> Result<Self> {
        ensure!(crate::tools::is_tool(name), "Unknown tool");
        let name = name.to_owned();
        let run = CURRENT
            .try_with(|r| *r)
            .map(Ok)
            .unwrap_or_else(|_| Run::new(None, "agent"))?;
        tokio::task::spawn_blocking(move || {
            #[cfg(not(test))]
            let db = crate::store::reopen()?;
            #[cfg(test)]
            let db = {
                let db = Connection::open_in_memory()?;
                init(&db)?;
                db
            };
            Self::insert_for(db, &name, admin, run)
        })
        .await?
        .context("Couldn't record the request. No tool started.")
    }

    pub async fn dispatch(self) -> Result<Self> {
        tokio::task::spawn_blocking(move || {
            ensure!(
                self.db.execute(
                    "UPDATE tool_activity SET state='dispatched' WHERE id=? AND run_id=? AND state='requested'",
                    [self.id,self.run]
                )? == 1,
                "Missing or stale request"
            );
            Ok::<_, anyhow::Error>(self)
        })
        .await?
        .context("Couldn't record dispatch. No tool started.")
    }

    pub async fn finish(self, state: &'static str) -> Result<()> {
        tokio::task::spawn_blocking(move || {
            let required = if matches!(state, "completed" | "failed" | "verified" | "skipped") {
                "dispatched"
            } else {
                "requested"
            };
            ensure!(
                self.db.execute(
                    "UPDATE tool_activity SET state=?,finished=? WHERE id=? AND state=? AND run_id=?",
                    params![state, crate::now(), self.id, required,self.run]
                )? == 1,
                "Missing or stale receipt"
            );
            Ok::<_, anyhow::Error>(())
        })
        .await?
        .context("Couldn't record the final result. Check the current state before retrying.")
    }

    // Routine approvals save the routine in the receiving UI. A negative
    // answer after handoff explicitly confirms nothing was scheduled.
    pub async fn routine_declined(self) -> Result<()> {
        tokio::task::spawn_blocking(move || {
            ensure!(self.db.execute("UPDATE tool_activity SET state='declined',finished=? WHERE id=? AND run_id=? AND state='dispatched' AND tool='schedule'",
                params![crate::now(),self.id,self.run])?==1,"Missing routine receipt");
            Ok(())
        }).await?
    }
}

pub fn recent(db: &Connection) -> Result<Vec<String>> {
    list(db, false)
}

pub fn list(db: &Connection, unresolved: bool) -> Result<Vec<String>> {
    let mut stmt=db.prepare("SELECT id,datetime(started,'unixepoch','localtime'),tool,admin,state,surface,chat_id,run_id
        FROM tool_activity WHERE NOT ?1 OR state='dispatched' ORDER BY id DESC LIMIT CASE WHEN ?1 THEN -1 ELSE 30 END")?;
    let rows = stmt.query_map([unresolved], |row| {
        let id: i64 = row.get(0)?;
        let time: String = row.get(1)?;
        let tool: String = row.get(2)?;
        let admin = if row.get::<_, bool>(3)? {
            " (administrator)"
        } else {
            ""
        };
        let state: String = row.get(4)?;
        let mut origin = String::new();
        if let Some(run) = row.get::<_, Option<i64>>(7)? {
            let client: String = row.get(5)?;
            let chat = row
                .get::<_, Option<i64>>(6)?
                .map(|n| format!(" chat {n}"))
                .unwrap_or_default();
            origin = format!("{client}{chat} · run {:08x}  ", run as u32);
        }
        let description = match state.as_str() {
            "requested" => "awaiting decision or interrupted before dispatch",
            "dispatched" => "dispatched, outcome unknown",
            "completed" => "completed",
            "verified" => "verified change",
            "blocked" => "blocked",
            "declined" => "declined",
            "skipped" => "skipped",
            "failed" => "failed",
            "interrupted" => "interrupted before dispatch",
            _ => "unknown",
        };
        Ok(format!(
            "#{id}  {time}  {origin}{tool}{admin}  {description}"
        ))
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_receipts_remain_visible_and_unresolved_outlive_recent_window() -> Result<()> {
        let db = Connection::open_in_memory()?;
        db.execute_batch("CREATE TABLE tool_activity(id INTEGER PRIMARY KEY AUTOINCREMENT,started INTEGER NOT NULL, tool TEXT NOT NULL,admin INTEGER NOT NULL,state TEXT NOT NULL,finished INTEGER);
            INSERT INTO tool_activity(started,tool,admin,state) VALUES(10,'run_command',1,'dispatched');")?;
        init(&db)?;
        init(&db)?;
        for _ in 0..32 {
            db.execute("INSERT INTO tool_activity(started,tool,admin,state) VALUES(10,'read_file',0,'completed')",[])?;
        }
        assert_eq!(recent(&db)?.len(), 30);
        let unresolved = list(&db, true)?;
        assert_eq!(unresolved.len(), 1);
        assert!(unresolved[0].starts_with("#1  ") && unresolved[0].ends_with("outcome unknown"));
        Ok(())
    }

    #[tokio::test]
    async fn run_scope_is_private_and_does_not_cross_tasks() -> Result<()> {
        let a = Run::new(Some(7), "terminal")?;
        let b = Run::new(None, "hud")?;
        let (one, two) = tokio::join!(
            a.track(async {
                tokio::task::yield_now().await;
                Ticket::request("write_file", false).await
            }),
            b.track(async { Ticket::request("read_file", false).await })
        );
        let one = one?;
        let two = two?;
        assert_eq!(one.run, a.id);
        assert_eq!(two.run, b.id);
        assert!(recent(&one.db)?[0].contains("terminal chat 7"));
        two.db.execute_batch(
            "CREATE TABLE chat(id INTEGER PRIMARY KEY,hud INTEGER);INSERT INTO chat VALUES(9,1);",
        )?;
        b.bind_chat(&two.db, 9)?;
        assert!(recent(&two.db)?[0].contains("hud chat 9"));
        one.db
            .execute("UPDATE tool_activity SET run_id=0 WHERE id=1", [])?;
        assert!(one.dispatch().await.is_err());
        two.finish("interrupted").await?;
        Ok(())
    }

    #[tokio::test]
    async fn interrupted_dispatch_survives_reopen_without_becoming_success() {
        let root = std::env::temp_dir().join(format!(
            "twyn-receipts-{}-{}",
            std::process::id(),
            crate::now()
        ));
        std::fs::create_dir(&root).unwrap();
        let path = root.join("fixture.sqlite3");
        let db = Connection::open(&path).unwrap();
        init(&db).unwrap();
        let ticket = Ticket::insert(db, "run_command", true).unwrap();
        drop(ticket.dispatch().await.unwrap());
        let db = Connection::open(&path).unwrap();
        assert!(recent(&db).unwrap()[0].contains("outcome unknown"));
        let ticket = Ticket::insert(db, "write_file", false).unwrap();
        assert!(ticket.finish("verified").await.is_err());
        let db = Connection::open(&path).unwrap();
        let ticket = Ticket::insert(db, "read_file", false).unwrap();
        ticket
            .dispatch()
            .await
            .unwrap()
            .finish("completed")
            .await
            .unwrap();
        let db = Connection::open(&path).unwrap();
        let rows = recent(&db).unwrap();
        assert!(rows[0].ends_with("completed"));
        assert!(rows[1].ends_with("before dispatch"));
        assert!(rows[2].ends_with("outcome unknown"));
        drop(db);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn failed_dispatch_never_returns_permission_to_start() {
        let db = Connection::open_in_memory().unwrap();
        init(&db).unwrap();
        let ticket = Ticket::insert(db, "run_command", false).unwrap();
        ticket.db.execute_batch("PRAGMA query_only=ON").unwrap();
        assert!(ticket.dispatch().await.is_err());
    }
}
