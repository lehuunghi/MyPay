use crate::bots::Bots;
use crate::db::Db;
use crate::error::{AppError, Result};
use crate::types::{self, iso_date, Payment};
use crate::webhooks::Webhooks;
use chrono::{DateTime, Utc};
use futures::stream::{FuturesUnordered, StreamExt};
use futures::FutureExt;
use rusqlite::{params, OptionalExtension};
use serde::Serialize;
use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::watch;
use tokio::time::sleep;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum JobKind {
    Webhook,
    Bot,
}

/// Send one payment to one webhook or bot.
#[derive(Debug, Clone)]
pub struct NewJob {
    pub kind: JobKind,
    /// Name of the webhook or bot in config.yml. Its URL and token are looked
    /// up when the job runs, so secrets are not copied into the database.
    pub target: String,
    pub payment: Payment,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum JobState {
    Waiting,
    Failed,
    Done,
}

/// A row on the queue page.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JobInfo {
    /// `{transaction_id}@{target}`
    pub id: String,
    pub kind: JobKind,
    pub target: String,
    pub state: JobState,
    pub attempts: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub payment: Payment,
    #[serde(with = "iso_date")]
    pub updated_at: DateTime<Utc>,
}

impl JobKind {
    fn name(self) -> &'static str {
        match self {
            Self::Webhook => "webhook",
            Self::Bot => "bot",
        }
    }
}

impl NewJob {
    pub(crate) fn insert(&self, tx: &rusqlite::Transaction<'_>, now: i64) -> anyhow::Result<()> {
        // Not with a hyphen: ids and names have them too, so two jobs could get one id.
        let id = format!("{}@{}", self.payment.transaction_id, self.target);
        tx.prepare_cached(
            "INSERT INTO jobs(kind,id,target,payment,updated,due) VALUES(?1,?2,?3,?4,?5,?5)
             ON CONFLICT(kind,id) DO NOTHING",
        )?
        .execute(params![
            self.kind.name(),
            id,
            self.target,
            serde_json::to_string(&self.payment)?,
            now
        ])?;
        Ok(())
    }
}

/// Persistent queue: tries again after each of `PAUSES`, then gives up.
pub struct Jobs {
    db: Arc<Db>,
    wake: watch::Sender<()>,
    started: std::sync::Once,
}

impl Jobs {
    pub fn new(db: Arc<Db>) -> Self {
        Self {
            db,
            wake: watch::channel(()).0,
            started: std::sync::Once::new(),
        }
    }

    /// Starts delivering in the background, jobs left from last time included.
    pub fn start(&self, webhooks: Arc<Webhooks>, bots: Arc<Bots>) {
        self.started.call_once(|| {
            for kind in [JobKind::Webhook, JobKind::Bot] {
                tokio::spawn(worker(
                    self.db.clone(),
                    self.wake.subscribe(),
                    kind,
                    webhooks.clone(),
                    bots.clone(),
                ));
            }
        });
    }

    /// Call after storing new jobs.
    pub fn wake(&self) {
        self.wake.send_replace(());
    }

    /// All of them or those in one state. Failed ones first, because they need someone; then the
    /// newest.
    pub fn list(&self, limit: usize, state: Option<&str>) -> Result<Vec<JobInfo>> {
        let conn = self.db.connection.lock().unwrap();
        let mut query = conn.prepare_cached("SELECT kind,id,target,payment,state,attempts,error,updated FROM jobs WHERE ?2 IS NULL OR state=?2 ORDER BY state='failed' DESC,updated DESC,rowid DESC LIMIT ?1").map_err(db_error)?;
        let mut rows = query
            .query(params![limit.min(i64::MAX as usize) as i64, state])
            .map_err(db_error)?;
        let mut result = Vec::new();
        while let Some(row) = rows.next().map_err(db_error)? {
            let invalid = || AppError::internal("Invalid job data");
            let payment = row.get::<_, String>(3).map_err(db_error)?;
            let Ok(payment) = serde_json::from_str(&payment) else {
                tracing::error!("Skipped an unreadable delivery in mypay.db");
                continue;
            };
            result.push(JobInfo {
                kind: match row.get::<_, String>(0).map_err(db_error)?.as_str() {
                    "bot" => JobKind::Bot,
                    "webhook" => JobKind::Webhook,
                    _ => return Err(invalid()),
                },
                id: row.get(1).map_err(db_error)?,
                target: row.get(2).map_err(db_error)?,
                payment,
                state: match row.get::<_, String>(4).map_err(db_error)?.as_str() {
                    "waiting" => JobState::Waiting,
                    "done" => JobState::Done,
                    "failed" => JobState::Failed,
                    _ => return Err(invalid()),
                },
                attempts: row.get(5).map_err(db_error)?,
                error: row.get(6).map_err(db_error)?,
                updated_at: DateTime::from_timestamp_millis(row.get(7).map_err(db_error)?)
                    .ok_or_else(invalid)?,
            });
        }
        Ok(result)
    }

