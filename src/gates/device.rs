//! Finds the id of a browser the bank trusts. The owner logs in to the bank in a window that
//! Mypay opens, instead of copying the id from the developer tools.
use crate::browser::Tab;
use crate::error::{AppError, Result};
use crate::settings::random_hex;
use crate::types::GateType;
use anyhow::{bail, ensure};
use serde::Serialize;
use serde_json::json;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::time::{sleep, timeout, Instant};
use tokio_util::sync::CancellationToken;

/// The window closes by itself after this.
const LIMIT: Duration = Duration::from_secs(15 * 60);

/// Login page and a script that returns the id, or an empty text while there is none.
fn login_page(gate_type: GateType) -> Option<(&'static str, &'static str)> {
    match gate_type {
        GateType::Tpbank => Some((
            "https://ebank.tpb.vn/retail/vX/",
            "Promise.resolve(localStorage.deviceId || '')",
        )),
        // The library with which the page itself makes the id. It gives the same one every time.
        GateType::Vcbbank => Some((
            "https://vcbdigibank.vietcombank.com.vn/auth",
            "(async () => {
                try {
                    let load;
                    window.webpackChunkremotes_authentication.push([[Date.now()], {}, (r) => { load = r; }]);
                    await Promise.all([load.e(4742), load.e(5540)]);
                    const fingerprint = await load(65540).load({ monitoring: false });
                    return (await fingerprint.get({})).visitorId || '';
                } catch {
                    return '';
                }
            })()",
        )),
        _ => None,
    }
}

#[derive(Clone)]
pub struct Device {
    pub id: String,
    pub user_agent: String,
}

/// What the dashboard sees. The id itself stays on the server.
#[derive(Debug, PartialEq, Serialize)]
pub struct DeviceState {
    /// Tells the window of one dashboard page from that of another.
    pub id: String,
    pub open: bool,
    pub found: bool,
    pub error: Option<String>,
}

#[derive(Default)]
struct Search {
    id: String,
    gate_type: Option<GateType>,
    open: bool,
    device: Option<Device>,
    error: Option<String>,
    closed: CancellationToken,
}

/// One window at a time.
#[derive(Default)]
pub struct DeviceFinder(Arc<Mutex<Search>>);

impl DeviceFinder {
    pub fn start(&self, gate_type: GateType) -> Result<DeviceState> {
        let (url, script) = login_page(gate_type)
            .ok_or_else(|| AppError::bad_request("This bank does not need a Device ID"))?;
        let has_screen = !cfg!(target_os = "linux")
            || ["DISPLAY", "WAYLAND_DISPLAY"]
                .iter()
                .any(|key| std::env::var_os(key).is_some_and(|value| !value.is_empty()));
        if !has_screen {
            return Err(AppError::bad_request(
                "Mypay runs without a screen (Docker or a server), so it cannot open a window. Get the Device ID by hand, as described below",
            ));
        }
        self.open(gate_type, url.into(), script, false);
        Ok(self.state())
    }

    fn open(&self, gate_type: GateType, url: String, script: &'static str, headless: bool) {
        let closed = CancellationToken::new();
        {
            let mut search = self.0.lock().unwrap();
            search.closed.cancel();
            *search = Search {
                id: random_hex(8),
                gate_type: Some(gate_type),
                open: true,
                closed: closed.clone(),
                ..Default::default()
            };
        }
        let search = self.0.clone();
        tokio::spawn(async move {
            // A window that was replaced or closed meanwhile must not change the new search.
            let update = |change: &dyn Fn(&mut Search)| {
                let mut search = search.lock().unwrap();
                if !closed.is_cancelled() {
                    change(&mut search);
                }
            };
            let result = tokio::select! {
                () = closed.cancelled() => return,
                result = watch(&url, script, headless, |device| {
                    update(&|search| search.device = Some(device.clone()));
                }) => result,
            };
            update(&|search| {
                search.open = false;
                if let (Err(error), None) = (&result, &search.device) {
                    search.error = Some(error.to_string());
                }
            });
        });
    }

    pub fn state(&self) -> DeviceState {
        let search = self.0.lock().unwrap();
        DeviceState {
            id: search.id.clone(),
            open: search.open,
            found: search.device.is_some(),
            error: search.error.clone(),
        }
    }

    pub fn found(&self, id: &str, gate_type: GateType) -> Result<Device> {
        let search = self.0.lock().unwrap();
        let device = search
            .device
            .clone()
            .filter(|_| search.id == id && search.gate_type == Some(gate_type));
        device.ok_or_else(|| {
            AppError::bad_request("There is no Device ID yet: log in to the bank in the window Mypay opened")
        })
    }

