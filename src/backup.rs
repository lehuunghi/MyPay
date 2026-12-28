//! One private SQLite snapshot per Vietnam calendar day, using a separate reader.
use crate::db::Db;
use crate::types::vn_now;
use anyhow::Result;
use rusqlite::{Connection, OpenFlags};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Weak,
    time::Duration,
};

#[derive(Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Status {
    checked_at: Option<i64>,
    verified_at: Option<i64>,
    failed: bool,
}

pub(crate) fn schedule(source: PathBuf, dir: PathBuf, db: Weak<Db>) {
    tokio::spawn(async move {
        while db.strong_count() != 0 {
            let (path, folder) = (source.clone(), dir.clone());
            let result = tokio::task::spawn_blocking(move || snapshot(&path, &folder)).await;
            if let Some(db) = db.upgrade() {
                let mut status = db.backup.lock().unwrap();
                status.checked_at = Some(vn_now().timestamp_millis());
                status.failed = true;
                match result {
                    Ok(Ok(stamp)) => {
                        status.verified_at = Some(stamp);
                        status.failed = false;
                    }
                    Ok(Err(error)) => tracing::error!("Database backup failed: {error:#}"),
                    Err(error) => tracing::error!("Database backup task stopped: {error}"),
                }
            }
            tokio::time::sleep(Duration::from_secs(3600)).await;
        }
    });
}

