//! SQLite storage: metric samples (raw for 24 h, then hourly for 90 days),
//! the activity log, action runs, last scan results and maintenance state.

use std::path::Path;
use std::sync::Mutex;

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

use crate::events::Msg;
use crate::util::now_ms;

const HOUR_MS: u64 = 3_600_000;

/// Database handle shared across threads.
pub struct Db {
    conn: Mutex<Connection>,
}

/// (newly raised alert ids, resolved (id, level) pairs).
pub type AlertDiff = (Vec<String>, Vec<(String, String)>);

/// Filter and page for [`Db::events_page`]; `None` means "no bound".
#[derive(Debug, Clone, PartialEq)]
pub struct EventQuery {
    /// Oldest timestamp to include (unix ms).
    pub from: Option<u64>,
    /// Newest timestamp to include (unix ms).
    pub to: Option<u64>,
    /// Only this kind (`alert`, `action`, `scan`, `system`).
    pub kind: Option<String>,
    pub offset: u32,
    pub limit: u32,
    /// Only what the Command center's Recent activity shows: no system rows
    /// and no "Resolved" alert rows (those stay in the Log).
    pub activity: bool,
    /// Only warning and critical rows (the notifications panel).
    pub important: bool,
}

impl Default for EventQuery {
    fn default() -> Self {
        Self {
            from: None,
            to: None,
            kind: None,
            offset: 0,
            limit: 50,
            activity: false,
            important: false,
        }
    }
}

/// One point of a history series.
#[derive(Debug, Clone, PartialEq)]
pub struct Point {
    pub ts: u64,
    pub avg: f64,
    pub min: f64,
    pub max: f64,
}

/// Result of queueing an approved action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Queued {
    /// A new pending run with this id.
    New(i64),
    /// A run of the same action is already active; nothing was queued.
    Busy(i64),
}

