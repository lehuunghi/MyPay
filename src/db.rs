use anyhow::{ensure, Result};
use rusqlite::{Connection, OptionalExtension};
use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

/// The SQLite file next to config.yml: received payments and the job queue.
pub struct Db {
    pub(crate) backup: Mutex<crate::backup::Status>,
    pub(crate) password_change: Mutex<()>,
    pub(crate) admin_verifier: std::sync::RwLock<Option<(String, Vec<u8>)>>,
    pub(crate) session_generation: String,
    pub(crate) connection: Mutex<Connection>,
    pub(crate) changes: tokio::sync::watch::Sender<()>,
}

impl Db {
    pub fn open(path: &Path) -> Result<Self> {
        crate::payment_config::open_private(path, std::fs::OpenOptions::new().append(true))?;
        Self::init(Connection::open(path)?)
    }

    pub fn in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(connection: Connection) -> Result<Self> {
        connection.busy_timeout(Duration::from_secs(5))?;
        // WAL is unsafe on some Docker bind mounts.
        connection.execute_batch("PRAGMA journal_mode=DELETE; PRAGMA synchronous=FULL;")?;
        let version: i64 = connection.query_row("PRAGMA user_version", [], |row| row.get(0))?;
        ensure!(version <= 1, "Unsupported mypay.db version: {version}");
        if version == 0 {
            connection.execute_batch(
                "BEGIN IMMEDIATE;
                 CREATE TABLE payments (
                    transaction_id TEXT PRIMARY KEY NOT NULL,
                    date INTEGER NOT NULL,
                    payment TEXT NOT NULL
                 );
                 CREATE INDEX payments_date ON payments(date);
                 CREATE TABLE jobs (
                    kind TEXT NOT NULL,
                    id TEXT NOT NULL,
                    target TEXT NOT NULL,
                    payment TEXT NOT NULL,
                    state TEXT NOT NULL DEFAULT 'waiting',
                    attempts INTEGER NOT NULL DEFAULT 0,
                    error TEXT,
                    updated INTEGER NOT NULL,
                    due INTEGER NOT NULL DEFAULT 0,
                    PRIMARY KEY(kind, id)
                 );
                 CREATE INDEX jobs_due ON jobs(kind, state, due);
                 CREATE INDEX jobs_updated ON jobs(updated);
                 PRAGMA user_version=1;
                 COMMIT;",
            )?;
        }
        // Older versions ignore them, so they need no new version number.
        connection.execute_batch(
            "CREATE TABLE IF NOT EXISTS checkout_orders(
                id TEXT PRIMARY KEY NOT NULL, code TEXT UNIQUE NOT NULL, request_key TEXT UNIQUE,
                expires INTEGER NOT NULL, settled TEXT UNIQUE, snapshot TEXT NOT NULL
             );
             CREATE INDEX IF NOT EXISTS checkout_active ON checkout_orders(settled, expires);
             CREATE TABLE IF NOT EXISTS site_orders(
                 order_id TEXT PRIMARY KEY NOT NULL, site TEXT NOT NULL, link TEXT UNIQUE NOT NULL
             );
             CREATE INDEX IF NOT EXISTS by_site ON site_orders(site,order_id);
             CREATE INDEX IF NOT EXISTS site_order_month ON checkout_orders(
                 json_extract(snapshot,'$.siteId'),strftime('%Y-%m',json_extract(snapshot,'$.createdAt'),'+7 hours')
             );
             CREATE TABLE IF NOT EXISTS recovery(singleton INTEGER PRIMARY KEY CHECK(singleton=1),generation TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS dashboard_password(
                singleton INTEGER PRIMARY KEY CHECK(singleton=1),
                salt TEXT NOT NULL, pbkdf2_sha256_600k BLOB NOT NULL
             );
             CREATE TABLE IF NOT EXISTS admin_factor(
                singleton INTEGER PRIMARY KEY CHECK(singleton=1),last_step INTEGER NOT NULL DEFAULT -1,
                failures INTEGER NOT NULL DEFAULT 0,retry_at INTEGER NOT NULL DEFAULT 0
             );
             INSERT OR IGNORE INTO admin_factor(singleton) VALUES(1);
             CREATE TABLE IF NOT EXISTS renewal_offers(
                site TEXT PRIMARY KEY,revision TEXT NOT NULL,price INTEGER NOT NULL,days INTEGER NOT NULL,target TEXT NOT NULL
             );
             CREATE TABLE IF NOT EXISTS renewal_orders(
                order_id TEXT PRIMARY KEY,site TEXT NOT NULL,revision TEXT NOT NULL,applied_until TEXT
             );
             CREATE INDEX IF NOT EXISTS renewal_site ON renewal_orders(site,revision);
             CREATE TABLE IF NOT EXISTS plan_reminders(
                site TEXT NOT NULL,until_day TEXT NOT NULL,sent_day TEXT NOT NULL,PRIMARY KEY(site,until_day,sent_day)
             );
             CREATE TABLE IF NOT EXISTS plan_templates(
                 id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL UNIQUE, monthly_limit INTEGER,
                 price INTEGER NOT NULL, days INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS site_plans(site TEXT PRIMARY KEY NOT NULL, plan TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS merchant_totp(
                 site TEXT PRIMARY KEY NOT NULL, secret TEXT NOT NULL, pending_until INTEGER NOT NULL,
                 last_step INTEGER NOT NULL DEFAULT -1, failures INTEGER NOT NULL DEFAULT 0,
                 retry_at INTEGER NOT NULL DEFAULT 0
             );
             CREATE TABLE IF NOT EXISTS merchant_access(
                 site TEXT PRIMARY KEY NOT NULL, credential TEXT UNIQUE NOT NULL,
                 session TEXT UNIQUE, expires INTEGER NOT NULL DEFAULT 0
             );
             CREATE TABLE IF NOT EXISTS site_activity(
                 id INTEGER PRIMARY KEY, site TEXT NOT NULL, actor TEXT NOT NULL, action TEXT NOT NULL,
                 at INTEGER NOT NULL
             );
             CREATE INDEX IF NOT EXISTS activity_site ON site_activity(site, id);
             CREATE TABLE IF NOT EXISTS payment_reviews(
                id INTEGER PRIMARY KEY, order_id TEXT NOT NULL, transfer TEXT NOT NULL,
                reason TEXT NOT NULL, payment TEXT NOT NULL, opened INTEGER NOT NULL,
                decision TEXT, actor TEXT, note TEXT, decided INTEGER,
                UNIQUE(order_id, transfer)
             );
             CREATE INDEX IF NOT EXISTS review_queue ON payment_reviews(decision,id);
             CREATE INDEX IF NOT EXISTS review_transfer ON payment_reviews(transfer);
             CREATE TABLE IF NOT EXISTS payment_claims(
                transaction_id TEXT PRIMARY KEY NOT NULL, code TEXT NOT NULL
             );
             CREATE TRIGGER IF NOT EXISTS forget_payment_claim AFTER DELETE ON payments
             BEGIN
                 DELETE FROM payment_claims WHERE transaction_id=OLD.transaction_id;
             END;
             CREATE TABLE IF NOT EXISTS ended_sessions(expires_at INTEGER PRIMARY KEY);
             CREATE TABLE IF NOT EXISTS refused_logins(
                name TEXT PRIMARY KEY NOT NULL, details TEXT NOT NULL, reason TEXT NOT NULL
             );",
        )?;
        let session_generation = connection
            .query_row("SELECT generation FROM recovery WHERE singleton=1", [], |r| {
                r.get(0)
            })
            .optional()?
            .unwrap_or_default();
        let verifier = connection
            .query_row(
                "SELECT salt,pbkdf2_sha256_600k FROM dashboard_password WHERE singleton=1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        Ok(Self {
            password_change: Mutex::default(),
            admin_verifier: std::sync::RwLock::new(verifier),
            session_generation,
            backup: Mutex::default(),
            connection: Mutex::new(connection),
            changes: tokio::sync::watch::channel(()).0,
        })
    }

    /// Assign a canonical payment id once. Repeating the same check is idempotent.
    pub(crate) fn claim(&self, id: &str, code: &str) -> Result<bool> {
        let conn = self.connection.lock().unwrap();
        Ok(conn.execute(
            "INSERT INTO payment_claims(transaction_id, code)
             SELECT transaction_id, ?2 FROM payments WHERE transaction_id=?1
             ON CONFLICT(transaction_id) DO UPDATE SET code=excluded.code
             WHERE payment_claims.code=excluded.code",
            [id, code],
        )? == 1)
    }

    /// Remembers a dashboard session that was signed out before it expires, in case someone
    /// has copied its cookie.
    pub fn end_session(&self, expires_at: i64) -> Result<()> {
        let conn = self.connection.lock().unwrap();
        let now = chrono::Utc::now().timestamp_millis();
        conn.execute("DELETE FROM ended_sessions WHERE expires_at < ?", [now])?;
        conn.execute("INSERT OR IGNORE INTO ended_sessions VALUES(?)", [expires_at])?;
        Ok(())
    }

    pub fn has_ended(&self, expires_at: i64) -> Result<bool> {
        let conn = self.connection.lock().unwrap();
        let mut query = conn.prepare_cached("SELECT 1 FROM ended_sessions WHERE expires_at = ?")?;
        Ok(query.exists([expires_at])?)
    }

    /// Remembers why a bank refused its login details, or forgets it.
    pub fn set_refusal(&self, name: &str, refusal: Option<(&str, &str)>) -> Result<()> {
        let conn = self.connection.lock().unwrap();
        match refusal {
            Some((details, reason)) => conn.execute(
                "INSERT OR REPLACE INTO refused_logins VALUES(?,?,?)",
                [name, details, reason],
            )?,
            None => conn.execute("DELETE FROM refused_logins WHERE name = ?", [name])?,
        };
        Ok(())
    }

    /// The reason, while the bank has the same details.
    pub fn refusal(&self, name: &str, details: &str) -> Result<Option<String>> {
        let conn = self.connection.lock().unwrap();
        let reason = conn.query_row(
            "SELECT reason FROM refused_logins WHERE name = ? AND details = ?",
            [name, details],
            |row| row.get(0),
        );
        Ok(reason.optional()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_file_with_durable_journal() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mypay.db");
        // Also one that came from a copy with the usual rights.
        std::fs::write(&path, "").unwrap();
        let db = Db::open(&path).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0o600);
        }
        let conn = db.connection.lock().unwrap();
        let mode: String = conn.query_row("PRAGMA journal_mode", [], |r| r.get(0)).unwrap();
        assert_eq!(mode, "delete");
        for (key, value) in [("synchronous", 2), ("busy_timeout", 5000), ("user_version", 1)] {
            assert_eq!(
                conn.query_row(&format!("PRAGMA {key}"), [], |r| r.get::<_, i64>(0))
                    .unwrap(),
                value
            );
        }
    }
}