fn validate(conn: &Connection) -> Result<()> {
    let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    anyhow::ensure!(version == 1, "Unsupported snapshot version");
    let check: String = conn.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
    anyhow::ensure!(check == "ok", "SQLite integrity check failed");
    // An empty SQLite database can pass the integrity check too.
    for sql in [
        "SELECT transaction_id,date,payment FROM payments LIMIT 0",
        "SELECT kind,id,target,payment,state,updated FROM jobs LIMIT 0",
        "SELECT id,code,snapshot,settled FROM checkout_orders LIMIT 0",
        "SELECT site,link,order_id FROM site_orders LIMIT 0",
        "SELECT site,credential,session FROM merchant_access LIMIT 0",
        "SELECT transaction_id,code FROM payment_claims LIMIT 0",
    ] {
        conn.prepare(sql)?;
    }
    let invalid: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM checkout_orders
        WHERE NOT json_valid(snapshot) OR json_extract(snapshot,'$.id') IS NOT id
        OR json_extract(snapshot,'$.description') IS NOT code)
        OR EXISTS(SELECT 1 FROM site_orders s LEFT JOIN checkout_orders o ON s.order_id=o.id
        WHERE o.id IS NULL OR json_extract(o.snapshot,'$.siteId') IS NOT s.site
        OR json_extract(o.snapshot,'$.paymentPath') IS NOT '/pay/' || s.link)
        OR EXISTS(SELECT 1 FROM checkout_orders o LEFT JOIN site_orders s ON s.order_id=o.id
        WHERE json_extract(o.snapshot,'$.siteId') IS NOT NULL AND s.site IS NULL)",
        [],
        |r| r.get(0),
    )?;
    anyhow::ensure!(!invalid, "Inconsistent checkout orders or website mappings");
    Ok(())
}
fn reader(source: &Path) -> Result<Connection> {
    anyhow::ensure!(
        fs::symlink_metadata(source)?.is_file(),
        "Expected a regular database file"
    );
    let conn = Connection::open_with_flags(source, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    conn.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA query_only=ON;")?;
    Ok(conn)
}
pub fn verify(source: &Path) -> Result<()> {
    validate(&reader(source)?)
}
/// Make an additional snapshot, even if the daily one exists.
pub fn create(source: &Path, dest: &Path) -> Result<()> {
    publish(source, dest, false)
}
fn publish(source: &Path, dest: &Path, recover: bool) -> Result<()> {
    use anyhow::Context;
    anyhow::ensure!(!dest.try_exists()?, "Destination exists. Choose a new file");
    for suffix in ["-wal", "-journal", "-shm"] {
        let mut side = dest.as_os_str().to_owned();
        side.push(suffix);
        anyhow::ensure!(
            !Path::new(&side).try_exists()?,
            "Destination has SQLite sidecar files"
        );
    }
    let src = reader(source)?;
    if recover {
        validate(&src)?;
    }
    let tmp = dest.with_file_name(format!(".mypay-{}.tmp", uuid::Uuid::new_v4()));
    crate::payment_config::open_private(&tmp, fs::OpenOptions::new().write(true).create_new(true))?;
    let result = (|| -> Result<()> {
        {
            let mut writer = Connection::open(&tmp)?;
            rusqlite::backup::Backup::new(&src, &mut writer)?.run_to_completion(
                256,
                Duration::from_millis(10),
                None,
            )?;
            validate(&writer)?;
        }
        if recover {
            let restored = Db::open(&tmp)?;
            let mut conn = restored.connection.lock().unwrap();
            let tx = conn.transaction()?;
            tx.execute(
                "INSERT OR REPLACE INTO recovery(singleton,generation) VALUES(1,?)",
                [crate::settings::random_hex(32)],
            )?;
            tx.execute("DELETE FROM merchant_access", [])?;
            tx.execute("DELETE FROM merchant_totp WHERE pending_until>0", [])?;
            tx.execute("UPDATE jobs SET state='failed',error='Review delivery after restore',updated=? WHERE state='waiting'",[vn_now().timestamp_millis()])?;
            tx.commit()?;
            validate(&conn)?;
        }
        fs::File::options().write(true).open(&tmp)?.sync_all()?;
        // Publish a complete file atomically without ever replacing an existing database.
        fs::hard_link(&tmp, dest).context(
            "Could not publish snapshot. Use a directory supporting hard links and a new destination",
        )?;
        Ok(())
    })();
    let _ = fs::remove_file(&tmp);
    result
}
pub fn restore(source: &Path, dest: &Path) -> Result<()> {
    publish(source, dest, true)
}
fn snapshot(source: &Path, dir: &Path) -> Result<i64> {
    fs::create_dir_all(dir)?;
    let dest = dir.join(format!("mypay-{}.db", vn_now().date_naive()));
    if dest.try_exists()? {
        verify(&dest)?;
    } else {
        publish(source, &dest, false)?;
    }
    Ok(fs::metadata(dest)?
        .modified()?
        .duration_since(std::time::UNIX_EPOCH)?
        .as_millis() as i64)
}

#[test]
fn snapshot_is_readable_and_not_replaced() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("live.db");
    let live = Db::open(&path).unwrap();
    live.connection
        .lock()
        .unwrap()
        .execute("INSERT INTO ended_sessions VALUES (10)", [])
        .unwrap();
    snapshot(&path, dir.path()).unwrap();
    live.connection
        .lock()
        .unwrap()
        .execute("DELETE FROM ended_sessions", [])
        .unwrap();
    snapshot(&path, dir.path()).unwrap();
    let saved = Connection::open(dir.path().join(format!("mypay-{}.db", vn_now().date_naive()))).unwrap();
    assert_eq!(
        saved
            .query_row("SELECT expires_at FROM ended_sessions", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        10
    );
}

#[test]
fn invalid_snapshots_are_rejected_and_destinations_are_not_overwritten() {
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("live.db");
    let _db = Db::open(&source).unwrap();
    let damaged = tmp.path().join(format!("mypay-{}.db", vn_now().date_naive()));
    fs::write(&damaged, b"bad data").unwrap();
    let destination = tmp.path().join("target.db");
    assert!(snapshot(&source, tmp.path()).is_err());
    assert!(restore(&damaged, &destination).is_err());
    assert!(!destination.exists());
    fs::write(&destination, b"keep this").unwrap();
    assert!(restore(&source, &destination).is_err());
    assert_eq!(fs::read(destination).unwrap(), b"keep this");
    let other = tmp.path().join("other.db");
    Connection::open(&other)
        .unwrap()
        .execute_batch("PRAGMA user_version=1;CREATE TABLE unrelated(id TEXT)")
        .unwrap();
    assert!(verify(&other).is_err());
}

#[test]
fn recovery_preserves_data_revokes_logins_and_holds_unsent_jobs() {
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("source.db");
    let dest = tmp.path().join("recovered.db");
    let live = Db::open(&source).unwrap();
    live.connection
        .lock()
        .unwrap()
        .execute_batch(
            "INSERT INTO merchant_access(site,credential) VALUES('shop','secret');
        INSERT INTO site_plans VALUES('shop','{}');
        INSERT INTO jobs(kind,id,target,payment,updated) VALUES('webhook','x','shop','{}',0);
        INSERT INTO payments(transaction_id,date,payment) VALUES('paid',1,'{}');",
        )
        .unwrap();
    restore(&source, &dest).unwrap();
    let db = Db::open(&dest).unwrap();
    assert_ne!(live.session_generation, db.session_generation);
    let conn = db.connection.lock().unwrap();
    assert!(conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM payments WHERE transaction_id='paid')
        AND NOT EXISTS(SELECT 1 FROM merchant_access)
        AND EXISTS(SELECT 1 FROM jobs WHERE state='failed')
        AND EXISTS(SELECT 1 FROM site_plans WHERE site='shop')",
            [],
            |r| r.get::<_, bool>(0)
        )
        .unwrap());
    assert_eq!(
        live.connection
            .lock()
            .unwrap()
            .query_row("SELECT state FROM jobs", [], |r| r.get::<_, String>(0))
            .unwrap(),
        "waiting"
    );
}