impl Db {
    /// Open (and create) the database file.
    pub fn open(path: &Path) -> Result<Self, String> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        let conn = Connection::open(path).map_err(|e| e.to_string())?;
        Self::init(conn)
    }

    /// In-memory database (tests).
    #[cfg(test)]
    pub fn memory() -> Self {
        Self::init(Connection::open_in_memory().expect("sqlite memory")).expect("init")
    }

    fn init(conn: Connection) -> Result<Self, String> {
        conn.execute_batch(
            "PRAGMA journal_mode=WAL;
             PRAGMA synchronous=NORMAL;
             PRAGMA cache_size=-512;
             CREATE TABLE IF NOT EXISTS samples(ts INTEGER NOT NULL, key TEXT NOT NULL, value REAL NOT NULL);
             CREATE INDEX IF NOT EXISTS samples_key_ts ON samples(key, ts);
             CREATE TABLE IF NOT EXISTS hourly(ts INTEGER NOT NULL, key TEXT NOT NULL, avg REAL, min REAL, max REAL, n INTEGER, PRIMARY KEY(key, ts));
             CREATE TABLE IF NOT EXISTS events(id INTEGER PRIMARY KEY, ts INTEGER NOT NULL, level TEXT NOT NULL, kind TEXT NOT NULL, title TEXT NOT NULL, detail TEXT);
             CREATE INDEX IF NOT EXISTS events_ts ON events(ts);
             CREATE INDEX IF NOT EXISTS events_kind_ts ON events(kind, ts);
             CREATE TABLE IF NOT EXISTS runs(id INTEGER PRIMARY KEY, action_id TEXT NOT NULL, title TEXT NOT NULL, created_ts INTEGER NOT NULL,
                 execute_at INTEGER NOT NULL, status TEXT NOT NULL, command TEXT, result TEXT, finished_ts INTEGER, backup TEXT, est_bytes INTEGER);
             CREATE TABLE IF NOT EXISTS scans(kind TEXT PRIMARY KEY, ts INTEGER NOT NULL, data TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS maintenance(task TEXT PRIMARY KEY, last_run INTEGER, status TEXT, duration_ms INTEGER, message TEXT);
             CREATE TABLE IF NOT EXISTS alerts_seen(id TEXT PRIMARY KEY, level TEXT, first_ts INTEGER, last_ts INTEGER);
             CREATE TABLE IF NOT EXISTS settings(key TEXT PRIMARY KEY, value TEXT NOT NULL);",
        )
        .map_err(|e| e.to_string())?;
        migrate(&conn).map_err(|e| e.to_string())?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    /// Read one stored setting.
    pub fn setting(&self, key: &str) -> Option<String> {
        self.with(|c| {
            c.query_row("SELECT value FROM settings WHERE key=?1", [key], |r| {
                r.get::<_, String>(0)
            })
        })
        .ok()
    }

    /// Store one setting.
    pub fn set_setting(&self, key: &str, value: &str) -> Result<(), String> {
        self.with(|c| {
            c.execute(
                "INSERT INTO settings(key, value) VALUES(?1, ?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                [key, value],
            )
            .map(|_| ())
        })
    }

    fn with<T>(&self, f: impl FnOnce(&Connection) -> rusqlite::Result<T>) -> Result<T, String> {
        let c = self.conn.lock().map_err(|e| e.to_string())?;
        f(&c).map_err(|e| e.to_string())
    }

    /// Insert many samples at one timestamp in one transaction.
    pub fn insert_samples(&self, ts: u64, rows: &[(String, f64)]) -> Result<(), String> {
        let mut c = self.conn.lock().map_err(|e| e.to_string())?;
        let tx = c.transaction().map_err(|e| e.to_string())?;
        {
            let mut st = tx
                .prepare_cached("INSERT INTO samples(ts, key, value) VALUES (?1, ?2, ?3)")
                .map_err(|e| e.to_string())?;
            for (k, v) in rows {
                if v.is_finite() {
                    st.execute(params![ts as i64, k, v])
                        .map_err(|e| e.to_string())?;
                }
            }
        }
        tx.commit().map_err(|e| e.to_string())
    }

    /// Aggregate complete hours into `hourly`, then drop old raw and hourly rows.
    pub fn rollup(&self, now: u64, raw_hours: u64, hourly_days: u64) -> Result<(u64, u64), String> {
        let current_hour = now / HOUR_MS * HOUR_MS;
        // Raw rows are only deleted in whole hours, so every hour that still has
        // raw rows is complete and can be (re)aggregated safely.
        let raw_cutoff = now.saturating_sub(raw_hours * HOUR_MS) / HOUR_MS * HOUR_MS;
        let hourly_cutoff = now.saturating_sub(hourly_days * 24 * HOUR_MS);
        self.with(|c| {
            c.execute(
                "INSERT OR REPLACE INTO hourly(ts, key, avg, min, max, n)
                 SELECT (ts / ?1) * ?1 AS h, key, AVG(value), MIN(value), MAX(value), COUNT(*)
                 FROM samples WHERE ts < ?2 GROUP BY key, h",
                params![HOUR_MS as i64, current_hour as i64],
            )?;
            let raw = c.execute(
                "DELETE FROM samples WHERE ts < ?1",
                params![raw_cutoff as i64],
            )?;
            let old = c.execute(
                "DELETE FROM hourly WHERE ts < ?1",
                params![hourly_cutoff as i64],
            )?;
            c.execute(
                "DELETE FROM events WHERE ts < ?1",
                params![hourly_cutoff as i64],
            )?;
            Ok((raw as u64, old as u64))
        })
    }

    /// History for one key between `from` and `to`, at most ~`max_points` points.
    pub fn history(
        &self,
        key: &str,
        from: u64,
        to: u64,
        max_points: u64,
    ) -> Result<Vec<Point>, String> {
        let width = ((to.saturating_sub(from)) / max_points.max(1)).max(1);
        self.with(|c| {
            let mut out = Vec::new();
            let mut st = c.prepare_cached(
                "SELECT (ts / ?1) * ?1 AS b, AVG(avg), MIN(min), MAX(max) FROM (
                    SELECT ts, avg, min, max FROM hourly WHERE key = ?2 AND ts >= ?3 AND ts <= ?4
                      AND ts < (SELECT COALESCE(MIN(ts), ?4 + 1) FROM samples WHERE key = ?2)
                    UNION ALL
                    SELECT ts, value, value, value FROM samples WHERE key = ?2 AND ts >= ?3 AND ts <= ?4
                 ) GROUP BY b ORDER BY b",
            )?;
            let rows = st.query_map(params![width as i64, key, from as i64, to as i64], |r| {
                Ok(Point { ts: r.get::<_, i64>(0)? as u64, avg: r.get(1)?, min: r.get(2)?, max: r.get(3)? })
            })?;
            for r in rows {
                out.push(r?);
            }
            Ok(out)
        })
    }

    /// Time of the oldest stored reading (raw or hourly), if any.
    pub fn oldest_reading(&self) -> Option<u64> {
        self.with(|c| {
            c.query_row(
                "SELECT MIN(ts) FROM (SELECT MIN(ts) AS ts FROM samples UNION ALL SELECT MIN(ts) FROM hourly)",
                [],
                |r| r.get::<_, Option<i64>>(0),
            )
        })
        .ok()
        .flatten()
        .map(|v| v.max(0) as u64)
    }

    /// Ids of the alerts that are open (raised and not yet resolved).
    pub fn open_alerts(&self) -> Vec<String> {
        self.with(|c| {
            let mut st = c.prepare("SELECT id FROM alerts_seen")?;
            let rows = st.query_map([], |r| r.get(0))?;
            rows.collect::<rusqlite::Result<Vec<String>>>()
        })
        .unwrap_or_default()
    }

    /// Distinct metric keys that have data.
    pub fn keys(&self) -> Result<Vec<String>, String> {
        self.with(|c| {
            let mut st =
                c.prepare("SELECT key FROM samples UNION SELECT key FROM hourly ORDER BY 1")?;
            let rows = st.query_map([], |r| r.get(0))?;
            rows.collect()
        })
    }

    /// Append to the activity log: the message key and values, plus its text
    /// in the current language (for readers that do not know the key).
    pub fn event_msg(&self, level: &str, kind: &str, msg: &Msg) {
        let (title, detail) = crate::events::render(msg.key, &msg.args)
            .unwrap_or_else(|| (msg.key.into(), String::new()));
        let _ = self.with(|c| {
            c.execute(
                "INSERT INTO events(ts, level, kind, title, detail, msg_key, msg_args) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![now_ms() as i64, level, kind, title, detail, msg.key, msg.args.to_string()],
            )
        });
    }

    /// Most recent events first. Keyed rows are rendered in the current
    /// language; older rows keep the text they were stored with.
    pub fn events(&self, limit: u32) -> Result<Vec<Value>, String> {
        self.events_page(&EventQuery {
            limit,
            ..EventQuery::default()
        })
        .map(|(rows, _)| rows)
    }

    /// One page of the activity log, newest first, plus the number of rows
    /// that match the filter (for "1–50 of 312").
    pub fn events_page(&self, q: &EventQuery) -> Result<(Vec<Value>, u64), String> {
        let from = q.from.map(|v| v as i64).unwrap_or(i64::MIN);
        let to = q.to.map(|v| v as i64).unwrap_or(i64::MAX);
        let kind = q.kind.as_deref().unwrap_or("");
        // Fixed SQL fragments (no user input), chosen by two flags.
        let mut scope = String::new();
        if q.activity {
            scope.push_str(
                " AND kind <> 'system' AND NOT (kind = 'alert' AND (level IN ('healthy', 'sehat') OR COALESCE(msg_key, '') = 'alert.resolved' OR title LIKE 'Resolved%' OR title LIKE 'Teratasi%'))",
            );
        }
        if q.important {
            scope.push_str(" AND level IN ('critical', 'watch', 'kritis', 'pantau')");
        }
        self.with(|c| {
            let total: i64 = c.query_row(
                &format!("SELECT COUNT(*) FROM events WHERE ts >= ?1 AND ts <= ?2 AND (?3 = '' OR kind = ?3){scope}"),
                params![from, to, kind],
                |r| r.get(0),
            )?;
            let mut st = c.prepare_cached(&format!(
                "SELECT id, ts, level, kind, title, detail, msg_key, msg_args FROM events
                 WHERE ts >= ?1 AND ts <= ?2 AND (?3 = '' OR kind = ?3){scope}
                 ORDER BY ts DESC, id DESC LIMIT ?4 OFFSET ?5"
            ))?;
            let rows = st.query_map(params![from, to, kind, q.limit, q.offset], |r| {
                let key: Option<String> = r.get(6)?;
                let args: Value = r
                    .get::<_, Option<String>>(7)?
                    .and_then(|a| serde_json::from_str(&a).ok())
                    .unwrap_or(Value::Null);
                let mut title: String = r.get(4)?;
                let mut detail: Option<String> = r.get(5)?;
                let mut key = key;
                let mut args = args;
                // Rows from before message keys: read the known old texts again.
                if key.is_none() {
                    match crate::events::legacy(&title, detail.as_deref().unwrap_or("")) {
                        Some(crate::events::Legacy::Keyed(m)) => {
                            key = Some(m.key.to_string());
                            args = m.args;
                        }
                        Some(crate::events::Legacy::Text(t, d)) => {
                            title = t;
                            detail = Some(d);
                        }
                        None => {}
                    }
                }
                if let Some((t, d)) = key.as_deref().and_then(|k| crate::events::render(k, &args)) {
                    title = t;
                    detail = Some(d);
                }
                let mut level: String = r.get(2)?;
                let mut technical = key.as_deref().and_then(|k| crate::events::technical(k, &args));
                let mut error = key.as_deref().and_then(|k| crate::events::failure(k, &args));
                // Rows that still hold raw tool text (older rows, unknown keys):
                // plain words in the detail, the raw text under Technical.
                if technical.is_none() {
                    if let Some(d) = detail.as_deref().filter(|d| crate::errors::looks_raw(d)) {
                        let e = crate::errors::explain(d);
                        technical = Some(e.raw.clone());
                        detail = Some(e.text());
                        error = Some(e);
                    }
                }
                // A failure is shown at the level of its kind (a missing optional
                // tool or a helper that recovers is info, not a warning), so
                // older rows agree with the card and the schedule. A failed fix
                // keeps its own level unless the cause is harmless.
                if let Some(e) = &error {
                    let fix = key.as_deref().is_some_and(|k| k.starts_with("action."));
                    if !fix || e.level == "info" {
                        level = e.level.to_string();
                    }
                }
                // A resolved alert is healthy, whatever an old row stored.
                let kind: String = r.get(3)?;
                let resolved_text = kind == "alert" && (title.starts_with("Resolved") || title.starts_with("Teratasi"));
                if key.as_deref() == Some("alert.resolved") || resolved_text {
                    level = "healthy".into();
                }
                // A finished scan or fix is "done" (healthy), not a teal finding.
                let done = matches!(key.as_deref(), Some("job.done" | "action.done"))
                    || (key.as_deref() == Some("action.script_done") && args["ok"] == true)
                    || (key.is_none() && kind != "alert" && (title.starts_with("Done:") || title.starts_with("Selesai:")));
                if done && level == "info" {
                    level = "healthy".into();
                }
                Ok(json!({"id": r.get::<_, i64>(0)?, "ts": r.get::<_, i64>(1)?, "level": level,
                    "kind": kind, "title": title, "detail": detail,
                    "technical": technical, "error_code": error.as_ref().map(|e| e.code),
                    "key": key, "ref": args.get("id").cloned().unwrap_or(Value::Null),
                    "job": args.get("job").cloned().unwrap_or(Value::Null)}))
            })?;
            Ok((rows.collect::<rusqlite::Result<Vec<_>>>()?, total.max(0) as u64))
        })
    }

    /// When each alert was last resolved (alert id → unix ms), from the log.
    pub fn resolved_times(&self) -> std::collections::HashMap<String, u64> {
        self.with(|c| {
            let mut st = c.prepare_cached(
                "SELECT ts, msg_args FROM events WHERE msg_key = 'alert.resolved' ORDER BY ts DESC LIMIT 1000",
            )?;
            let rows = st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Option<String>>(1)?)))?;
            let mut out = std::collections::HashMap::new();
            for row in rows {
                let (ts, args) = row?;
                let id = args
                    .and_then(|a| serde_json::from_str::<Value>(&a).ok())
                    .and_then(|v| v["id"].as_str().map(String::from));
                if let Some(id) = id {
                    out.entry(id).or_insert(ts.max(0) as u64);
                }
            }
            Ok(out)
        })
        .unwrap_or_default()
    }

    /// Store the latest result of a scan kind.
    pub fn put_scan(&self, kind: &str, data: &Value) -> Result<(), String> {
        self.with(|c| {
            c.execute(
                "INSERT OR REPLACE INTO scans(kind, ts, data) VALUES (?1, ?2, ?3)",
                params![kind, now_ms() as i64, data.to_string()],
            )
            .map(|_| ())
        })
    }

    /// Latest result of a scan kind with its timestamp.
    pub fn get_scan(&self, kind: &str) -> Option<(u64, Value)> {
        self.with(|c| {
            c.query_row(
                "SELECT ts, data FROM scans WHERE kind = ?1",
                params![kind],
                |r| Ok((r.get::<_, i64>(0)? as u64, r.get::<_, String>(1)?)),
            )
            .optional()
        })
        .ok()
        .flatten()
        .and_then(|(ts, d)| serde_json::from_str(&d).ok().map(|v| (ts, v)))
    }

    /// Record a maintenance task run.
    pub fn mark_task(&self, task: &str, status: &str, duration_ms: u64, message: &str) {
        let _ = self.with(|c| {
            c.execute(
                "INSERT OR REPLACE INTO maintenance(task, last_run, status, duration_ms, message) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![task, now_ms() as i64, status, duration_ms as i64, message],
            )
        });
    }

    /// Last run of a maintenance task.
    pub fn task(&self, task: &str) -> Option<(u64, String, u64, String)> {
        self.with(|c| {
            c.query_row(
                "SELECT last_run, status, duration_ms, message FROM maintenance WHERE task = ?1",
                params![task],
                |r| {
                    Ok((
                        r.get::<_, i64>(0)? as u64,
                        r.get(1)?,
                        r.get::<_, i64>(2)? as u64,
                        r.get(3)?,
                    ))
                },
            )
            .optional()
        })
        .ok()
        .flatten()
    }

    /// Track alert transitions; returns (new ids, resolved ids).
    ///
    /// `hold_ms(id)` is the hysteresis window of an alert: an open alert that is
    /// no longer raised resolves only once it has been clear (not raised) for
    /// that long, and coming back inside the window is not a new alert.
    pub fn sync_alerts(
        &self,
        current: &[(String, String)],
        hold_ms: impl Fn(&str) -> u64,
    ) -> Result<AlertDiff, String> {
        self.sync_alerts_at(now_ms(), current, hold_ms)
    }

    /// `sync_alerts` at a given time (tests).
    pub fn sync_alerts_at(
        &self,
        now: u64,
        current: &[(String, String)],
        hold_ms: impl Fn(&str) -> u64,
    ) -> Result<AlertDiff, String> {
        let now = now as i64;
        self.with(|c| {
            let mut seen: Vec<(String, String, i64)> = {
                let mut st = c.prepare("SELECT id, level, COALESCE(last_ts, 0) FROM alerts_seen")?;
                let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
                rows.collect::<rusqlite::Result<_>>()?
            };
            let mut new = Vec::new();
            for (id, level) in current {
                let known = seen.iter().position(|(s, _, _)| s == id);
                match known {
                    Some(i) => {
                        seen.remove(i);
                        c.execute("UPDATE alerts_seen SET last_ts = ?2, level = ?3 WHERE id = ?1", params![id, now, level])?;
                    }
                    None => {
                        new.push(id.clone());
                        c.execute("INSERT INTO alerts_seen(id, level, first_ts, last_ts) VALUES (?1, ?2, ?3, ?3)", params![id, level, now])?;
                    }
                }
            }
            // Not raised now: resolved, unless still inside its hold window.
            let mut gone = Vec::new();
            for (id, level, last) in seen {
                if now - last < hold_ms(&id) as i64 {
                    continue;
                }
                c.execute("DELETE FROM alerts_seen WHERE id = ?1", params![id])?;
                gone.push((id, level));
            }
            Ok((new, gone))
        })
    }

    /// Create an action run in `pending` state, unless a run of the same
    /// action is still pending, running or waiting on Windows. The check and
    /// the insert happen under one lock, so two clicks cannot both queue.
    pub fn create_run(
        &self,
        action_id: &str,
        title: &str,
        execute_at: u64,
        command: &str,
        est: Option<u64>,
    ) -> Result<Queued, String> {
        self.with(|c| {
            let active: Option<i64> = c
                .query_row(
                    "SELECT id FROM runs WHERE action_id = ?1 AND status IN ('pending', 'running', 'external') ORDER BY id DESC LIMIT 1",
                    params![action_id],
                    |r| r.get(0),
                )
                .optional()?;
            if let Some(id) = active {
                return Ok(Queued::Busy(id));
            }
            c.execute(
                "INSERT INTO runs(action_id, title, created_ts, execute_at, status, command, est_bytes) VALUES (?1, ?2, ?3, ?4, 'pending', ?5, ?6)",
                params![action_id, title, now_ms() as i64, execute_at as i64, command, est.map(|v| v as i64)],
            )?;
            Ok(Queued::New(c.last_insert_rowid()))
        })
    }

    /// Update a run's status (and optionally result/backup).
    pub fn update_run(
        &self,
        id: i64,
        status: &str,
        result: Option<&str>,
        backup: Option<&str>,
    ) -> Result<(), String> {
        let finished =
            matches!(status, "done" | "failed" | "cancelled" | "reverted").then(|| now_ms() as i64);
        self.with(|c| {
            c.execute(
                "UPDATE runs SET status = ?2, result = COALESCE(?3, result), backup = COALESCE(?4, backup), finished_ts = COALESCE(?5, finished_ts) WHERE id = ?1",
                params![id, status, result, backup, finished],
            )
            .map(|_| ())
        })
    }

    /// Runs, newest first.
    pub fn runs(&self, limit: u32) -> Result<Vec<Value>, String> {
        self.with(|c| {
            let mut st = c.prepare_cached(
                "SELECT id, action_id, title, created_ts, execute_at, status, command, result, finished_ts, backup, est_bytes FROM runs ORDER BY id DESC LIMIT ?1",
            )?;
            let rows = st.query_map(params![limit], |r| {
                Ok(json!({
                    "id": r.get::<_, i64>(0)?, "action_id": r.get::<_, String>(1)?, "title": r.get::<_, String>(2)?,
                    "created_ts": r.get::<_, i64>(3)?, "execute_at": r.get::<_, i64>(4)?, "status": r.get::<_, String>(5)?,
                    "command": r.get::<_, Option<String>>(6)?, "result": r.get::<_, Option<String>>(7)?,
                    "finished_ts": r.get::<_, Option<i64>>(8)?, "has_backup": r.get::<_, Option<String>>(9)?.is_some(),
                    "est_bytes": r.get::<_, Option<i64>>(10)?,
                }))
            })?;
            rows.collect()
        })
    }

    /// One run with its backup path.
    pub fn run(&self, id: i64) -> Option<(String, String, Option<String>)> {
        self.with(|c| {
            c.query_row(
                "SELECT action_id, status, backup FROM runs WHERE id = ?1",
                params![id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()
        })
        .ok()
        .flatten()
    }

    /// Runs due now, or waiting on an external (Windows) script.
    pub fn due_runs(&self, now: u64) -> Vec<(i64, String, String)> {
        self.with(|c| {
            let mut st = c.prepare("SELECT id, action_id, status FROM runs WHERE (status = 'pending' AND execute_at <= ?1) OR status = 'external'")?;
            let rows = st.query_map(params![now as i64], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
            rows.collect()
        })
        .unwrap_or_default()
    }

    /// Mark runs left in `running` by an earlier process as failed with
    /// `result`; returns their ids and titles. Called once when `serve`
    /// starts, before the executor, so no run of this process is touched.
    pub fn fail_interrupted(&self, result: &str) -> Vec<(i64, String)> {
        self.with(|c| {
            let rows: Vec<(i64, String)> = {
                let mut st = c.prepare("SELECT id, title FROM runs WHERE status = 'running'")?;
                let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
                rows.collect::<rusqlite::Result<_>>()?
            };
            c.execute(
                "UPDATE runs SET status = 'failed', result = ?1, finished_ts = ?2 WHERE status = 'running'",
                params![result, now_ms() as i64],
            )?;
            Ok(rows)
        })
        .unwrap_or_default()
    }

    /// Mark runs still waiting on a Windows script that started before
    /// `started_before` as failed with `result`; returns their ids and titles.
    pub fn expire_external(&self, started_before: u64, result: &str) -> Vec<(i64, String)> {
        self.with(|c| {
            let rows: Vec<(i64, String)> = {
                let mut st = c.prepare(
                    "SELECT id, title FROM runs WHERE status = 'external' AND execute_at < ?1",
                )?;
                let rows = st.query_map(params![started_before as i64], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })?;
                rows.collect::<rusqlite::Result<_>>()?
            };
            for (id, _) in &rows {
                c.execute(
                    "UPDATE runs SET status = 'failed', result = ?2, finished_ts = ?3 WHERE id = ?1 AND status = 'external'",
                    params![id, result, now_ms() as i64],
                )?;
            }
            Ok(rows)
        })
        .unwrap_or_default()
    }

    /// Ids of the latest failed runs of one action, newest first.
    pub fn failed_runs_of(&self, action_id: &str, limit: u32) -> Vec<i64> {
        self.with(|c| {
            let mut st = c.prepare_cached(
                "SELECT id FROM runs WHERE action_id = ?1 AND status = 'failed' ORDER BY id DESC LIMIT ?2",
            )?;
            let rows = st.query_map(params![action_id, limit], |r| r.get(0))?;
            rows.collect()
        })
        .unwrap_or_default()
    }

    /// Mark one pending run as cancelled (the Undo button). Returns true if it was pending.
    pub fn cancel_pending(&self, id: i64) -> bool {
        self.with(|c| c.execute("UPDATE runs SET status = 'cancelled', finished_ts = ?2 WHERE id = ?1 AND status = 'pending'", params![id, now_ms() as i64]))
            .map(|n| n == 1)
            .unwrap_or(false)
    }
}

/// Schema/data upgrades, tracked with `PRAGMA user_version`.
fn migrate(c: &Connection) -> rusqlite::Result<()> {
    let v: i64 = c.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if v < 1 {
        // 0.1 (single-platform) → 0.2: host-neutral history keys and English level ids.
        c.execute_batch(
            "BEGIN;
             UPDATE samples SET key = 'host.' || substr(key, 5) WHERE key LIKE 'win.%';
             UPDATE hourly SET key = 'host.' || substr(key, 5) WHERE key LIKE 'win.%'
                 AND NOT EXISTS (SELECT 1 FROM hourly h2 WHERE h2.key = 'host.' || substr(hourly.key, 5) AND h2.ts = hourly.ts);
             INSERT INTO samples(ts, key, value) SELECT ts, 'sys.free', value FROM samples WHERE key = 'vol.C.free';
             INSERT INTO samples(ts, key, value) SELECT ts, 'sys.used', value FROM samples WHERE key = 'vol.C.used';
             INSERT OR IGNORE INTO hourly(ts, key, avg, min, max, n) SELECT ts, 'sys.free', avg, min, max, n FROM hourly WHERE key = 'vol.C.free';
             INSERT OR IGNORE INTO hourly(ts, key, avg, min, max, n) SELECT ts, 'sys.used', avg, min, max, n FROM hourly WHERE key = 'vol.C.used';
             UPDATE events SET level = 'critical' WHERE level = 'kritis';
             UPDATE events SET level = 'watch' WHERE level = 'pantau';
             UPDATE alerts_seen SET level = 'critical' WHERE level = 'kritis';
             UPDATE alerts_seen SET level = 'watch' WHERE level = 'pantau';
             UPDATE scans SET kind = 'unix' WHERE kind = 'wsl';
             PRAGMA user_version = 1;
             COMMIT;",
        )?;
    }
    if v < 2 {
        // 0.2 → 0.3: events keep a message key and values, translated when read.
        c.execute_batch(
            "BEGIN;
             ALTER TABLE events ADD COLUMN msg_key TEXT;
             ALTER TABLE events ADD COLUMN msg_args TEXT;
             PRAGMA user_version = 2;
             COMMIT;",
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn samples_history_and_rollup() {
        let db = Db::memory();
        let base = 100 * HOUR_MS;
        for i in 0..120u64 {
            db.insert_samples(base + i * 60_000, &[("k".into(), i as f64)])
                .unwrap();
        }
        let h = db.history("k", base, base + 2 * HOUR_MS, 4).unwrap();
        assert!(!h.is_empty() && h.len() <= 5);
        // roll up with "now" 30h later: everything becomes hourly, raw is gone
        db.rollup(base + 30 * HOUR_MS, 24, 90).unwrap();
        let h2 = db.history("k", base, base + 2 * HOUR_MS, 10).unwrap();
        assert_eq!(h2.len(), 2, "two complete hours survive as hourly rows");
        let raw: i64 = db
            .with(|c| c.query_row("SELECT COUNT(*) FROM samples", [], |r| r.get(0)))
            .unwrap();
        assert_eq!(raw, 0);
    }

    #[test]
    fn rollup_keeps_hourly_for_recent_hours() {
        let db = Db::memory();
        let now = 1000 * HOUR_MS + 10;
        for i in 0..60u64 {
            db.insert_samples(now - 3 * HOUR_MS + i * 60_000, &[("k".into(), 2.0)])
                .unwrap();
        }
        db.rollup(now, 24, 90).unwrap();
        let n: i64 = db
            .with(|c| c.query_row("SELECT COUNT(*) FROM hourly", [], |r| r.get(0)))
            .unwrap();
        assert!(n >= 1);
        let h = db.history("k", now - 4 * HOUR_MS, now, 100).unwrap();
        assert!(h.iter().all(|p| (p.avg - 2.0).abs() < 1e-9));
    }

    #[test]
    fn alert_transitions() {
        let db = Db::memory();
        let (new, gone) = db
            .sync_alerts(&[("a".into(), "critical".into())], |_| 0)
            .unwrap();
        assert_eq!(new, vec!["a".to_string()]);
        assert!(gone.is_empty());
        let (new, gone) = db.sync_alerts(&[], |_| 0).unwrap();
        assert!(new.is_empty());
        assert_eq!(gone.len(), 1);
    }

    #[test]
    fn held_alert_resolves_only_after_the_window_and_does_not_flap() {
        let db = Db::memory();
        let hold = |id: &str| if id == "cpu-temp" { 600_000 } else { 0 };
        let raised = [("cpu-temp".to_string(), "watch".to_string())];
        let t0 = 10_000_000u64;
        let (new, _) = db.sync_alerts_at(t0, &raised, hold).unwrap();
        assert_eq!(new, vec!["cpu-temp".to_string()]);
        // Clear for 3 minutes, then raised again: no resolve, no second "raised".
        let (_, gone) = db.sync_alerts_at(t0 + 180_000, &[], hold).unwrap();
        assert!(gone.is_empty(), "still inside the 10 min window");
        let (new, gone) = db.sync_alerts_at(t0 + 200_000, &raised, hold).unwrap();
        assert!(
            new.is_empty() && gone.is_empty(),
            "came back: same open alert"
        );
        assert_eq!(db.open_alerts(), vec!["cpu-temp".to_string()]);
        // Clear for 9 min 59 s: still open; at 10 min: resolved once.
        let (_, gone) = db
            .sync_alerts_at(t0 + 200_000 + 599_000, &[], hold)
            .unwrap();
        assert!(gone.is_empty());
        let (_, gone) = db
            .sync_alerts_at(t0 + 200_000 + 600_000, &[], hold)
            .unwrap();
        assert_eq!(gone, vec![("cpu-temp".to_string(), "watch".to_string())]);
        assert!(db.open_alerts().is_empty());
        // Alerts without a hold window resolve at once.
        db.sync_alerts_at(t0, &[("disk-free-C".into(), "watch".into())], hold)
            .unwrap();
        let (_, gone) = db.sync_alerts_at(t0 + 1, &[], hold).unwrap();
        assert_eq!(gone.len(), 1);
    }

    #[test]
    fn oldest_reading_spans_raw_and_hourly_rows() {
        let db = Db::memory();
        assert_eq!(db.oldest_reading(), None);
        db.insert_samples(5_000, &[("sys.free".into(), 1.0)])
            .unwrap();
        assert_eq!(db.oldest_reading(), Some(5_000));
        db.with(|c| c.execute("INSERT INTO hourly(ts, key, avg, min, max, n) VALUES (1000, 'sys.free', 1, 1, 1, 1)", []))
            .unwrap();
        assert_eq!(db.oldest_reading(), Some(1_000));
    }

    #[test]
    fn keyed_events_follow_the_language_and_old_rows_stay() {
        let db = Db::memory();
        db.with(|c| {
            c.execute(
                "INSERT INTO events(ts, level, kind, title, detail) VALUES (1, 'info', 'scan', 'Done: custom job', 'ok')",
                [],
            )
        })
        .unwrap();
        crate::i18n::set("en");
        db.event_msg(
            "info",
            "scan",
            &crate::events::job_done(
                "scan_windows",
                crate::platform::Mode::Wsl,
                json!({"files": 1200, "ms": 2000}),
            ),
        );
        let e = db.events(10).unwrap();
        assert_eq!(e[0]["title"], "Done: Windows folder scan");
        assert_eq!(e[0]["key"], "job.done");
        assert_eq!(e[1]["title"], "Done: custom job");
        crate::i18n::set("id");
        let e = db.events(10).unwrap();
        assert_eq!(e[0]["title"], "Selesai: pemindaian folder Windows");
        assert_eq!(e[0]["detail"], "1.200 file dalam 2 dtk");
        assert_eq!(
            e[1]["title"], "Done: custom job",
            "unknown old rows keep their text"
        );
        crate::i18n::set("en");
    }

    #[test]
    fn events_page_filters_by_time_and_kind() {
        let db = Db::memory();
        db.with(|c| {
            for i in 0..120i64 {
                let kind = if i % 3 == 0 { "alert" } else { "scan" };
                c.execute(
                    "INSERT INTO events(ts, level, kind, title) VALUES (?1, 'info', ?2, ?3)",
                    params![1_000 + i * 10, kind, format!("e{i}")],
                )?;
            }
            Ok(())
        })
        .unwrap();
        // Whole log: newest first, total counts every row.
        let (rows, total) = db.events_page(&EventQuery::default()).unwrap();
        assert_eq!(total, 120);
        assert_eq!(rows.len(), 50);
        assert_eq!(rows[0]["title"], "e119");
        // Second page continues where the first stopped.
        let (rows, _) = db
            .events_page(&EventQuery {
                offset: 50,
                ..EventQuery::default()
            })
            .unwrap();
        assert_eq!(rows[0]["title"], "e69");
        // Time range is inclusive on both ends, combined with the kind.
        let q = EventQuery {
            from: Some(1_000),
            to: Some(1_290),
            kind: Some("alert".into()),
            offset: 0,
            limit: 100,
            ..EventQuery::default()
        };
        let (rows, total) = db.events_page(&q).unwrap();
        assert_eq!(total, 10, "alerts among e0..e29");
        assert!(rows.iter().all(|r| r["kind"] == "alert"));
        assert_eq!(rows.last().unwrap()["title"], "e0");
        // Past the end: no rows, same total.
        let (rows, total) = db.events_page(&EventQuery { offset: 500, ..q }).unwrap();
        assert!(rows.is_empty());
        assert_eq!(total, 10);
        // The plain call keeps its old behaviour.
        assert_eq!(db.events(3).unwrap().len(), 3);
    }

    #[test]
    fn recent_activity_leaves_system_and_resolved_rows_to_the_log() {
        let db = Db::memory();
        db.with(|c| {
            for (i, (level, kind)) in [
                ("info", "system"),
                ("watch", "alert"),
                ("healthy", "alert"),
                ("healthy", "action"),
                ("critical", "alert"),
                ("info", "scan"),
            ]
            .iter()
            .enumerate()
            {
                c.execute(
                    "INSERT INTO events(ts, level, kind, title) VALUES (?1, ?2, ?3, ?4)",
                    params![1_000 + i as i64, level, kind, format!("e{i}")],
                )?;
            }
            // Old "Resolved" rows stored as info stay in the Log too.
            c.execute(
                "INSERT INTO events(ts, level, kind, title, detail) VALUES (900, 'info', 'alert', 'Resolved: mem-low', 'Was a warning.')",
                [],
            )?;
            Ok(())
        })
        .unwrap();
        let titles = |q: EventQuery| -> Vec<String> {
            db.events_page(&q)
                .unwrap()
                .0
                .iter()
                .map(|r| r["title"].as_str().unwrap().to_string())
                .collect()
        };
        // Recent activity: no system row, no resolved alert; a finished fix stays.
        assert_eq!(
            titles(EventQuery {
                activity: true,
                ..EventQuery::default()
            }),
            ["e5", "e4", "e3", "e1"]
        );
        // Notifications: warning and critical only.
        assert_eq!(
            titles(EventQuery {
                important: true,
                ..EventQuery::default()
            }),
            ["e4", "e1"]
        );
        let (all, n) = db.events_page(&EventQuery::default()).unwrap();
        assert_eq!(n, 7, "the Log keeps every row");
        // The old resolved row reads as a healthy "Resolved" row there.
        let old = all.iter().find(|r| r["ts"] == 900).unwrap();
        assert_eq!(old["level"], "healthy");
    }

    #[test]
    fn legacy_rows_are_read_in_the_current_language() {
        let db = Db::memory();
        db.with(|c| {
            c.execute_batch(
                "INSERT INTO events(ts, level, kind, title, detail) VALUES
                 (1, 'watch', 'alert', 'Memory Windows tinggal 15%', 'Tersedia 4,6 GiB dari 31,5 GiB.'),
                 (2, 'info', 'alert', 'Teratasi', 'mem-low (pantau)'),
                 (3, 'info', 'alert', 'Resolved: temperature back to normal', 'Was on watch. (cpu-temp)'),
                 (4, 'watch', 'alert', 'Suhu 91 °C', 'Zona termal \\_TZ.THM0.'),
                 (5, 'info', 'system', 'Collector dimulai', 'pid 42 · wsl'),
                 (6, 'info', 'scan', 'Gagal: something odd', 'out of the disk.');",
            )
        })
        .unwrap();
        crate::i18n::set("en");
        let e = db.events(10).unwrap();
        let by_ts = |ts: i64| e.iter().find(|r| r["ts"] == ts).unwrap().clone();
        assert_eq!(by_ts(1)["title"], "Windows memory down to 15% free");
        assert_eq!(by_ts(1)["detail"], "4.6 GiB free of 31.5 GiB.");
        assert_eq!(
            by_ts(2)["title"],
            "Resolved: available memory back above its threshold"
        );
        assert_eq!(by_ts(2)["detail"], "Was a warning.");
        assert_eq!(
            by_ts(3)["detail"],
            "Was a warning.",
            "no alert id in the text"
        );
        assert_eq!(by_ts(4)["title"], "CPU area at 91 °C");
        assert_eq!(by_ts(4)["detail"], "Measured by the CPU area sensor.");
        assert_eq!(by_ts(5)["title"], "Kestrel started");
        assert_eq!(by_ts(5)["detail"], "Process 42, WSL mode.");
        assert_eq!(
            by_ts(6)["title"],
            "Gagal: something odd",
            "unknown rows stay as stored"
        );
        crate::i18n::set("id");
        let e = db.events(10).unwrap();
        let by_ts = |ts: i64| e.iter().find(|r| r["ts"] == ts).unwrap().clone();
        assert_eq!(by_ts(1)["detail"], "Bebas 4,6 GiB dari 31,5 GiB.");
        assert_eq!(by_ts(3)["title"], "Teratasi: suhu kembali normal");
        crate::i18n::set("en");
    }

    #[test]
    fn migration_adds_event_columns_once() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE events(id INTEGER PRIMARY KEY, ts INTEGER NOT NULL, level TEXT NOT NULL, kind TEXT NOT NULL, title TEXT NOT NULL, detail TEXT);
            CREATE TABLE samples(ts INTEGER, key TEXT, value REAL); CREATE TABLE hourly(ts INTEGER, key TEXT, avg REAL, min REAL, max REAL, n INTEGER, PRIMARY KEY(key, ts));
            CREATE TABLE alerts_seen(id TEXT PRIMARY KEY, level TEXT, first_ts INTEGER, last_ts INTEGER); CREATE TABLE scans(kind TEXT PRIMARY KEY, ts INTEGER, data TEXT);
            INSERT INTO events(ts, level, kind, title) VALUES (1, 'pantau', 'alert', 'old');").unwrap();
        let db = Db::init(conn).unwrap();
        let e = db.events(5).unwrap();
        assert_eq!(e[0]["title"], "old");
        assert_eq!(e[0]["level"], "watch");
        let v: i64 = db
            .with(|c| c.query_row("PRAGMA user_version", [], |r| r.get(0)))
            .unwrap();
        assert_eq!(v, 2);
    }

    fn queue(db: &Db, action: &str) -> Queued {
        db.create_run(action, "X", now_ms() + 5000, "cmd", None)
            .unwrap()
    }

    #[test]
    fn run_cancel_only_when_pending() {
        let db = Db::memory();
        let Queued::New(id) = queue(&db, "x") else {
            panic!("first run must queue");
        };
        assert!(db.cancel_pending(id));
        assert!(!db.cancel_pending(id));
    }

    #[test]
    fn startup_fails_only_runs_left_running() {
        let db = Db::memory();
        let ids: Vec<i64> = ["a", "b", "c", "d"]
            .iter()
            .map(|a| match queue(&db, a) {
                Queued::New(id) => id,
                Queued::Busy(_) => panic!("must queue"),
            })
            .collect();
        db.update_run(ids[0], "running", None, None).unwrap();
        db.update_run(ids[1], "external", None, None).unwrap();
        db.update_run(ids[2], "done", Some("ok"), None).unwrap();
        let hit = db.fail_interrupted("stopped");
        assert_eq!(hit, vec![(ids[0], "X".to_string())]);
        let status = |id| db.run(id).unwrap().1;
        assert_eq!(status(ids[0]), "failed");
        assert_eq!(status(ids[1]), "external", "Windows may still finish it");
        assert_eq!(status(ids[2]), "done");
        assert_eq!(
            status(ids[3]),
            "pending",
            "Cancel still works after a restart"
        );
        let runs = db.runs(10).unwrap();
        let row = runs.iter().find(|r| r["id"] == ids[0]).unwrap();
        assert_eq!(row["result"], "stopped");
        assert!(row["finished_ts"].as_i64().is_some());
        assert!(db.fail_interrupted("again").is_empty());
    }

    #[test]
    fn only_old_external_runs_expire() {
        let db = Db::memory();
        let id = |action: &str, at: u64, status: &str| {
            db.with(|c| {
                c.execute(
                    "INSERT INTO runs(action_id, title, created_ts, execute_at, status) VALUES (?1, 'X', ?2, ?2, ?3)",
                    params![action, at as i64, status],
                )?;
                Ok(c.last_insert_rowid())
            })
            .unwrap()
        };
        let old = id("a", 1_000, "external");
        let fresh = id("b", 9_000, "external");
        let old_done = id("c", 1_000, "done");
        let hit = db.expire_external(5_000, "late");
        assert_eq!(hit, vec![(old, "X".to_string())]);
        assert_eq!(db.run(old).unwrap().1, "failed");
        assert_eq!(db.run(fresh).unwrap().1, "external");
        assert_eq!(db.run(old_done).unwrap().1, "done");
        // Expired runs drop out of the polled set.
        let polled: Vec<i64> = db.due_runs(10_000).into_iter().map(|r| r.0).collect();
        assert_eq!(polled, vec![fresh]);
    }

    #[test]
    fn second_approve_of_an_active_run_is_refused() {
        let db = Db::memory();
        let Queued::New(id) = queue(&db, "compact-vhdx") else {
            panic!("first run must queue");
        };
        // Pending, running and external all block a second run.
        for status in ["pending", "running", "external"] {
            db.update_run(id, status, None, None).unwrap();
            assert_eq!(queue(&db, "compact-vhdx"), Queued::Busy(id), "{status}");
        }
        // Another action is independent.
        assert!(matches!(queue(&db, "docker-prune"), Queued::New(_)));
        // Once the run has finished, the same fix can be approved again.
        for status in ["done", "failed", "cancelled", "reverted"] {
            db.update_run(id, status, None, None).unwrap();
            let Queued::New(next) = queue(&db, "compact-vhdx") else {
                panic!("{status} must not block");
            };
            assert!(db.cancel_pending(next));
        }
    }
}