    /// An explicit replay only applies to the completed version the operator saw.
    pub(crate) fn replay(&self, id: &str, updated: i64, hooks: &Webhooks) -> Result<()> {
        let conn = self.db.connection.lock().unwrap();
        let (target,raw):(String,String)=conn.query_row(
            "SELECT target,payment FROM jobs WHERE kind='webhook' AND id=? AND state='done' AND updated=?",
            params![id,updated],|r|Ok((r.get(0)?,r.get(1)?))).optional().map_err(db_error)?
            .ok_or_else(||AppError::conflict("Refresh the queue before sending again"))?;
        let payment: Payment = serde_json::from_str(&raw).map_err(anyhow::Error::from)?;
        let eligible = if let Some(id) = target.strip_prefix("site:") {
            hooks
                .sites
                .as_ref()
                .and_then(|s| s.get(id).ok())
                .is_some_and(|s| s.enabled && !s.webhook.is_empty())
        } else {
            hooks.jobs_for(&payment).iter().any(|job| job.target == target)
        };
        if !eligible {
            return Err(AppError::conflict("This payment no longer matches the webhook"));
        }
        let changed = conn
            .execute(
                "UPDATE jobs SET state='waiting',attempts=0,due=0,error=NULL,updated=?
            WHERE kind='webhook' AND id=? AND state='done' AND updated=?",
                params![Utc::now().timestamp_millis(), id, updated],
            )
            .map_err(db_error)?;
        if changed == 0 {
            return Err(AppError::conflict("Refresh the queue before sending again"));
        }
        self.wake();
        Ok(())
    }

    /// Sends a job that failed at least once again now, with all its attempts.
    pub fn retry(&self, kind: JobKind, id: &str) -> Result<()> {
        let conn = self.db.connection.lock().unwrap();
        let changed = conn.execute("UPDATE jobs SET state='waiting', attempts=0, error=NULL, due=0, updated=? WHERE kind=? AND id=? AND state<>'done' AND error IS NOT NULL",
            params![Utc::now().timestamp_millis(), kind.name(), id]).map_err(db_error)?;
        if changed == 0 {
            if conn
                .query_row(
                    "SELECT 1 FROM jobs WHERE kind=? AND id=?",
                    [kind.name(), id],
                    |_| Ok(()),
                )
                .optional()
                .map_err(db_error)?
                .is_none()
            {
                return Err(AppError::not_found("Job not found"));
            }
            return Err(AppError::conflict("This job has not failed"));
        }
        self.wake();
        Ok(())
    }
}

fn db_error(error: rusqlite::Error) -> AppError {
    AppError::internal(format!("Queue error: {error}"))
}

const MINUTE: i64 = 60_000;
const HOUR: i64 = 60 * MINUTE;
/// Minutes between attempts, about a day in all: a shop that is down for a night still hears of
/// its payments.
const PAUSES: &str = "[1, 2, 5, 15, 60, 180, 360, 720]";
const LONGEST_PAUSE: i64 = 720 * MINUTE;

fn cleanup(db: &Db, now: i64) -> rusqlite::Result<usize> {
    db.connection.lock().unwrap().execute(
        "DELETE FROM jobs WHERE (state='done' AND updated <= ?) OR (state='failed' AND updated <= ?)",
        [now - 72 * HOUR, now - 720 * HOUR],
    )
}

