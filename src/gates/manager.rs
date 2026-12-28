use super::config::GateConfig;
use super::login::{LoginState, Owner, LOGIN_REQUIRED};
use super::simulator::{self, Simulator};
use super::{create_bank, Bank, GateContext, LoginRefused};
use crate::captcha::CaptchaSolver;
use crate::error::{AppError, Result};
use crate::proxy::Proxies;
use crate::settings::{ScanSettings, Settings};
use crate::types::{iso_date, GateType, Payment, PaymentTarget};
use chrono::{DateTime, Utc};
use futures::future::{BoxFuture, FutureExt, Shared};
use hmac::{Hmac, KeyInit, Mac};
use serde::Serialize;
use sha2::Sha256;
use std::collections::HashMap;
use std::future::Future;
use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

// BIDV drops a session after 5 idle minutes; each drop costs the owner a login.
const KEEP_ALIVE: Duration = Duration::from_secs(2 * 60);
/// Errors in a row before the owner is told; one lost connection is not an outage.
const OUTAGE: u32 = 6;
/// Minutes without a login after each refusal in a row; the last one repeats.
const LOGIN_PAUSES: [u64; 4] = [5, 30, 2 * 60, 6 * 60];
const LOGIN_STOPPED: &str = "The login stopped unexpectedly, try again";
const SCAN_STOPPED: &str = "The bank scan stopped unexpectedly";
/// After a failed scan everyone gets the same error for this long, however often they ask.
const ERROR_PAUSE: Duration = Duration::from_secs(10);
const MAX_SAFE_INTEGER: i64 = (1 << 53) - 1;