    /// As if the owner had logged in, without a window.
    #[cfg(test)]
    pub fn find_for_test(&self, gate_type: GateType, device: Device) -> String {
        let id = random_hex(8);
        *self.0.lock().unwrap() = Search {
            id: id.clone(),
            gate_type: Some(gate_type),
            device: Some(device),
            ..Default::default()
        };
        id
    }

    /// Closes this window and forgets what it found. False when another one took its place.
    pub fn close(&self, id: &str) -> bool {
        let mut search = self.0.lock().unwrap();
        if search.id != id {
            return false;
        }
        search.closed.cancel();
        *search = Search::default();
        true
    }
}

async fn watch(url: &str, script: &str, headless: bool, found: impl Fn(Device)) -> anyhow::Result<()> {
    // The owner may open another site in the window, which must not choose the id.
    let origin = json!(url::Url::parse(url)?.origin().ascii_serialization());
    let script = format!("location.origin === {origin} ? {script} : Promise.resolve('')");
    let tab = Tab::window(headless).await?;
    tab.goto(url, 60).await?;
    let deadline = Instant::now() + LIMIT;
    let mut id = String::new();
    let mut failures = 0;
    while Instant::now() < deadline {
        // Fails while a page loads, and for good once the owner has closed the window.
        match timeout(Duration::from_secs(20), tab.eval_async(&script)).await {
            Ok(Ok(value)) => {
                failures = 0;
                let value = value.as_str().unwrap_or_default();
                if !value.is_empty() && value != id {
                    ensure!(value.len() <= 200, "The bank page gave a wrong Device ID");
                    let user_agent = tab.eval("navigator.userAgent").await?;
                    id = value.into();
                    found(Device {
                        id: id.clone(),
                        user_agent: user_agent.as_str().unwrap_or_default().into(),
                    });
                }
            }
            _ => failures += 1,
        }
        if failures == 5 {
            bail!("The window was closed before Mypay found the Device ID");
        }
        sleep(Duration::from_secs(1)).await;
    }
    bail!("No Device ID was found within 15 minutes, try again")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::browser::tests::serve;
    use axum::{response::Html, routing::get, Router};

    #[tokio::test]
    async fn finds_the_id_after_the_login() {
        let page = "<script>setTimeout(()=>{localStorage.deviceId='trusted-1'},1500)</script>";
        let url = serve(Router::new().route("/", get(move || async move { Html(page) }))).await;
        let finder = DeviceFinder::default();
        let script = login_page(GateType::Tpbank).unwrap().1;
        finder.open(GateType::Tpbank, url, script, true);
        let id = finder.state().id;
        assert!(finder.found(&id, GateType::Tpbank).is_err());
        let wait = async {
            while !finder.state().found {
                assert_eq!(finder.state().error, None);
                sleep(Duration::from_millis(100)).await;
            }
        };
        timeout(Duration::from_secs(40), wait).await.unwrap();
        let device = finder.found(&id, GateType::Tpbank).unwrap();
        assert_eq!(device.id, "trusted-1");
        assert!(device.user_agent.contains("Chrome/"), "{}", device.user_agent);
        // Never given to another bank.
        assert!(finder.found(&id, GateType::Vcbbank).is_err());
        // Nor to another page of the dashboard, which cannot close the window either.
        assert!(finder.found("other", GateType::Tpbank).is_err());
        assert!(!finder.close("other") && finder.found(&id, GateType::Tpbank).is_ok());
        assert!(finder.close(&id));
        assert!(finder.found(&id, GateType::Tpbank).is_err());
        assert!(!finder.state().open);
        assert!(finder.start(GateType::Bidv).is_err());
    }

    #[tokio::test]
    async fn another_site_in_the_window_cannot_choose_the_id() {
        let page = "<script>localStorage.deviceId='planted'</script>";
        let other = serve(Router::new().route("/", get(move || async move { Html(page) }))).await;
        let moved = Html(format!("<script>location.href={}</script>", json!(other)));
        let url = serve(Router::new().route("/", get(move || async move { moved }))).await;
        let finder = DeviceFinder::default();
        finder.open(
            GateType::Tpbank,
            url,
            login_page(GateType::Tpbank).unwrap().1,
            true,
        );
        sleep(Duration::from_secs(6)).await;
        let state = finder.state();
        assert!(state.open && !state.found, "{state:?}");
    }
}