fn finish(db: &Db, kind: JobKind, id: &str, error: Option<&AppError>, now: i64) -> rusqlite::Result<usize> {
    // The owner has deleted the webhook or bot, so trying again is pointless.
    let gone = error.is_some_and(AppError::is_not_found);
    let error = error.map(|error| &error.message);
    db.connection.lock().unwrap().execute(
        "UPDATE jobs SET attempts=attempts+1, error=?1, updated=?2,
         state=CASE WHEN ?1 IS NULL THEN 'done' WHEN ?6 OR attempts>=json_array_length(?5) THEN 'failed' ELSE 'waiting' END,
         due=?2 + COALESCE(json_extract(?5, '$[' || attempts || ']'), 0)*60000 WHERE kind=?3 AND id=?4",
        params![error, now, kind.name(), id, PAUSES, gone],
    )
}

struct Pending {
    id: String,
    target: String,
    payment: String,
    due: i64,
}

/// At most 5 jobs of each receiver at once, so that one that hangs does not hold up the others.
fn pending(db: &Db, kind: JobKind) -> rusqlite::Result<Vec<Pending>> {
    let conn = db.connection.lock().unwrap();
    let mut query = conn.prepare_cached(
        "SELECT id,target,payment,due FROM (
            SELECT rowid AS row, ROW_NUMBER() OVER (PARTITION BY target ORDER BY due,rowid) AS place
            FROM jobs WHERE kind=? AND state='waiting'
         ) JOIN jobs ON jobs.rowid=row WHERE place<=5 ORDER BY due,row",
    )?;
    let rows = query.query_map([kind.name()], |row| {
        Ok(Pending {
            id: row.get(0)?,
            target: row.get(1)?,
            payment: row.get(2)?,
            due: row.get(3)?,
        })
    })?;
    rows.collect()
}

