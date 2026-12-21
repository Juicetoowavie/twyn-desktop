//! Local agent receipts. No arguments, paths, prompts or tool output are stored here.
//! A dispatch is only permission to start: missing results stay unknown across restarts.
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, params};

pub(crate) fn init(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS tool_activity(
            id INTEGER PRIMARY KEY AUTOINCREMENT, started INTEGER NOT NULL,
            tool TEXT NOT NULL, admin INTEGER NOT NULL,
            state TEXT NOT NULL, finished INTEGER
        );",
    )?;
    Ok(())
}

pub(crate) struct Ticket {
    db: Connection,
    pub id: i64,
}

impl Ticket {
    fn insert(mut db: Connection, tool: &str, admin: bool) -> Result<Self> {
        let tx = db.transaction()?;
        tx.execute(
            "INSERT INTO tool_activity(started,tool,admin,state) VALUES(?,?,?,'requested')",
            params![crate::now(), tool, admin],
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
        Ok(Self { db, id })
    }

    pub async fn request(name: &str, admin: bool) -> Result<Self> {
        ensure!(crate::tools::is_tool(name), "Unknown tool");
        let name = name.to_owned();
        tokio::task::spawn_blocking(move || {
            #[cfg(not(test))]
            let db = crate::store::reopen()?;
            #[cfg(test)]
            let db = {
                let db = Connection::open_in_memory()?;
                init(&db)?;
                db
            };
            Self::insert(db, &name, admin)
        })
        .await?
        .context("Couldn't record the request. No tool started.")
    }

    pub async fn dispatch(self) -> Result<Self> {
        tokio::task::spawn_blocking(move || {
            ensure!(
                self.db.execute(
                    "UPDATE tool_activity SET state='dispatched' WHERE id=? AND state='requested'",
                    [self.id]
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
                    "UPDATE tool_activity SET state=?,finished=? WHERE id=? AND state=?",
                    params![state, crate::now(), self.id, required]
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
            ensure!(self.db.execute("UPDATE tool_activity SET state='declined',finished=? WHERE id=? AND state='dispatched' AND tool='schedule'",
                params![crate::now(),self.id])?==1,"Missing routine receipt");
            Ok(())
        }).await?
    }
}

pub fn recent(db: &Connection) -> Result<Vec<String>> {
    let mut stmt=db.prepare("SELECT id,datetime(started,'unixepoch','localtime'),tool,admin,state FROM tool_activity ORDER BY id DESC LIMIT 30")?;
    let rows = stmt.query_map([], |row| {
        let id: i64 = row.get(0)?;
        let time: String = row.get(1)?;
        let tool: String = row.get(2)?;
        let admin = if row.get::<_, bool>(3)? {
            " (administrator)"
        } else {
            ""
        };
        let state: String = row.get(4)?;
        let description = match state.as_str() {
            "requested" => "awaiting decision or interrupted before dispatch",
            "dispatched" => "dispatched, outcome unknown",
            "completed" => "completed",
            "verified" => "verified change",
            "blocked" => "blocked",
            "declined" => "declined",
            "skipped" => "skipped",
            "failed" => "failed",
            _ => "unknown",
        };
        Ok(format!("#{id}  {time}  {tool}{admin}  {description}"))
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

#[cfg(test)]
mod tests {
    use super::*;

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