/// What the gateways report to the rest of the app.
pub trait Events: Send + Sync {
    /// Transfers seen in a scan; most of them are already known. False when they
    /// could not be stored, so nobody was told about them.
    fn transfers_seen(&self, payments: &[Payment]) -> bool;
    /// Persist the assignment when running with a durable payment store.
    fn claim(&self, _id: &str, _code: &str) -> anyhow::Result<bool> {
        Ok(true)
    }
    fn stored(&self, payment: &Payment) -> Option<Payment> {
        Some(payment.clone())
    }
    /// Once per outage: several errors in a row. Once more when only the owner can end it.
    fn gate_failing(&self, _name: &str, _error: &str) {}
    fn gate_recovered(&self, _name: &str) {}
    /// Login details (as a fingerprint) that a bank refused for good and the reason, to remember
    /// after a restart. None when the owner saves the bank again.
    fn login_refused(&self, _name: &str, _refusal: Option<(&str, &str)>) {}
    /// The reason, when those details were refused before the restart.
    fn refused_before(&self, _name: &str, _details: &str) -> Option<String> {
        None
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum GateState {
    Idle,
    Connecting,
    Ready,
    Scanning,
    Error,
    Disabled,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GateStatus {
    pub state: GateState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(with = "iso_date")]
    pub updated_at: DateTime<Utc>,
}

impl GateStatus {
    fn new(state: GateState, message: Option<String>) -> Self {
        Self {
            state,
            message,
            updated_at: Utc::now(),
        }
    }
}

type Scan = Shared<BoxFuture<'static, Result<Arc<Vec<Payment>>>>>;

enum Source {
    Bank(tokio::sync::Mutex<Box<dyn Bank>>),
    Simulator(Simulator),
}

/// The bank is left alone after a refused login: until then, or for good when there is no time.
struct Hold {
    message: String,
    until: Option<Instant>,
}

struct Gate {
    config: GateConfig,
    source: Source,
    owner: Owner,
    /// Only the owner can log in, see `GateManager::needs_owner`.
    needs_owner: bool,
    connected: AtomicBool,
    connecting: AtomicBool,
    login_error: Mutex<Option<String>>,
    running_scan: Mutex<Option<Scan>>,
    cron_on: tokio::sync::watch::Sender<bool>,
    cron_started: AtomicBool,
    /// Cancelled when another pause, or the end of all pauses, replaces the running one.
    pause: Mutex<CancellationToken>,
    /// The last scan, when it failed.
    failed: Mutex<Option<(Instant, AppError)>>,
    refusals: AtomicU32,
    hold: Mutex<Option<Hold>>,
    keep_alive_started: AtomicBool,
    closed: CancellationToken,
}

impl Gate {
    fn new(config: GateConfig, bank: Option<Box<dyn Bank>>, needs_owner: bool) -> Self {
        let closed = CancellationToken::new();
        let source = match bank {
            Some(bank) => Source::Bank(tokio::sync::Mutex::new(bank)),
            None => Source::Simulator(Simulator::default()),
        };
        Self {
            needs_owner,
            connected: AtomicBool::new(!needs_owner),
            config,
            source,
            owner: Owner::new(closed.clone()),
            connecting: AtomicBool::new(false),
            login_error: Mutex::default(),
            running_scan: Mutex::default(),
            cron_on: tokio::sync::watch::channel(false).0,
            cron_started: AtomicBool::new(false),
            pause: Mutex::default(),
            failed: Mutex::default(),
            refusals: AtomicU32::new(0),
            hold: Mutex::default(),
            keep_alive_started: AtomicBool::new(false),
            closed,
        }
    }

    /// Interactive banks never log in from a background scan, so failed logins
    /// cannot pile up and lock the account.
    fn require_session(&self) -> Result<()> {
        if self.connected.load(Ordering::SeqCst) {
            return Ok(());
        }
        let refusal = self.refused_for_good();
        Err(AppError::internal(refusal.unwrap_or(LOGIN_REQUIRED.into())))
    }

    /// Why the bank must not be asked now.
    fn held(&self) -> Option<AppError> {
        let hold = self.hold.lock().unwrap();
        let hold = hold.as_ref()?;
        hold.until
            .is_none_or(|until| until > Instant::now())
            .then(|| AppError::internal(hold.message.clone()))
    }

    /// To check again once the bank is free: another task may have been refused meanwhile.
    fn check_ready(&self) -> Result<()> {
        self.require_session()?;
        self.held().map_or(Ok(()), Err)
    }

    /// Why nobody, not even the owner, should send these login details again.
    fn refused_for_good(&self) -> Option<String> {
        let hold = self.hold.lock().unwrap();
        let hold = hold.as_ref().filter(|hold| hold.until.is_none())?;
        Some(hold.message.clone())
    }

    fn just_failed(&self) -> Option<AppError> {
        let failed = self.failed.lock().unwrap();
        let (at, error) = failed.as_ref()?;
        (at.elapsed() < ERROR_PAUSE).then(|| error.clone())
    }

    /// Ends the running pause of the scans and returns the token of the next one.
    fn next_pause(&self) -> CancellationToken {
        let next = self.closed.child_token();
        std::mem::replace(&mut *self.pause.lock().unwrap(), next.clone()).cancel();
        next
    }

    /// Stops logging in when the bank refused it. Saving the bank on the dashboard starts over,
    /// because that replaces the gateway.
    fn check_login<T>(&self, result: anyhow::Result<T>) -> Result<T> {
        let error = match result {
            Ok(value) => {
                self.refusals.store(0, Ordering::SeqCst);
                *self.hold.lock().unwrap() = None;
                return Ok(value);
            }
            Err(error) => error,
        };
        let Some(refused) = error.downcast_ref::<LoginRefused>() else {
            return Err(error.into());
        };
        let count = self.refusals.fetch_add(1, Ordering::SeqCst) as usize;
        let reason = refused.to_string();
        let reason = reason.trim_end_matches('.');
        let (message, until) = if refused.for_good {
            (format!("{reason}. Mypay stopped logging in, so that the bank does not lock the account. Correct the login details and save the bank again."), None)
        } else {
            let minutes = LOGIN_PAUSES[count.min(LOGIN_PAUSES.len() - 1)];
            (
                format!("{reason}. Mypay waits {minutes} minutes before the next login, so that the bank does not lock the account."),
                Some(Instant::now() + Duration::from_secs(minutes * 60)),
            )
        };
        *self.hold.lock().unwrap() = Some(Hold {
            message: message.clone(),
            until,
        });
        Err(AppError::internal(message))
    }

    fn login_state(&self) -> LoginState {
        let connecting = self.connecting.load(Ordering::SeqCst);
        LoginState {
            // A scan that ends during the login may find the old session still open.
            connected: !connecting && self.connected.load(Ordering::SeqCst),
            connecting,
            challenge: self.owner.challenge(),
            error: self.login_error.lock().unwrap().clone(),
        }
    }

    /// Drops the work when the gateway is closed, and with it a browser that waits for the owner.
    async fn unless_closed<T>(&self, work: impl Future<Output = anyhow::Result<T>>) -> anyhow::Result<T> {
        tokio::select! {
            () = self.closed.cancelled() => anyhow::bail!("The gateway has been closed"),
            result = work => result,
        }
    }

    /// False when the gateway was closed meanwhile.
    async fn sleep(&self, duration: Duration) -> bool {
        tokio::select! {
            () = self.closed.cancelled() => false,
            () = tokio::time::sleep(duration) => true,
        }
    }
}

pub struct GateManager {
    settings: Arc<Settings>,
    captcha: Arc<dyn CaptchaSolver>,
    proxies: Proxies,
    events: Arc<dyn Events>,
    gates: RwLock<Vec<Arc<Gate>>>,
    /// Every bank in config order, also those that are off.
    names: Mutex<Vec<String>>,
    statuses: Mutex<HashMap<String, GateStatus>>,
    /// Errors since each bank last answered. By name: saving a bank does not end its outage.
    errors: Mutex<HashMap<String, u32>>,
    scan: tokio::sync::watch::Sender<ScanSettings>,
}

impl GateManager {
    pub fn new(
        settings: Arc<Settings>,
        captcha: Arc<dyn CaptchaSolver>,
        proxies: Proxies,
        events: Arc<dyn Events>,
    ) -> Arc<Self> {
        Arc::new(Self {
            scan: tokio::sync::watch::channel(settings.scan_settings()).0,
            settings,
            captcha,
            proxies,
            events,
            gates: RwLock::default(),
            names: Mutex::default(),
            statuses: Mutex::default(),
            errors: Mutex::default(),
        })
    }

    /// Creates the gateways; logging in and cron go on in the background.
    pub fn start(self: &Arc<Self>, mut configs: Vec<GateConfig>) {
        if self.settings.simulator {
            let simulator = simulator::config();
            if configs
                .iter()
                .any(|config| config.name.eq_ignore_ascii_case(&simulator.name))
            {
                tracing::error!("One of your banks is named test_bank, so the simulator stays off");
            } else {
                configs.push(simulator);
            }
        }
        for config in configs {
            let Some(gate) = self.add(config) else { continue };
            let refused = self
                .events
                .refused_before(&gate.config.name, &self.fingerprint(&gate.config));
            if let Some(message) = refused {
                *gate.hold.lock().unwrap() = Some(Hold {
                    message: message.clone(),
                    until: None,
                });
                self.set_failed(&gate, &message);
            }
            self.launch(gate);
        }
    }

    /// Adds a gateway, or replaces it after its config changed.
    pub fn apply(self: &Arc<Self>, config: GateConfig) {
        self.events.login_refused(&config.name, None);
        if let Some(gate) = self.add(config) {
            self.launch(gate);
        }
    }

    /// Each bank logs in on its own, so one that waits for its owner does not hold up the others.
    fn launch(self: &Arc<Self>, gate: Arc<Gate>) {
        let manager = self.clone();
        let pause = gate.pause.lock().unwrap().clone();
        tokio::spawn(async move {
            if manager.settings.gateway_prelogin {
                manager.warm_up(&gate).await;
            }
            // Held meanwhile, so that turning the scans off cannot come in between.
            let scan = manager.scan.borrow();
            // Whoever paused the scans during the login decides when they go on.
            if scan.continuous && !pause.is_cancelled() {
                manager.start_cron(&gate);
            }
        });
    }

    /// Tells whether login details changed, without telling the details.
    fn fingerprint(&self, config: &GateConfig) -> String {
        let key = self.settings.gateway_api_token.as_bytes();
        let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("HMAC takes any key");
        let details = (
            config.gate_type,
            &config.login_id,
            &config.password,
            &config.device_id,
        );
        mac.update(serde_json::json!(details).to_string().as_bytes());
        hex::encode(mac.finalize().into_bytes())
    }

    pub fn scan_settings(&self) -> ScanSettings {
        *self.scan.borrow()
    }

    /// Takes effect at once: waiting scans pick up the new interval.
    pub fn set_scan_settings(self: &Arc<Self>, scan: ScanSettings) {
        // Inside the lock, so that two changes at once cannot mix.
        self.scan.send_modify(|current| {
            let before = std::mem::replace(current, scan);
            if scan.continuous && !before.continuous {
                self.start_all_cron();
            } else if !scan.continuous && before.continuous {
                for gate in self.all() {
                    gate.next_pause();
                    gate.cron_on.send_replace(false);
                }
            }
        });
    }

    /// Stops every gateway and with them all background work.
    pub fn close(&self) {
        for gate in self.gates.write().unwrap().drain(..) {
            gate.closed.cancel();
        }
    }

    pub fn status(&self, name: &str) -> GateStatus {
        let statuses = self.statuses.lock().unwrap();
        statuses
            .get(name)
            .cloned()
            .unwrap_or_else(|| GateStatus::new(GateState::Disabled, None))
    }

    /// Accounts that can receive VietQR transfers, in config order.
    pub fn targets(&self) -> Vec<PaymentTarget> {
        self.all()
            .iter()
            .map(|gate| {
                let (bank_id, bank_name) = gate.config.gate_type.bank();
                let own_bank_id = gate.config.bank_id.clone().filter(|id| !id.is_empty());
                PaymentTarget {
                    gateway_name: gate.config.name.clone(),
                    gate_type: gate.config.gate_type,
                    bank_id: own_bank_id.unwrap_or_else(|| bank_id.to_string()),
                    bank_name: bank_name.to_string(),
                    account_no: gate.config.account.clone(),
                    account_name: gate.config.account_name.clone().unwrap_or_default(),
                }
            })
            .collect()
    }

    /// Whether only the owner can log in to this bank: always for some, and for MB Bank and ACB
    /// when there is no captcha service.
    pub fn needs_owner(&self, gate_type: GateType) -> bool {
        gate_type.is_interactive()
            || matches!(gate_type, GateType::Mbbank | GateType::Acbbank) && !self.captcha.available()
    }

    pub fn is_simulator_on(&self) -> bool {
        let gates = self.gates.read().unwrap();
        gates
            .iter()
            .any(|gate| matches!(gate.source, Source::Simulator(_)))
    }

    /// Adds or removes the simulated bank.
    pub fn set_simulator(self: &Arc<Self>, on: bool) -> Result<()> {
        if on == self.is_simulator_on() {
            return Ok(());
        }
        let mut config = simulator::config();
        let taken = |gate: &Arc<Gate>| gate.config.name.eq_ignore_ascii_case(&config.name);
        if on && self.gates.read().unwrap().iter().any(taken) {
            return Err(AppError::conflict(
                "One of your banks is named test_bank, so the simulator cannot be turned on",
            ));
        }
        config.enabled = on;
        self.apply(config);
        Ok(())
    }

    /// Adds a fake incoming transfer and publishes it like a real one.
    pub fn simulate_payment(&self, amount: Option<i64>, content: &str) -> Result<Payment> {
        let gates = self.all();
        let found = gates.iter().find_map(|gate| match &gate.source {
            Source::Simulator(simulator) => Some((gate, simulator)),
            Source::Bank(_) => None,
        });
        let Some((gate, simulator)) = found else {
            return Err(AppError::not_found("Simulator mode is off, turn it on first"));
        };
        let amount = amount
            .filter(|amount| (1..=MAX_SAFE_INTEGER).contains(amount))
            .ok_or_else(|| AppError::bad_request("Amount must be a positive whole number (VND)"))?;
        let content = content.trim();
        if content.is_empty() || content.chars().count() > 200 {
            return Err(AppError::bad_request("Content must be 1 to 200 characters long"));
        }
        let payment = simulator::payment(&gate.config.account, amount, content);
        if !self.events.transfers_seen(std::slice::from_ref(&payment)) {
            return Err(AppError::internal("Could not store the transaction"));
        }
        simulator.add(payment.clone());
        Ok(payment)
    }

    /// Reads the bank history now. Callers during a running scan share it.
    pub async fn scan(self: &Arc<Self>, name: &str) -> Result<Arc<Vec<Payment>>> {
        let gate = self
            .find(name)
            .ok_or_else(|| AppError::not_found("Gate not found"))?;
        self.scan_gate(&gate).await
    }

    fn scan_gate(self: &Arc<Self>, gate: &Arc<Gate>) -> Scan {
        let mut running = gate.running_scan.lock().unwrap();
        if let Some(scan) = &*running {
            return scan.clone();
        }
        // The owner is logging in: the status shows that, and it is not an outage.
        let logging_in = gate.connecting.load(Ordering::SeqCst);
        let refusal = logging_in.then(|| AppError::internal(LOGIN_REQUIRED));
        if let Some(error) = refusal.or_else(|| gate.held()).or_else(|| gate.just_failed()) {
            return std::future::ready(Err(error)).boxed().shared();
        }
        self.set_status(gate, GateState::Scanning, None);
        let manager = self.clone();
        let this = gate.clone();
        // Spawned, so a scan goes on after the caller that started it gave up.
        let task = tokio::spawn(async move {
            let result = unless_panic(manager.read_history(&this), SCAN_STOPPED).await;
            let error = result.as_ref().err();
            *this.failed.lock().unwrap() = error.map(|error| (Instant::now(), error.clone()));
            // The status first, or that of the next scan could be overwritten.
            match &result {
                // The owner is logging in meanwhile, which decides how the bank is.
                _ if this.connecting.load(Ordering::SeqCst) => {}
                Ok(_) => manager.set_ready(&this),
                Err(error) => manager.set_failed(&this, &error.message),
            }
            *this.running_scan.lock().unwrap() = None;
            result.map(Arc::new)
        });
        let scan = async move {
            task.await
                .unwrap_or_else(|_| Err(AppError::internal(SCAN_STOPPED)))
        }
        .boxed()
        .shared();
        *running = Some(scan.clone());
        scan
    }

    async fn read_history(&self, gate: &Gate) -> Result<Vec<Payment>> {
        let bank = match &gate.source {
            Source::Simulator(simulator) => return Ok(simulator.history()),
            Source::Bank(bank) => bank,
        };
        gate.require_session()?;
        let context = self.context(gate).await?;
        let mut bank = bank.lock().await;
        gate.check_ready()?;
        let result = gate.unless_closed(bank.history(&context)).await;
        let connected = !gate.needs_owner || bank.has_session();
        gate.connected.store(connected, Ordering::SeqCst);
        let mut payments = self.check_login(gate, result)?;
        // Some banks list money going out as an incoming transfer of 0.
        payments.retain(|payment| payment.amount > 0);
        Ok(payments)
    }

    fn check_login<T>(&self, gate: &Gate, result: anyhow::Result<T>) -> Result<T> {
        let result = gate.check_login(result);
        if let Some(reason) = gate.refused_for_good() {
            let details = self.fingerprint(&gate.config);
            self.events
                .login_refused(&gate.config.name, Some((&details, &reason)));
        }
        result
    }

    /// Starts a login that the owner finishes through `answer_login` or their app.
    pub fn start_login(self: &Arc<Self>, name: &str) -> Result<LoginState> {
        let gate = self.interactive(name)?;
        // After a failed scan the session may be gone, even if the bank did not say so. Where scans
        // log in too, only the bank knows whether it has one.
        let connected = gate.needs_owner
            && gate.connected.load(Ordering::SeqCst)
            && gate.failed.lock().unwrap().is_none();
        if connected {
            // A login may fail after the bank opened the session, before keep-alive began.
            *gate.login_error.lock().unwrap() = None;
            self.set_status(&gate, GateState::Ready, None);
            self.keep_alive(&gate);
        } else if let Some(message) = gate.refused_for_good() {
            *gate.login_error.lock().unwrap() = Some(message);
        } else if !gate.connecting.swap(true, Ordering::SeqCst) {
            *gate.login_error.lock().unwrap() = None;
            // Scans do not wait for the owner.
            gate.connected.store(!gate.needs_owner, Ordering::SeqCst);
            self.set_status(&gate, GateState::Connecting, None);
            let manager = self.clone();
            let gate = gate.clone();
            tokio::spawn(async move {
                let login = async {
                    let context = manager.context(&gate).await?;
                    let Source::Bank(bank) = &gate.source else {
                        return Ok(());
                    };
                    let mut bank = bank.lock().await;
                    if let Some(message) = gate.refused_for_good() {
                        return Err(AppError::internal(message));
                    }
                    let result = gate.unless_closed(bank.login(&context, &gate.owner)).await;
                    let connected = !gate.needs_owner || bank.has_session();
                    gate.connected.store(connected, Ordering::SeqCst);
                    match result {
                        // The owner decides when to try again, unless the details are wrong or
                        // scans would log in as well.
                        Err(error) if gate.needs_owner && !is_for_good(&error) => Err(error.into()),
                        result => manager.check_login(&gate, result),
                    }
                };
                let result = unless_panic(login, LOGIN_STOPPED).await;
                gate.owner.clear();
                match result {
                    Ok(()) => {
                        *gate.failed.lock().unwrap() = None;
                        manager.set_ready(&gate);
                    }
                    Err(error) => {
                        // No alert: the owner is looking at the login right now.
                        *gate.login_error.lock().unwrap() = Some(error.message.clone());
                        manager.set_status(&gate, GateState::Error, Some(error.message));
                    }
                }
                // A login may fail after the bank opened the session, which is then worth keeping.
                if gate.connected.load(Ordering::SeqCst) {
                    manager.keep_alive(&gate);
                }
                gate.connecting.store(false, Ordering::SeqCst);
            });
        }
        Ok(gate.login_state())
    }

    pub fn login_state(&self, name: &str) -> Result<LoginState> {
        Ok(self.interactive(name)?.login_state())
    }

    /// False when that question is no longer waiting for an answer.
    pub fn answer_login(&self, name: &str, id: &str, value: &str) -> Result<bool> {
        Ok(self.interactive(name)?.owner.answer(id, value))
    }

    fn interactive(&self, name: &str) -> Result<Arc<Gate>> {
        self.find(name)
            // With a captcha service, ACB only needs its owner for the SafeKey of a new device.
            .filter(|gate| gate.needs_owner || gate.config.gate_type == GateType::Acbbank)
            .ok_or_else(|| AppError::not_found("The gateway is off or does not use step-by-step login"))
    }

    fn keep_alive(self: &Arc<Self>, gate: &Arc<Gate>) {
        // A bank that scans can log in to must not be scanned while its scans are off.
        if !gate.needs_owner || gate.keep_alive_started.swap(true, Ordering::SeqCst) {
            return;
        }
        let (manager, gate) = (self.clone(), gate.clone());
        tokio::spawn(async move {
            while gate.sleep(KEEP_ALIVE).await {
                if gate.connected.load(Ordering::SeqCst) {
                    let _ = manager.scan_gate(&gate).await;
                }
            }
        });
    }

    /// Pauses one gateway's cron, then turns it on. A later call replaces the running pause.
    pub fn stop_cron(self: &Arc<Self>, name: &str, pause: Duration) -> Result<()> {
        let gate = self
            .find(name)
            .ok_or_else(|| AppError::not_found("Gate not found"))?;
        self.pause_cron(gate, pause);
        Ok(())
    }

    pub fn stop_all_cron(self: &Arc<Self>, minutes: u64) {
        tracing::info!("Stop all cron jobs for {minutes} minutes");
        for gate in self.all() {
            self.pause_cron(gate, Duration::from_secs(minutes * 60));
        }
    }

    fn pause_cron(self: &Arc<Self>, gate: Arc<Gate>, pause: Duration) {
        let replaced = gate.next_pause();
        gate.cron_on.send_replace(false);
        let manager = self.clone();
        tokio::spawn(async move {
            tokio::select! {
                () = replaced.cancelled() => {}
                () = tokio::time::sleep(pause) => manager.start_cron(&gate),
            }
        });
    }

    pub fn start_all_cron(self: &Arc<Self>) {
        tracing::info!("Start all cron jobs");
        for gate in self.all() {
            self.start_cron(&gate);
        }
    }

    fn start_cron(self: &Arc<Self>, gate: &Arc<Gate>) {
        gate.next_pause();
        gate.cron_on.send_replace(true);
        if !gate.cron_started.swap(true, Ordering::SeqCst) {
            tokio::spawn(self.clone().cron(gate.clone()));
        }
    }

    async fn cron(self: Arc<Self>, gate: Arc<Gate>) {
        let name = &gate.config.name;
        let mut cron_on = gate.cron_on.subscribe();
        let mut scan = self.scan.subscribe();
        let mut error_streak = 0;
        loop {
            tokio::select! {
                () = gate.closed.cancelled() => return,
                _ = cron_on.wait_for(|on| *on) => {}
            }
            let logged_in = gate.connected.load(Ordering::SeqCst) && !gate.connecting.load(Ordering::SeqCst);
            if !logged_in || gate.held().is_some() {
                // Asking the bank is pointless until the owner logs in, or harmful after a refusal.
                if !gate.sleep(Duration::from_secs(5)).await {
                    return;
                }
                continue;
            }
            let pause = match self.scan_gate(&gate).await {
                Ok(payments) => {
                    self.events.transfers_seen(&payments);
                    error_streak = 0;
                    let interval = scan.borrow_and_update().continuous_interval_in_sec;
                    Duration::from_secs_f64(interval.unwrap_or(gate.config.repeat_interval_in_sec))
                }
                Err(error) => {
                    error_streak += 1;
                    tracing::error!("[{name}] Scheduled scan failed ({error_streak}): {error}");
                    if error_streak > 5 {
                        error_streak = 0;
                        Duration::from_secs(5 * 60)
                    } else {
                        Duration::from_secs(10)
                    }
                }
            };
            tokio::select! {
                open = gate.sleep(pause) => if !open { return },
                Ok(()) = scan.changed() => {}
                // Paused or turned on again, which must not wait for the end of a long pause.
                Ok(()) = cron_on.changed() => {}
            }
        }
    }

    async fn warm_up(&self, gate: &Arc<Gate>) {
        let name = &gate.config.name;
        self.set_status(gate, GateState::Connecting, None);
        tracing::info!("[{name}] Logging in...");
        let login = async {
            gate.require_session()?;
            let context = self.context(gate).await?;
            if let Source::Bank(bank) = &gate.source {
                let mut bank = bank.lock().await;
                gate.check_ready()?;
                let result = gate.unless_closed(bank.prepare(&context)).await;
                self.check_login(gate, result)?;
            }
            Ok(())
        };
        match unless_panic(login, LOGIN_STOPPED).await {
            Ok(()) => {
                // Only a scan ends an outage: reading the history may still fail.
                self.set_status(gate, GateState::Ready, None);
                tracing::info!("[{name}] Early login succeeded");
            }
            Err(error) => {
                self.set_failed(gate, &error.message);
                tracing::error!("[{name}] Early login failed: {error}");
            }
        }
    }

    async fn context(&self, gate: &Gate) -> Result<GateContext> {
        Ok(GateContext {
            config: gate.config.clone(),
            settings: self.settings.clone(),
            captcha: self.captcha.clone(),
            proxy: self.proxies.get(gate.config.proxy.as_deref()).await?,
        })
    }

    fn add(&self, config: GateConfig) -> Option<Arc<Gate>> {
        let mut gates = self.gates.write().unwrap();
        gates.retain(|gate| {
            let replaced = gate.config.name == config.name;
            if replaced {
                gate.closed.cancel();
            }
            !replaced
        });
        let state = if config.enabled {
            GateState::Idle
        } else {
            GateState::Disabled
        };
        let name = config.name.clone();
        let mut names = self.names.lock().unwrap();
        if !names.contains(&name) {
            names.push(name.clone());
        }
        let gate = config.enabled.then(|| {
            let bank = create_bank(&config);
            let needs_owner = self.needs_owner(config.gate_type);
            Arc::new(Gate::new(config, bank, needs_owner))
        });
        gates.extend(gate.clone());
        // Some callers take the first bank when nobody names one, so a saved bank keeps its place.
        gates.sort_by_key(|gate| {
            let place = names.iter().position(|name| *name == gate.config.name);
            (gate.config.gate_type == GateType::Test, place)
        });
        self.statuses
            .lock()
            .unwrap()
            .insert(name, GateStatus::new(state, None));
        gate
    }

    fn all(&self) -> Vec<Arc<Gate>> {
        self.gates.read().unwrap().clone()
    }

    fn find(&self, name: &str) -> Option<Arc<Gate>> {
        let gates = self.gates.read().unwrap();
        gates.iter().find(|gate| gate.config.name == name).cloned()
    }

    /// False for a replaced gateway, which may still finish work under the same name.
    fn set_status(&self, gate: &Gate, state: GateState, message: Option<String>) -> bool {
        let mut statuses = self.statuses.lock().unwrap();
        let current = !gate.closed.is_cancelled();
        if current {
            statuses.insert(gate.config.name.clone(), GateStatus::new(state, message));
        }
        current
    }

    /// The bank answered, which ends an outage.
    fn set_ready(&self, gate: &Gate) {
        let name = &gate.config.name;
        if self.set_status(gate, GateState::Ready, None)
            && self.errors.lock().unwrap().remove(name) >= Some(OUTAGE)
        {
            self.events.gate_recovered(name);
        }
    }

    /// An error in the background, where nobody may see it: tells the owner once per outage, and
    /// once more when it turns out that only the owner can end it.
    fn set_failed(&self, gate: &Gate, message: &str) {
        if !self.set_status(gate, GateState::Error, Some(message.to_owned())) {
            return;
        }
        let more = if !gate.connected.load(Ordering::SeqCst) || gate.refused_for_good().is_some() {
            u32::MAX
        } else if gate.held().is_some() {
            OUTAGE
        } else {
            1
        };
        let name = &gate.config.name;
        let (before, now) = {
            let mut errors = self.errors.lock().unwrap();
            let count = errors.entry(name.clone()).or_default();
            let before = *count;
            *count = before.saturating_add(more);
            (before, *count)
        };
        if [OUTAGE, u32::MAX]
            .iter()
            .any(|&level| before < level && now >= level)
        {
            self.events.gate_failing(name, message);
        }
    }
}

/// A bug in one bank must not leave its gateway connecting or scanning forever.
async fn unless_panic<T>(work: impl Future<Output = Result<T>>, message: &str) -> Result<T> {
    let result = AssertUnwindSafe(work).catch_unwind().await;
    result.unwrap_or_else(|_| Err(AppError::internal(message)))
}

fn is_for_good(error: &anyhow::Error) -> bool {
    error
        .downcast_ref::<LoginRefused>()
        .is_some_and(|refused| refused.for_good)
}

/// Refuses two gateways with one name. Capitals do not count: Windows and macOS would keep the
/// browser of both in one folder.
pub fn check_unique_names(configs: &[GateConfig]) -> Result<()> {
    let mut names = std::collections::HashSet::new();
    let mut is_new = |config: &GateConfig| names.insert(config.name.to_lowercase());
    match configs.iter().find(|config| !is_new(config)) {
        Some(_) => Err(AppError::bad_request("Duplicate gateway name")),
        None => Ok(()),
    }
}

#[cfg(test)]
impl GateManager {
    /// Runs `bank` as a gateway, for tests of this module and of its callers.
    pub fn add_for_test(&self, config: GateConfig, bank: Box<dyn Bank>) {
        let needs_owner = self.needs_owner(config.gate_type);
        let gate = Gate::new(config, Some(bank), needs_owner);
        self.gates.write().unwrap().push(Arc::new(gate));
    }
}

#[cfg(test)]
mod tests {
    use super::super::login::ChallengeKind;
    use super::*;
    use async_trait::async_trait;
    use std::sync::atomic::AtomicUsize;

    #[derive(Default)]
    struct Log {
        seen: Mutex<Vec<Payment>>,
        failing: AtomicUsize,
        recovered: AtomicUsize,
    }
    impl Events for Log {
        fn transfers_seen(&self, payments: &[Payment]) -> bool {
            self.seen.lock().unwrap().extend_from_slice(payments);
            true
        }
        fn gate_failing(&self, _: &str, _: &str) {
            self.failing.fetch_add(1, Ordering::SeqCst);
        }
        fn gate_recovered(&self, _: &str) {
            self.recovered.fetch_add(1, Ordering::SeqCst);
        }
    }
    struct NoCaptcha;
    #[async_trait]
    impl CaptchaSolver for NoCaptcha {
        async fn solve(&self, _: &str) -> anyhow::Result<String> {
            anyhow::bail!("no captcha")
        }
    }

    fn manager(simulator: bool) -> (Arc<GateManager>, Arc<Log>) {
        let mut settings = Settings::for_embedding("config.yml".into());
        settings.simulator = simulator;
        settings.gateway_prelogin = false;
        let log = Arc::new(Log::default());
        let manager = GateManager::new(
            Arc::new(settings),
            Arc::new(NoCaptcha),
            Proxies::default(),
            log.clone(),
        );
        (manager, log)
    }

    /// Each scan takes a second; the first `failures` of them fail.
    struct SlowBank {
        scans: Arc<AtomicUsize>,
        failures: usize,
    }
    #[async_trait]
    impl Bank for SlowBank {
        async fn history(&mut self, _: &GateContext) -> anyhow::Result<Vec<Payment>> {
            tokio::time::sleep(Duration::from_secs(1)).await;
            if self.scans.fetch_add(1, Ordering::SeqCst) < self.failures {
                anyhow::bail!("bank is down");
            }
            Ok(vec![])
        }
    }

    #[tokio::test(start_paused = true)]
    async fn callers_share_a_running_scan() {
        let (manager, _) = manager(false);
        let scans = Arc::new(AtomicUsize::new(0));
        let bank = SlowBank {
            scans: scans.clone(),
            failures: 1,
        };
        manager.add_for_test(GateConfig::for_test(GateType::Vcbbank), Box::new(bank));

        let (a, b) = tokio::join!(manager.scan("gate_1"), manager.scan("gate_1"));
        assert_eq!(a.unwrap_err().message, "bank is down");
        assert_eq!(b.unwrap_err().message, "bank is down");
        assert_eq!(scans.load(Ordering::SeqCst), 1);
        let status = manager.status("gate_1");
        assert_eq!(
            (status.state, status.message.as_deref()),
            (GateState::Error, Some("bank is down"))
        );

        // Asking again at once does not bother the bank.
        assert_eq!(manager.scan("gate_1").await.unwrap_err().message, "bank is down");
        assert_eq!(scans.load(Ordering::SeqCst), 1);
        tokio::time::sleep(ERROR_PAUSE).await;

        // A caller that gives up does not stop the scan.
        let _ = tokio::time::timeout(Duration::from_millis(10), manager.scan("gate_1")).await;
        tokio::time::sleep(Duration::from_secs(2)).await;
        assert_eq!(scans.load(Ordering::SeqCst), 2);
        assert_eq!(manager.status("gate_1").state, GateState::Ready);
        assert!(manager.scan("nope").await.unwrap_err().is_not_found());
    }

    #[tokio::test(start_paused = true)]
    async fn scan_settings_apply_to_running_gateways() {
        let (manager, _) = manager(false);
        let scans = Arc::new(AtomicUsize::new(0));
        let bank = SlowBank {
            scans: scans.clone(),
            failures: 0,
        };
        manager.add_for_test(GateConfig::for_test(GateType::Vcbbank), Box::new(bank));
        let every = |seconds| ScanSettings {
            continuous: true,
            continuous_interval_in_sec: Some(seconds),
            ..manager.scan_settings()
        };
        let count = || scans.load(Ordering::SeqCst);

        manager.set_scan_settings(every(3600.0));
        tokio::time::sleep(Duration::from_secs(100)).await;
        assert_eq!(count(), 1);
        // Does not wait for the rest of the hour.
        manager.set_scan_settings(every(9.0));
        tokio::time::sleep(Duration::from_secs(100)).await;
        assert!((10..=12).contains(&count()), "{}", count());
        manager.set_scan_settings(ScanSettings {
            continuous: false,
            ..every(9.0)
        });
        tokio::time::sleep(Duration::from_secs(5)).await;
        let stopped_at = count();
        tokio::time::sleep(Duration::from_secs(100)).await;
        assert_eq!(count(), stopped_at);
    }

    #[tokio::test(start_paused = true)]
    async fn cron_reports_a_failing_gateway_and_its_recovery() {
        let (manager, log) = manager(false);
        let scans = Arc::new(AtomicUsize::new(0));
        let bank = SlowBank {
            scans: scans.clone(),
            failures: 6,
        };
        manager.add_for_test(GateConfig::for_test(GateType::Vcbbank), Box::new(bank));
        manager.start_all_cron();
        manager.start_all_cron(); // must not start a second loop

        tokio::time::sleep(Duration::from_secs(70)).await;
        assert_eq!(log.failing.load(Ordering::SeqCst), 1);
        assert_eq!(scans.load(Ordering::SeqCst), 6);
        tokio::time::sleep(Duration::from_secs(300)).await;
        assert_eq!(log.recovered.load(Ordering::SeqCst), 1);

        manager.stop_cron("gate_1", Duration::from_secs(1000)).unwrap();
        tokio::time::sleep(Duration::from_secs(20)).await;
        let paused_at = scans.load(Ordering::SeqCst);
        tokio::time::sleep(Duration::from_secs(900)).await;
        assert_eq!(scans.load(Ordering::SeqCst), paused_at);
        tokio::time::sleep(Duration::from_secs(120)).await;
        assert!(scans.load(Ordering::SeqCst) > paused_at);

        manager.close();
        tokio::time::sleep(Duration::from_secs(20)).await;
        let closed_at = scans.load(Ordering::SeqCst);
        tokio::time::sleep(Duration::from_secs(900)).await;
        assert_eq!(scans.load(Ordering::SeqCst), closed_at);
    }

    #[derive(Default)]
    struct OtpBank {
        logged_in: bool,
        keeps_session: bool,
        refuses: bool,
        scans: Arc<AtomicUsize>,
        logins: Arc<AtomicUsize>,
    }
    #[async_trait]
    impl Bank for OtpBank {
        async fn history(&mut self, _: &GateContext) -> anyhow::Result<Vec<Payment>> {
            if self.scans.fetch_add(1, Ordering::SeqCst) == 2 {
                self.logged_in = self.keeps_session;
                anyhow::bail!("session expired");
            }
            Ok(vec![])
        }
        fn has_session(&self) -> bool {
            self.logged_in
        }
        async fn login(&mut self, _: &GateContext, owner: &Owner) -> anyhow::Result<()> {
            self.logins.fetch_add(1, Ordering::SeqCst);
            if self.refuses {
                return Err(crate::gates::refused("Sai mật khẩu".into()));
            }
            let otp = owner.ask(ChallengeKind::Otp, "OTP?", None).await?;
            anyhow::ensure!(otp == "123456", "OTP sai");
            self.logged_in = true;
            Ok(())
        }
    }

    #[tokio::test(start_paused = true)]
    async fn interactive_login_waits_for_the_owner() {
        let (manager, log) = manager(false);
        let bank = OtpBank::default();
        let (scans, logins) = (bank.scans.clone(), bank.logins.clone());
        manager.add_for_test(GateConfig::for_test(GateType::Bidv), Box::new(bank));

        // Background work never logs in.
        assert_eq!(manager.scan("gate_1").await.unwrap_err().message, LOGIN_REQUIRED);
        assert_eq!(logins.load(Ordering::SeqCst), 0);

        let challenge = |manager: Arc<GateManager>| async move {
            manager.start_login("gate_1").unwrap();
            assert!(manager.start_login("gate_1").unwrap().connecting);
            tokio::time::sleep(Duration::from_millis(1)).await;
            manager.login_state("gate_1").unwrap().challenge.unwrap().id
        };
        let id = challenge(manager.clone()).await;
        assert_eq!(logins.load(Ordering::SeqCst), 1);
        // A scan during the login fails at once instead of waiting for the owner.
        assert_eq!(manager.scan("gate_1").await.unwrap_err().message, LOGIN_REQUIRED);
        assert!(!manager.answer_login("gate_1", "other", "123456").unwrap());
        assert!(manager.answer_login("gate_1", &id, "000000").unwrap());
        assert!(!manager.answer_login("gate_1", &id, "000000").unwrap());
        tokio::time::sleep(Duration::from_millis(1)).await;
        let state = manager.login_state("gate_1").unwrap();
        assert_eq!(state.error.as_deref(), Some("OTP sai"));
        assert!(!state.connecting && !state.connected && state.challenge.is_none());

        let id = challenge(manager.clone()).await;
        assert!(manager.answer_login("gate_1", &id, "123456").unwrap());
        tokio::time::sleep(Duration::from_millis(1)).await;
        assert!(manager.login_state("gate_1").unwrap().connected);
        // Kept alive every 2 minutes until the bank drops the session on scan 3.
        tokio::time::sleep(Duration::from_secs(3600)).await;
        assert_eq!(scans.load(Ordering::SeqCst), 3);
        assert_eq!(logins.load(Ordering::SeqCst), 2);
        assert!(!manager.login_state("gate_1").unwrap().connected);
        // Told when the login was missing and again when the bank dropped it.
        assert_eq!(log.failing.load(Ordering::SeqCst), 2);
        assert_eq!(log.recovered.load(Ordering::SeqCst), 1);

        // Continuous scans wait for the owner too.
        manager.start_all_cron();
        tokio::time::sleep(Duration::from_secs(3600)).await;
        assert_eq!(scans.load(Ordering::SeqCst), 3);
        assert_eq!(log.failing.load(Ordering::SeqCst), 2);
    }

    #[tokio::test(start_paused = true)]
    async fn saving_a_bank_does_not_end_its_outage() {
        let (manager, log) = manager(false);
        let counts = || {
            (
                log.failing.load(Ordering::SeqCst),
                log.recovered.load(Ordering::SeqCst),
            )
        };
        for (failures, expected) in [(9, (1, 0)), (9, (1, 0)), (0, (1, 1)), (9, (2, 1))] {
            manager.close();
            let bank = SlowBank {
                scans: Arc::default(),
                failures,
            };
            manager.add_for_test(GateConfig::for_test(GateType::Vcbbank), Box::new(bank));
            // A login alone does not show that the bank works again.
            manager.warm_up(&manager.find("gate_1").unwrap()).await;
            assert_eq!(manager.status("gate_1").state, GateState::Ready);
            assert_eq!(counts().1, if expected == (2, 1) { 1 } else { 0 });
            manager.start_all_cron();
            tokio::time::sleep(Duration::from_secs(80)).await;
            assert_eq!(counts(), expected, "{failures}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn the_owner_can_log_in_again_after_a_failed_scan() {
        let (manager, log) = manager(false);
        let bank = OtpBank {
            // The bank fails without saying that the session has ended.
            keeps_session: true,
            ..Default::default()
        };
        let (scans, logins) = (bank.scans.clone(), bank.logins.clone());
        manager.add_for_test(GateConfig::for_test(GateType::Bidv), Box::new(bank));
        let login = |otp: &'static str| {
            let manager = manager.clone();
            async move {
                assert!(manager.start_login("gate_1").unwrap().connecting);
                tokio::time::sleep(Duration::from_millis(1)).await;
                let id = manager.login_state("gate_1").unwrap().challenge.unwrap().id;
                assert!(manager.answer_login("gate_1", &id, otp).unwrap());
                tokio::time::sleep(Duration::from_millis(1)).await;
                manager.login_state("gate_1").unwrap()
            }
        };
        // The owner sees a mistyped code at once and needs no alert.
        assert!(!login("000000").await.connected);
        assert_eq!(manager.status("gate_1").state, GateState::Error);
        assert_eq!(log.failing.load(Ordering::SeqCst), 0);
        assert!(login("123456").await.connected);
        // While all is well, "Connect" does not ask for another code.
        assert!(!manager.start_login("gate_1").unwrap().connecting);
        assert_eq!(logins.load(Ordering::SeqCst), 2);

        scans.store(2, Ordering::SeqCst);
        assert_eq!(
            manager.scan("gate_1").await.unwrap_err().message,
            "session expired"
        );
        assert!(manager.login_state("gate_1").unwrap().connected);
        assert!(login("123456").await.connected);
        assert_eq!(logins.load(Ordering::SeqCst), 3);
        assert!(manager.scan("gate_1").await.is_ok());
    }

    /// ACB with a captcha service: scans log in, but the SafeKey of a new device needs the owner.
    #[derive(Default)]
    struct NewDevice {
        trusted: bool,
        logins: Arc<AtomicUsize>,
    }
    #[async_trait]
    impl Bank for NewDevice {
        async fn history(&mut self, _: &GateContext) -> anyhow::Result<Vec<Payment>> {
            self.logins.fetch_add(1, Ordering::SeqCst);
            if self.trusted {
                return Ok(vec![]);
            }
            Err(crate::gates::refused("new device".into()))
        }
        async fn login(&mut self, _: &GateContext, owner: &Owner) -> anyhow::Result<()> {
            let code = owner.ask(ChallengeKind::Otp, "SafeKey?", None).await?;
            anyhow::ensure!(code == "123456", "wrong SafeKey");
            self.trusted = true;
            Ok(())
        }
    }
    struct Service;
    #[async_trait]
    impl CaptchaSolver for Service {
        async fn solve(&self, _: &str) -> anyhow::Result<String> {
            Ok("1234".into())
        }
    }

    #[tokio::test(start_paused = true)]
    async fn the_owner_verifies_acb_although_a_service_reads_the_captcha() {
        let mut settings = Settings::for_embedding("config.yml".into());
        settings.gateway_prelogin = false;
        let log = Arc::new(Log::default());
        let manager = GateManager::new(
            Arc::new(settings),
            Arc::new(Service),
            Proxies::default(),
            log.clone(),
        );
        assert!(!manager.needs_owner(GateType::Acbbank));
        let bank = NewDevice::default();
        let logins = bank.logins.clone();
        manager.add_for_test(GateConfig::for_test(GateType::Acbbank), Box::new(bank));
        let login = |code: &'static str| {
            let manager = manager.clone();
            async move {
                assert!(manager.start_login("gate_1").unwrap().connecting);
                tokio::time::sleep(Duration::from_millis(1)).await;
                // Neither waits for the owner nor sends the password.
                assert_eq!(manager.scan("gate_1").await.unwrap_err().message, LOGIN_REQUIRED);
                let id = manager.login_state("gate_1").unwrap().challenge.unwrap().id;
                assert!(manager.answer_login("gate_1", &id, code).unwrap());
                tokio::time::sleep(Duration::from_millis(1)).await;
                manager.login_state("gate_1").unwrap()
            }
        };

        let error = manager.scan("gate_1").await.unwrap_err().message;
        assert!(error.starts_with("new device. Mypay waits"), "{error}");
        // A wrong code does not end the pause of the scans.
        assert_eq!(login("000000").await.error.as_deref(), Some("wrong SafeKey"));
        assert_eq!(manager.scan("gate_1").await.unwrap_err().message, error);
        assert_eq!(logins.load(Ordering::SeqCst), 1);

        let state = login("123456").await;
        assert!(state.connected && state.error.is_none());
        assert_eq!(manager.status("gate_1").state, GateState::Ready);
        assert!(manager.scan("gate_1").await.is_ok());
        assert_eq!(logins.load(Ordering::SeqCst), 2);
        // Scans that are off stay off.
        tokio::time::sleep(Duration::from_secs(3600)).await;
        assert_eq!(logins.load(Ordering::SeqCst), 2);

        manager.close();
        manager.add_for_test(
            GateConfig::for_test(GateType::Mbbank),
            Box::new(NewDevice::default()),
        );
        assert!(manager.start_login("gate_1").unwrap_err().is_not_found());
    }

    struct BrokenBank;
    #[async_trait]
    impl Bank for BrokenBank {
        async fn prepare(&mut self, _: &GateContext) -> anyhow::Result<()> {
            panic!("a bug")
        }
        async fn history(&mut self, _: &GateContext) -> anyhow::Result<Vec<Payment>> {
            Ok(vec![])
        }
        fn has_session(&self) -> bool {
            false
        }
        async fn login(&mut self, _: &GateContext, _: &Owner) -> anyhow::Result<()> {
            panic!("a bug")
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_bug_in_a_login_does_not_leave_it_connecting() {
        for gate_type in [GateType::Vcbbank, GateType::Bidv] {
            let (manager, _) = manager(false);
            manager.add_for_test(GateConfig::for_test(gate_type), Box::new(BrokenBank));
            if gate_type == GateType::Bidv {
                assert!(manager.start_login("gate_1").unwrap().connecting);
                tokio::time::sleep(Duration::from_millis(1)).await;
                let state = manager.login_state("gate_1").unwrap();
                assert!(!state.connecting);
                assert_eq!(state.error.as_deref(), Some(LOGIN_STOPPED));
            } else {
                manager.warm_up(&manager.find("gate_1").unwrap()).await;
            }
            let status = manager.status("gate_1");
            assert_eq!(
                (status.state, status.message.as_deref()),
                (GateState::Error, Some(LOGIN_STOPPED))
            );
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_session_stays_alive_after_a_second_login() {
        let (manager, _) = manager(false);
        let bank = OtpBank::default();
        let scans = bank.scans.clone();
        manager.add_for_test(GateConfig::for_test(GateType::Bidv), Box::new(bank));
        for expected in [3, 8] {
            manager.start_login("gate_1").unwrap();
            tokio::time::sleep(Duration::from_millis(1)).await;
            let id = manager.login_state("gate_1").unwrap().challenge.unwrap().id;
            assert!(manager.answer_login("gate_1", &id, "123456").unwrap());
            // The bank drops the first session on scan 3. The owner logs in before the next scan.
            tokio::time::sleep(KEEP_ALIVE * if expected == 3 { 3 } else { 5 }).await;
            tokio::time::sleep(Duration::from_secs(1)).await;
            assert_eq!(scans.load(Ordering::SeqCst), expected);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn the_owner_cannot_repeat_a_refused_password_either() {
        let (manager, _) = manager(false);
        let bank = OtpBank {
            refuses: true,
            ..Default::default()
        };
        let logins = bank.logins.clone();
        manager.add_for_test(GateConfig::for_test(GateType::Bidv), Box::new(bank));
        for _ in 0..3 {
            manager.start_login("gate_1").unwrap();
            tokio::time::sleep(Duration::from_secs(60)).await;
            let state = manager.login_state("gate_1").unwrap();
            assert!(!state.connecting);
            assert!(state.error.unwrap().starts_with("Sai mật khẩu. Mypay stopped"));
        }
        assert_eq!(logins.load(Ordering::SeqCst), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn removing_a_bank_ends_its_login() {
        let (manager, _) = manager(false);
        let bank = OtpBank::default();
        let logins = bank.logins.clone();
        manager.add_for_test(GateConfig::for_test(GateType::Bidv), Box::new(bank));
        manager.start_login("gate_1").unwrap();
        tokio::time::sleep(Duration::from_millis(1)).await;
        manager.close();
        drop(manager);
        tokio::time::sleep(Duration::from_millis(1)).await;
        // Nothing holds the bank any more, although nobody answered.
        assert_eq!(Arc::strong_count(&logins), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn the_newest_pause_counts() {
        let (manager, _) = manager(false);
        let scans = Arc::new(AtomicUsize::new(0));
        let bank = SlowBank {
            scans: scans.clone(),
            failures: 0,
        };
        manager.add_for_test(GateConfig::for_test(GateType::Vcbbank), Box::new(bank));
        let continuous = |on| {
            let scan = manager.scan_settings();
            manager.set_scan_settings(ScanSettings {
                continuous: on,
                ..scan
            });
        };
        continuous(true);
        let stop = |seconds| manager.stop_cron("gate_1", Duration::from_secs(seconds)).unwrap();
        let scans_within = |seconds| {
            let scans = scans.clone();
            async move {
                // A scan may still be running.
                tokio::time::sleep(Duration::from_secs(5)).await;
                let before = scans.load(Ordering::SeqCst);
                tokio::time::sleep(Duration::from_secs(seconds)).await;
                scans.load(Ordering::SeqCst) - before
            }
        };
        stop(10);
        stop(1000);
        assert_eq!(scans_within(900).await, 0);
        stop(10);
        assert!(scans_within(100).await > 0);
        manager.stop_all_cron(60);
        // The owner turns continuous scans off, which must outlast the pause.
        continuous(false);
        assert_eq!(scans_within(7200).await, 0);
    }

    #[tokio::test(start_paused = true)]
    async fn an_unanswered_login_times_out() {
        let (manager, _) = manager(false);
        manager.add_for_test(GateConfig::for_test(GateType::Ocb), Box::<OtpBank>::default());
        manager.start_login("gate_1").unwrap();
        tokio::time::sleep(Duration::from_secs(181)).await;
        let state = manager.login_state("gate_1").unwrap();
        assert_eq!(
            state.error.as_deref(),
            Some("Timed out waiting for the code, connect again")
        );
    }

    #[tokio::test]
    async fn simulator_publishes_like_a_real_bank() {
        let (manager, log) = manager(true);
        manager.start(vec![]);
        let payment = manager.simulate_payment(Some(50_000), " PAY123 ").unwrap();
        assert_eq!(payment.content, "PAY123");
        assert_eq!(*log.seen.lock().unwrap(), vec![payment.clone()]);
        assert_eq!(*manager.scan("test_bank").await.unwrap(), vec![payment]);
        assert_eq!(manager.targets()[0].bank_id, "TEST");
        assert!(manager.simulate_payment(Some(0), "x").is_err());
        assert!(manager.simulate_payment(None, "x").is_err());
        assert!(manager.simulate_payment(Some(1), &"x".repeat(201)).is_err());

        // A real bank keeps its name; the simulator stays off.
        let (both, _) = super::tests::manager(true);
        let mut config = GateConfig::for_test(GateType::Vcbbank);
        config.name = "TEST_BANK".into();
        both.start(vec![config]);
        assert_eq!(
            (both.targets().len(), &both.targets()[0].bank_id[..]),
            (1, "970436")
        );
        both.close();

        let (real, _) = super::tests::manager(false);
        real.start(vec![]);
        assert!(real.simulate_payment(Some(1), "x").unwrap_err().is_not_found());

        // Turned on and off without a restart.
        real.set_simulator(true).unwrap();
        real.simulate_payment(Some(1), "x").unwrap();
        real.set_simulator(false).unwrap();
        assert!(!real.is_simulator_on() && real.targets().is_empty());
        let mut config = GateConfig::for_test(GateType::Vcbbank);
        config.name = "TEST_BANK".into();
        real.add_for_test(config, Box::<OtpBank>::default());
        assert!(real.set_simulator(true).is_err());
        assert_eq!(real.targets()[0].bank_id, "970436");
    }

    #[tokio::test]
    async fn a_disabled_gateway_is_removed() {
        let (manager, _) = manager(false);
        manager.add_for_test(GateConfig::for_test(GateType::Vcbbank), Box::<OtpBank>::default());
        assert_eq!(manager.targets()[0].bank_id, "970436");
        let mut config = GateConfig::for_test(GateType::Vcbbank);
        config.enabled = false;
        manager.apply(config);
        assert!(manager.targets().is_empty());
        assert_eq!(manager.status("gate_1").state, GateState::Disabled);
        assert!(manager.start_login("gate_1").is_err());
    }

    /// Refuses the first `refusals` logins with that reason; then reports money in and out.
    struct RefusingBank {
        reason: &'static str,
        refusals: usize,
        logins: Arc<AtomicUsize>,
    }
    #[async_trait]
    impl Bank for RefusingBank {
        async fn prepare(&mut self, _: &GateContext) -> anyhow::Result<()> {
            self.logins.fetch_add(1, Ordering::SeqCst);
            tokio::time::sleep(Duration::from_secs(1)).await;
            Err(crate::gates::refused(self.reason.into()))
        }
        async fn history(&mut self, _: &GateContext) -> anyhow::Result<Vec<Payment>> {
            if self.logins.fetch_add(1, Ordering::SeqCst) < self.refusals {
                return Err(crate::gates::refused(self.reason.into()));
            }
            let payment = |amount: i64| Payment {
                transaction_id: amount.to_string(),
                content: String::new(),
                amount,
                date: Utc::now(),
                gate: GateType::Vcbbank,
                account_receiver: "1".into(),
            };
            Ok(vec![payment(0), payment(5000), payment(-5000)])
        }
    }
    fn refusing(reason: &'static str, refusals: usize) -> (Arc<GateManager>, Arc<Log>, Arc<AtomicUsize>) {
        let (manager, log) = manager(false);
        let logins = Arc::new(AtomicUsize::new(0));
        let bank = RefusingBank {
            reason,
            refusals,
            logins: logins.clone(),
        };
        manager.add_for_test(GateConfig::for_test(GateType::Vcbbank), Box::new(bank));
        manager.start_all_cron();
        (manager, log, logins)
    }

    #[tokio::test(start_paused = true)]
    async fn a_wrong_bank_password_is_sent_only_once() {
        let (manager, log, logins) = refusing("Sai mật khẩu.", usize::MAX);
        tokio::time::sleep(Duration::from_secs(24 * 3600)).await;
        let error = manager.scan("gate_1").await.unwrap_err();
        assert!(error
            .message
            .starts_with("Sai mật khẩu. Mypay stopped logging in"));
        assert_eq!(logins.load(Ordering::SeqCst), 1);
        assert_eq!(log.failing.load(Ordering::SeqCst), 1);
        let status = manager.status("gate_1");
        assert_eq!(
            (status.state, status.message),
            (GateState::Error, Some(error.message))
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_scan_that_waited_for_a_refused_login_does_not_repeat_it() {
        let (manager, _) = manager(false);
        let logins = Arc::new(AtomicUsize::new(0));
        let bank = RefusingBank {
            reason: "Sai mật khẩu",
            refusals: usize::MAX,
            logins: logins.clone(),
        };
        manager.add_for_test(GateConfig::for_test(GateType::Vcbbank), Box::new(bank));
        let gate = manager.find("gate_1").unwrap();
        let (_, scan) = tokio::join!(manager.warm_up(&gate), async {
            tokio::time::sleep(Duration::from_millis(100)).await;
            manager.scan("gate_1").await
        });
        assert!(scan.unwrap_err().message.starts_with("Sai mật khẩu"));
        assert_eq!(logins.load(Ordering::SeqCst), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn an_unclear_refusal_is_repeated_less_and_less_often() {
        let (manager, log, logins) = refusing("Hệ thống đang bảo trì", 3);
        for (minutes, expected) in [(4, 1), (2, 2), (28, 2), (3, 3), (115, 3), (10, 4)] {
            tokio::time::sleep(Duration::from_secs(minutes * 60)).await;
            assert_eq!(logins.load(Ordering::SeqCst).min(4), expected);
        }
        assert_eq!(manager.status("gate_1").state, GateState::Ready);
        assert_eq!(log.failing.load(Ordering::SeqCst), 1);
        assert_eq!(log.recovered.load(Ordering::SeqCst), 1);
        // Money going out is not a payment.
        let found = manager.scan("gate_1").await.unwrap();
        assert_eq!(found.iter().map(|p| p.amount).collect::<Vec<_>>(), [5000]);
        let seen = log.seen.lock().unwrap();
        assert!(!seen.is_empty() && seen.iter().all(|p| p.amount == 5000));
    }

    #[tokio::test(start_paused = true)]
    async fn a_wrong_password_is_not_sent_again_after_a_restart() {
        let db = Arc::new(crate::db::Db::in_memory().unwrap());
        struct Remembers(Arc<crate::db::Db>);
        impl Events for Remembers {
            fn transfers_seen(&self, _: &[Payment]) -> bool {
                true
            }
            fn login_refused(&self, name: &str, refusal: Option<(&str, &str)>) {
                self.0.set_refusal(name, refusal).unwrap();
            }
            fn refused_before(&self, name: &str, details: &str) -> Option<String> {
                self.0.refusal(name, details).unwrap()
            }
        }
        let new_manager = || {
            let settings = Settings::for_embedding("config.yml".into());
            let events = Arc::new(Remembers(db.clone()));
            GateManager::new(
                Arc::new(settings),
                Arc::new(NoCaptcha),
                Proxies::default(),
                events,
            )
        };
        let config = || GateConfig::for_test(GateType::Vcbbank);
        let bank = RefusingBank {
            reason: "Sai mật khẩu",
            refusals: usize::MAX,
            logins: Arc::default(),
        };
        let first = new_manager();
        first.add_for_test(config(), Box::new(bank));
        let refused = first.scan("gate_1").await.unwrap_err().message;
        first.close();

        let held = |manager: &GateManager| {
            let gate = manager.find("gate_1").unwrap();
            gate.refused_for_good()
        };
        let restarted = new_manager();
        restarted.start(vec![config()]);
        assert_eq!(restarted.scan("gate_1").await.unwrap_err().message, refused);
        assert_eq!(restarted.status("gate_1").state, GateState::Error);
        // Details corrected in config.yml by hand, or saved again on the dashboard.
        let edited = new_manager();
        let mut other = config();
        other.password = Some("another".into());
        edited.start(vec![other]);
        assert_eq!(held(&edited), None);
        restarted.apply(config());
        assert_eq!(held(&restarted), None);
        let again = new_manager();
        again.start(vec![config()]);
        assert_eq!(held(&again), None);
        for manager in [edited, restarted, again] {
            manager.close();
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_bank_that_needs_its_owner_shows_the_refusal_after_a_restart() {
        struct Refused;
        impl Events for Refused {
            fn transfers_seen(&self, _: &[Payment]) -> bool {
                true
            }
            fn refused_before(&self, _: &str, _: &str) -> Option<String> {
                Some("wrong password".into())
            }
        }
        let settings = Settings {
            gateway_prelogin: true,
            ..Settings::for_embedding("config.yml".into())
        };
        let manager = GateManager::new(
            Arc::new(settings),
            Arc::new(NoCaptcha),
            Proxies::default(),
            Arc::new(Refused),
        );
        manager.start(vec![GateConfig::for_test(GateType::Vietinbank)]);
        tokio::time::sleep(Duration::from_secs(60)).await;
        assert_eq!(
            manager.status("gate_1").message.as_deref(),
            Some("wrong password")
        );
        manager.close();
    }

    #[tokio::test(start_paused = true)]
    async fn a_pause_during_the_first_login_counts() {
        struct SlowLogin(Arc<AtomicUsize>);
        #[async_trait]
        impl Bank for SlowLogin {
            async fn prepare(&mut self, _: &GateContext) -> anyhow::Result<()> {
                tokio::time::sleep(Duration::from_secs(100)).await;
                Ok(())
            }
            async fn history(&mut self, _: &GateContext) -> anyhow::Result<Vec<Payment>> {
                self.0.fetch_add(1, Ordering::SeqCst);
                Ok(vec![])
            }
        }
        let settings = Settings {
            gateway_prelogin: true,
            gateway_auto_cron: true,
            ..Settings::for_embedding("config.yml".into())
        };
        let manager = GateManager::new(
            Arc::new(settings),
            Arc::new(NoCaptcha),
            Proxies::default(),
            Arc::new(Log::default()),
        );
        let scans = Arc::new(AtomicUsize::new(0));
        manager.add_for_test(
            GateConfig::for_test(GateType::Vcbbank),
            Box::new(SlowLogin(scans.clone())),
        );
        manager.launch(manager.find("gate_1").unwrap());
        tokio::time::sleep(Duration::from_secs(10)).await;
        manager.stop_cron("gate_1", Duration::from_secs(3600)).unwrap();
        tokio::time::sleep(Duration::from_secs(3000)).await;
        assert_eq!(scans.load(Ordering::SeqCst), 0);
        tokio::time::sleep(Duration::from_secs(1000)).await;
        assert!(scans.load(Ordering::SeqCst) > 0);
        manager.close();
    }

    /// Never reads the history, keeps its session for `sessions` scans, and asks for a code.
    struct DownBank {
        sessions: usize,
        scans: usize,
    }
    #[async_trait]
    impl Bank for DownBank {
        async fn history(&mut self, _: &GateContext) -> anyhow::Result<Vec<Payment>> {
            tokio::time::sleep(Duration::from_secs(1)).await;
            self.scans += 1;
            assert!(self.scans != 100, "a bug");
            anyhow::bail!("bank is down")
        }
        fn has_session(&self) -> bool {
            self.scans < self.sessions
        }
        async fn login(&mut self, _: &GateContext, owner: &Owner) -> anyhow::Result<()> {
            let code = owner.ask(ChallengeKind::Otp, "OTP?", None).await?;
            anyhow::bail!("OTP {code} sai")
        }
    }
    fn down(gate_type: GateType, sessions: usize, scans: usize) -> (Arc<GateManager>, Arc<Log>) {
        let (manager, log) = manager(false);
        manager.add_for_test(
            GateConfig::for_test(gate_type),
            Box::new(DownBank { sessions, scans }),
        );
        manager
            .find("gate_1")
            .unwrap()
            .connected
            .store(true, Ordering::SeqCst);
        (manager, log)
    }

    #[tokio::test(start_paused = true)]
    async fn a_scan_that_ends_during_a_login_does_not_end_the_login() {
        let (manager, _) = down(GateType::Bidv, usize::MAX, 0);
        assert!(manager.scan("gate_1").await.is_err());
        tokio::time::sleep(ERROR_PAUSE).await;
        let running = manager.scan_gate(&manager.find("gate_1").unwrap());
        tokio::time::sleep(Duration::from_millis(1)).await;
        assert!(manager.start_login("gate_1").unwrap().connecting);
        assert_eq!(running.await.unwrap_err().message, "bank is down");
        tokio::time::sleep(Duration::from_secs(1)).await;
        let state = manager.login_state("gate_1").unwrap();
        assert!(state.connecting && !state.connected);
        assert_eq!(manager.status("gate_1").state, GateState::Connecting);
        // Others hear at once that the owner is logging in.
        assert_eq!(manager.scan("gate_1").await.unwrap_err().message, LOGIN_REQUIRED);

        // A login that failed does not count as one that worked.
        assert!(manager
            .answer_login("gate_1", &state.challenge.unwrap().id, "1")
            .unwrap());
        tokio::time::sleep(Duration::from_secs(1)).await;
        let state = manager.login_state("gate_1").unwrap();
        assert_eq!(state.error.as_deref(), Some("OTP 1 sai"));
        assert!(manager.start_login("gate_1").unwrap().connecting);
    }

    #[tokio::test(start_paused = true)]
    async fn the_owner_hears_that_a_login_is_needed_after_an_outage() {
        let (manager, log) = down(GateType::Bidv, 7, 0);
        for told in [0, 0, 0, 0, 0, 1, 2, 2] {
            assert!(manager.scan("gate_1").await.is_err());
            assert_eq!(log.failing.load(Ordering::SeqCst), told);
            tokio::time::sleep(ERROR_PAUSE).await;
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_bug_in_a_scan_is_an_error_like_any_other() {
        let (manager, _) = down(GateType::Vcbbank, usize::MAX, 99);
        for _ in 0..2 {
            // The second one comes too soon and does not reach the bank.
            assert_eq!(manager.scan("gate_1").await.unwrap_err().message, SCAN_STOPPED);
        }
        tokio::time::sleep(ERROR_PAUSE).await;
        assert_eq!(manager.scan("gate_1").await.unwrap_err().message, "bank is down");
    }

    #[tokio::test(start_paused = true)]
    async fn scans_turned_on_again_do_not_wait_for_a_long_pause() {
        let (manager, _) = down(GateType::Vcbbank, usize::MAX, 0);
        manager.start_all_cron();
        // Six errors in a row: the next scan comes after five minutes.
        tokio::time::sleep(Duration::from_secs(80)).await;
        manager.stop_all_cron(60);
        manager.start_all_cron();
        let before = manager.status("gate_1").updated_at;
        tokio::time::sleep(Duration::from_secs(2)).await;
        assert_ne!(manager.status("gate_1").updated_at, before);
    }

    #[tokio::test]
    async fn a_saved_bank_keeps_its_place() {
        let (manager, _) = manager(true);
        manager.start(vec![]);
        let save = |name: &str, enabled| {
            let mut config = GateConfig::for_test(GateType::Vcbbank);
            config.name = name.into();
            config.enabled = enabled;
            manager.apply(config);
        };
        for (name, enabled) in [("shop", true), ("own", true), ("shop", false), ("shop", true)] {
            save(name, enabled);
        }
        let targets = manager.targets();
        let names: Vec<_> = targets.iter().map(|target| &target.gateway_name[..]).collect();
        assert_eq!(names, ["shop", "own", "test_bank"]);
    }
}