async fn worker(
    db: Arc<Db>,
    mut wake: watch::Receiver<()>,
    kind: JobKind,
    webhooks: Arc<Webhooks>,
    bots: Arc<Bots>,
) {
    // Only this process tracks in-flight ids: a restart sees them as waiting again.
    let mut running = HashSet::new();
    let mut deliveries = FuturesUnordered::new();
    let now = || types::now().timestamp_millis();
    let mut cleanup_at = now();
    loop {
        if wake.has_changed().is_err() {
            return;
        }
        let current = now();
        if current >= cleanup_at {
            if kind == JobKind::Webhook {
                if let Err(e) = cleanup(&db, current) {
                    tracing::error!("Could not clean up the queue: {e}");
                }
            }
            cleanup_at = current + HOUR;
        }
        let mut delay = cleanup_at - current;
        match pending(&db, kind) {
            Err(e) => {
                tracing::error!("Could not read the queue: {e}");
                delay = 1000;
            }
            Ok(jobs) => {
                for job in jobs {
                    // Further away than any retry: the clock was set back, so send now.
                    if (1..=LONGEST_PAUSE).contains(&(job.due - current)) {
                        delay = delay.min(job.due - current);
                        continue;
                    }
                    if running.insert(job.id.clone()) {
                        let (hooks, bots) = (webhooks.clone(), bots.clone());
                        let delivery = async move {
                            let result = match serde_json::from_str(&job.payment) {
                                Err(_) => Err(AppError::internal("Invalid transaction data")),
                                Ok(payment) => match kind {
                                    JobKind::Webhook => hooks.deliver(&job.target, &payment).await,
                                    JobKind::Bot => bots.deliver(&job.target, &payment).await,
                                },
                            };
                            (job.id, result.err())
                        };
                        deliveries.push(delivery.boxed());
                    }
                }
            }
        }
        tokio::select! {
            changed = wake.changed() => if changed.is_err() { return; },
            () = sleep(Duration::from_millis(delay as u64)) => {},
            Some((id,error)) = deliveries.next(), if !deliveries.is_empty() => {
                match finish(&db, kind, &id, error.as_ref(), now()) {
                    Ok(_) => drop(running.remove(&id)),
                    Err(e) => {
                        tracing::error!("Could not store the job result: {e}");
                        // Repeat the save, not the delivery: the receiver already got it.
                        let again = async move { sleep(Duration::from_secs(1)).await; (id, error) };
                        deliveries.push(again.boxed());
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{payment_config::PaymentConfig, payments::Payments, settings::Settings, types::GateType};
    use axum::{http::StatusCode, routing::post, Json, Router};
    use serde_json::Value;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::sync::Notify;
    use JobKind::*;
    use JobState::*;

    fn payment() -> Payment {
        Payment {
            transaction_id: "FT1".into(),
            content: "CK".into(),
            amount: 2000,
            date: Utc::now(),
            gate: GateType::Test,
            account_receiver: "123".into(),
        }
    }

    fn config(yaml: &str) -> (Arc<Webhooks>, Arc<Bots>) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yml");
        std::fs::write(&path, yaml).unwrap();
        let config = PaymentConfig::new(&path);
        (
            Arc::new(Webhooks::load(config.clone()).unwrap()),
            Arc::new(Bots::load(&config, Arc::new(Settings::for_embedding(path))).unwrap()),
        )
    }

    #[test]
    fn replay_requires_the_completed_version_and_current_target() {
        let (hooks, _) =
            config("webhooks:\n  shop: {url: 'https://shop.example/hook', token: abcdefghijklmnop}");
        let db = Arc::new(Db::in_memory().unwrap());
        let jobs = Jobs::new(db.clone());
        Payments::open(db.clone())
            .unwrap()
            .add(&[payment()], |p| hooks.jobs_for(p))
            .unwrap();
        let id = &jobs.list(1, None).unwrap()[0].id;
        db.connection
            .lock()
            .unwrap()
            .execute("UPDATE jobs SET state='done',updated=123", [])
            .unwrap();
        assert_eq!(jobs.replay(id, 124, &hooks).unwrap_err().status, 409);
        let (removed, _) = config("webhooks: {}");
        assert_eq!(jobs.replay(id, 123, &removed).unwrap_err().status, 409);
        jobs.replay(id, 123, &hooks).unwrap();
        assert_eq!(jobs.list(1, None).unwrap()[0].state, JobState::Waiting);
        assert_eq!(jobs.replay(id, 123, &hooks).unwrap_err().status, 409);
    }

    async fn serve(router: Router) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        base
    }

    /// Lets the workers go on for a moment of real time, without moving the paused clock.
    async fn go_on() {
        std::thread::sleep(Duration::from_millis(1));
        for _ in 0..100 {
            tokio::task::yield_now().await;
        }
    }

    async fn settle(jobs: &Jobs, attempts: u32) -> Vec<JobInfo> {
        for _ in 0..2000 {
            go_on().await;
            let rows = jobs.list(20, None).unwrap();
            if !rows.is_empty() && rows.iter().all(|j| j.state == Done || j.attempts == attempts) {
                return rows;
            }
        }
        panic!("queue did not settle: {:?}", jobs.list(20, None));
    }

    #[tokio::test(start_paused = true)]
    async fn two_webhooks_wake_retry_independently_and_expire() {
        let good = Arc::new(AtomicUsize::new(0));
        let count = good.clone();
        let base = serve(
            Router::new()
                .route(
                    "/good",
                    post(move |Json(body): Json<Value>| async move {
                        assert_eq!(body["payment"]["transaction_id"], "FT1");
                        assert_eq!(body["token"], "private");
                        count.fetch_add(1, Ordering::Relaxed);
                        StatusCode::NO_CONTENT
                    }),
                )
                .route(
                    "/bad",
                    post(|| async { (StatusCode::INTERNAL_SERVER_ERROR, "private") }),
                ),
        )
        .await;
        let (hooks,bots) = config(&format!("webhooks:\n  good: {{url: '{base}/good', token: private}}\n  bad: {{url: '{base}/bad', token: private}}"));
        let db = Arc::new(Db::in_memory().unwrap());
        let jobs = Jobs::new(db.clone());
        let store = Payments::open(db.clone()).unwrap();
        jobs.start(hooks.clone(), bots);
        tokio::task::yield_now().await;
        let p = payment();
        for _ in 0..2 {
            store
                .add(std::slice::from_ref(&p), |p| hooks.jobs_for(p))
                .unwrap();
        }
        jobs.wake();
        let rows = settle(&jobs, 1).await;
        assert_eq!(rows.len(), 2);
        let bad = rows.iter().find(|j| j.target == "bad").unwrap();
        assert_eq!(bad.state, Waiting);
        assert_eq!(bad.error.as_deref(), Some("Request failed with status code 500"));
        assert_eq!(jobs.retry(Webhook, "FT1@good").unwrap_err().status, 409);
        assert_eq!(jobs.retry(Bot, "FT1@good").unwrap_err().status, 404);
        // One that waits for its next attempt can be sent at once too.
        jobs.retry(Webhook, &bad.id).unwrap();
        settle(&jobs, 1).await;
        let pauses: Vec<u64> = serde_json::from_str(PAUSES).unwrap();
        assert_eq!(pauses.iter().max(), Some(&(LONGEST_PAUSE as u64 / MINUTE as u64)));
        for (minutes, n) in pauses.iter().zip(1..) {
            tokio::time::advance(Duration::from_secs(minutes * 60 - 1)).await;
            tokio::task::yield_now().await;
            assert_eq!(
                jobs.list(2, None)
                    .unwrap()
                    .iter()
                    .find(|j| j.id == bad.id)
                    .unwrap()
                    .attempts,
                n
            );
            tokio::time::advance(Duration::from_secs(1)).await;
            let rows = settle(&jobs, n + 1).await;
            let last = n as usize == pauses.len();
            assert_eq!(rows[0].state, if last { Failed } else { Waiting });
        }
        assert_eq!(good.load(Ordering::Relaxed), 1);
        jobs.retry(Webhook, &bad.id).unwrap();
        let fresh = jobs
            .list(2, None)
            .unwrap()
            .into_iter()
            .find(|j| j.id == bad.id)
            .unwrap();
        assert_eq!((fresh.attempts, fresh.error, fresh.state), (0, None, Waiting));
        settle(&jobs, 1).await;
        for (minutes, n) in pauses.iter().zip(2..) {
            tokio::time::advance(Duration::from_secs(minutes * 60)).await;
            settle(&jobs, n).await;
        }
        let now = jobs.list(1, None).unwrap()[0].updated_at.timestamp_millis();
        cleanup(&db, now + 72 * HOUR).unwrap();
        assert_eq!(jobs.list(10, None).unwrap().len(), 1);
        assert_eq!(jobs.list(1, None).unwrap()[0].state, Failed);
        cleanup(&db, now + 720 * HOUR).unwrap();
        assert!(jobs.list(10, None).unwrap().is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn interrupted_delivery_is_attempted_again_after_reopening() {
        let calls = Arc::new(AtomicUsize::new(0));
        let count = calls.clone();
        let received = Arc::new(Notify::new());
        let notify = received.clone();
        let base = serve(Router::new().route(
            "/",
            post(move || {
                let (count, notify) = (count.clone(), notify.clone());
                async move {
                    if count.fetch_add(1, Ordering::Relaxed) == 0 {
                        notify.notify_one();
                        std::future::pending::<()>().await;
                    }
                    StatusCode::OK
                }
            }),
        ))
        .await;
        let (hooks, bots) = config(&format!("webhooks:\n  shop: {{url: '{base}/', token: abc}}"));
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mypay.db");
        {
            let db = Arc::new(Db::open(&path).unwrap());
            let jobs = Jobs::new(db.clone());
            Payments::open(db)
                .unwrap()
                .add(&[payment()], |p| hooks.jobs_for(p))
                .unwrap();
            jobs.start(hooks.clone(), bots.clone());
            received.notified().await;
            assert_eq!(jobs.list(1, None).unwrap()[0].attempts, 0);
        }
        tokio::task::yield_now().await;
        let jobs = Jobs::new(Arc::new(Db::open(&path).unwrap()));
        jobs.start(hooks, bots);
        assert_eq!(settle(&jobs, 1).await[0].state, Done);
        assert_eq!(calls.load(Ordering::Relaxed), 2);
    }

    #[tokio::test(start_paused = true)]
    async fn ids_are_unique_per_kind_and_missing_targets_are_clear() {
        let db = Arc::new(Db::in_memory().unwrap());
        let jobs = Jobs::new(db.clone());
        Payments::open(db)
            .unwrap()
            .add(&[payment()], |p| {
                [Bot, Webhook, Bot]
                    .into_iter()
                    .map(|kind| NewJob {
                        kind,
                        target: "gone".into(),
                        payment: p.clone(),
                    })
                    .collect()
            })
            .unwrap();
        let (hooks, bots) = config("{}");
        jobs.start(hooks, bots);
        let rows = settle(&jobs, 1).await;
        assert_eq!(rows.len(), 2);
        for job in rows {
            assert_eq!(job.id, "FT1@gone");
            // Nobody will read it any more.
            assert_eq!(job.state, Failed);
            assert_eq!(
                job.error.unwrap().to_lowercase(),
                format!("{} not found", job.kind.name())
            );
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_receiver_that_hangs_does_not_hold_up_the_others() {
        let hanging = Arc::new(AtomicUsize::new(0));
        let count = hanging.clone();
        let base = serve(
            Router::new()
                .route("/good", post(|| async { StatusCode::OK }))
                .route(
                    "/hangs",
                    post(move || async move {
                        count.fetch_add(1, Ordering::Relaxed);
                        std::future::pending::<StatusCode>().await
                    }),
                ),
        )
        .await;
        let (hooks, bots) = config(&format!(
            "webhooks:\n  bad: {{url: '{base}/hangs', token: a}}\n  shop: {{url: '{base}/good', token: b}}"
        ));
        let db = Arc::new(Db::in_memory().unwrap());
        let jobs = Jobs::new(db.clone());
        let payments: Vec<_> = (0..8)
            .map(|id| Payment {
                transaction_id: format!("FT{id}"),
                ..payment()
            })
            .collect();
        // All jobs of the one that hangs come first.
        let store = Payments::open(db).unwrap();
        for hook in ["bad", "shop"] {
            for p in &payments {
                let p = Payment {
                    transaction_id: format!("{hook}-{}", p.transaction_id),
                    ..p.clone()
                };
                let mine = |p: &Payment| {
                    let mut all = hooks.jobs_for(p);
                    all.retain(|job| job.target == hook);
                    all
                };
                store.add(&[p], mine).unwrap();
            }
        }
        jobs.start(hooks.clone(), bots);
        let done = || {
            let rows = jobs.list(20, None).unwrap();
            let done = rows
                .iter()
                .filter(|job| job.target == "shop" && job.state == Done);
            done.count()
        };
        for _ in 0..2000 {
            if done() == 8 && hanging.load(Ordering::Relaxed) >= 5 {
                break;
            }
            go_on().await;
        }
        assert_eq!(done(), 8);
        // Not too many at once either.
        assert_eq!(hanging.load(Ordering::Relaxed), 5);
    }

    #[tokio::test(start_paused = true)]
    async fn an_unsaved_result_does_not_send_again() {
        let sent = Arc::new(AtomicUsize::new(0));
        let count = sent.clone();
        let url = serve(Router::new().route(
            "/",
            post(move || async move { count.fetch_add(1, Ordering::SeqCst).to_string() }),
        ))
        .await;
        let db = Arc::new(Db::in_memory().unwrap());
        let sql = |text: &str| db.connection.lock().unwrap().execute_batch(text).unwrap();
        sql("CREATE TRIGGER broken BEFORE UPDATE ON jobs BEGIN SELECT RAISE(FAIL, 'disk full'); END");
        let (webhooks, bots) = config(&format!("webhooks:\n  shop: {{url: '{url}', token: t}}"));
        let jobs = Jobs::new(db.clone());
        let payments = Payments::open(db.clone()).unwrap();
        payments
            .add(&[payment()], |payment| webhooks.jobs_for(payment))
            .unwrap();
        jobs.start(webhooks, bots);
        while sent.load(Ordering::SeqCst) == 0 {
            tokio::task::yield_now().await;
        }
        for _ in 0..200 {
            sleep(Duration::from_millis(100)).await;
        }
        assert_eq!(jobs.list(1, None).unwrap()[0].state, Waiting);
        sql("DROP TRIGGER broken");
        sleep(Duration::from_secs(2)).await;
        assert_eq!(settle(&jobs, 1).await[0].state, Done);
        assert_eq!(sent.load(Ordering::SeqCst), 1);
    }
}
