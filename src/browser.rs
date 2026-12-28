//! Drives a real Chromium for the banks whose login page needs one.
use crate::{gates::GateContext, proxy::ProxyConfig, types::GateType};
use anyhow::{anyhow, bail, ensure, Context, Result};
use chromiumoxide::{
    auth::Credentials,
    cdp::{
        browser_protocol::{emulation, fetch, input, network},
        js_protocol::runtime,
    },
    handler::viewport::Viewport,
    Browser, BrowserConfig, Page,
};
use futures::StreamExt;
use serde_json::{json, Value};
use std::{
    collections::BTreeSet,
    env, fs,
    future::Future,
    path::{Path, PathBuf},
    sync::{Mutex, Once},
    thread,
    time::Duration,
};
use tokio::{
    runtime::{Handle, RuntimeFlavor},
    sync::oneshot,
    time::{sleep, timeout},
};

pub(crate) const ACB_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/145.0.0.0 Safari/537.36";
const WAIT: Duration = Duration::from_secs(30);

fn executable() -> Result<PathBuf> {
    let mut paths: Vec<_> = env::var_os("CHROME_PATH")
        .map(PathBuf::from)
        .into_iter()
        .collect();
    for root in ["PROGRAMFILES", "PROGRAMFILES(X86)", "LOCALAPPDATA"]
        .iter()
        .filter_map(env::var_os)
    {
        for name in [
            "Google/Chrome/Application/chrome.exe",
            "Microsoft/Edge/Application/msedge.exe",
            "Chromium/Application/chrome.exe",
        ] {
            paths.push(PathBuf::from(&root).join(name));
        }
    }
    paths.extend(
        [
            "/usr/bin/chromium",
            "/usr/bin/chromium-browser",
            "/usr/bin/google-chrome",
            "/usr/bin/google-chrome-stable",
            "/usr/bin/microsoft-edge",
            "/usr/bin/microsoft-edge-stable",
            "/snap/bin/chromium",
            "/usr/local/bin/chromium",
            "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
            "/Applications/Chromium.app/Contents/MacOS/Chromium",
            "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
        ]
        .map(PathBuf::from),
    );
    paths.into_iter().find(|p| p.is_file()).context(
        "Chromium, Chrome or Edge was not found. Install a browser or set CHROME_PATH to its executable.",
    )
}

/// Profiles in use: Chrome cannot share one, and a replaced gateway needs a moment to close its own.
static IN_USE: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());

fn temporary_folder() -> PathBuf {
    static CLEANED: Once = Once::new();
    CLEANED.call_once(|| remove_leftovers(&env::temp_dir()));
    env::temp_dir().join(format!("mypay-{}", uuid::Uuid::new_v4()))
}

/// A crash or a power cut leaves folders behind, with the cookies of a bank in them.
fn remove_leftovers(folder: &Path) {
    const DAY: Duration = Duration::from_secs(24 * 60 * 60);
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let id = name.to_str().and_then(|name| name.strip_prefix("mypay-"));
        let age = entry.metadata().ok().filter(|data| data.is_dir());
        let age = age.and_then(|data| data.modified().ok()?.elapsed().ok());
        if id.is_some_and(|id| uuid::Uuid::parse_str(id).is_ok()) && age.is_some_and(|age| age > DAY) {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

struct Profile {
    path: PathBuf,
    temporary: bool,
}
/// A folder for this account only: the sessions of the banks are in it.
pub(crate) fn create_private(folder: &Path, recursive: bool) -> std::io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.recursive(recursive).create(folder)
}

/// Google Chrome asks Google whether a password it saw has leaked. If so, a box of its own opens,
/// and the page no longer gets any click.
fn turn_off_leak_check(profile: &Path) -> std::io::Result<()> {
    let folder = profile.join("Default");
    let file = folder.join("Preferences");
    let mut settings: Value = fs::read(&file)
        .ok()
        .and_then(|text| serde_json::from_slice(&text).ok())
        .filter(|settings: &Value| settings["profile"].is_object())
        .unwrap_or_else(|| json!({ "profile": {} }));
    let leak_check = &mut settings["profile"]["password_manager_leak_detection"];
    if *leak_check == false {
        return Ok(());
    }
    *leak_check = false.into();
    fs::create_dir_all(&folder)?;
    fs::write(file, settings.to_string())
}

impl Profile {
    /// None while another browser uses the profile.
    fn new(cx: &GateContext) -> Result<Option<Self>> {
        let name = &cx.config.name;
        ensure!(
            !name.contains(['/', '\\', '\0', ':']),
            "Gateway name is not valid for a browser folder"
        );
        let (path, temporary) = match cx.config.gate_type {
            GateType::Acbbank => (cx.settings.browser_data_dir.join(format!("acb-{name}")), false),
            GateType::Techcombank => (
                cx.settings.browser_data_dir.join(format!("techcombank-{name}")),
                false,
            ),
            _ => (temporary_folder(), true),
        };
        Self::claim(path, temporary)
    }

    fn claim(path: PathBuf, temporary: bool) -> Result<Option<Self>> {
        if !IN_USE.lock().unwrap().insert(path.clone()) {
            return Ok(None);
        }
        let profile = Self { path, temporary };
        let path = &profile.path;
        create_private(path, !temporary)?;
        ensure!(!path.is_symlink(), "Invalid browser folder");
        turn_off_leak_check(path)?;
        #[cfg(target_os = "linux")]
        {
            let lock = path.join("SingletonLock");
            if let (Ok(target), Ok(host)) = (
                fs::read_link(&lock),
                fs::read_to_string("/proc/sys/kernel/hostname"),
            ) {
                if let Some((owner, pid)) = target.to_str().and_then(|s| s.rsplit_once('-')) {
                    if owner != host.trim()
                        && pid.parse::<u32>().is_ok()
                        && !path.join("SingletonSocket").exists()
                    {
                        fs::remove_file(lock)?;
                    }
                }
            }
        }
        Ok(Some(profile))
    }
}
impl Drop for Profile {
    fn drop(&mut self) {
        if self.temporary {
            let _ = fs::remove_dir_all(&self.path);
        }
        IN_USE.lock().unwrap().remove(&self.path);
    }
}

// A separate driver can close and reap Chrome even when the caller's runtime is shutting down.
struct Driver {
    #[cfg(test)]
    profile: PathBuf,
    stop: Option<oneshot::Sender<()>>,
    thread: Option<thread::JoinHandle<()>>,
}
impl Drop for Driver {
    fn drop(&mut self) {
        self.stop.take();
        if let Some(thread) = self.thread.take() {
            // Closing Chrome takes seconds, in which the other tasks of this thread must go on.
            let flavor = Handle::try_current().map(|runtime| runtime.runtime_flavor());
            let joined = match flavor {
                Ok(RuntimeFlavor::MultiThread) => tokio::task::block_in_place(|| thread.join()),
                _ => thread.join(),
            };
            if let Err(panic) = joined {
                if !thread::panicking() {
                    std::panic::resume_unwind(panic);
                }
            }
        }
    }
}

pub(crate) struct Tab {
    pub page: Page,
    _driver: Driver,
}

pub(crate) async fn wait<T>(
    duration: Duration,
    what: &str,
    task: impl Future<Output = Result<T>>,
) -> Result<T> {
    timeout(duration, task)
        .await
        .with_context(|| format!("Timed out waiting for {what}"))?
}

fn platform(ua: &str) -> emulation::UserAgentMetadata {
    let (platform, version) = if ua.contains("Mac OS X") {
        ("macOS", "10.15.7")
    } else if ua.contains("Linux") {
        ("Linux", "")
    } else {
        ("Windows", "10.0")
    };
    emulation::UserAgentMetadata {
        brands: None,
        full_version_list: None,
        platform: platform.into(),
        platform_version: version.into(),
        architecture: "x64".into(),
        model: String::new(),
        mobile: false,
        bitness: None,
        wow64: None,
        form_factors: None,
    }
}

/// The first line of a page with one of these words: the bank's own reason for a refusal.
pub(crate) fn line_with(text: &str, words: &[&str]) -> Option<String> {
    text.lines()
        .map(str::trim)
        .find(|line| {
            let line = line.to_lowercase();
            words.iter().any(|word| line.contains(word))
        })
        .map(|line| line.chars().take(200).collect())
}

impl Tab {
    pub async fn open(cx: &GateContext) -> Result<Self> {
        let profile = wait(WAIT, "the previous browser to close", async {
            loop {
                match Profile::new(cx)? {
                    Some(profile) => return Ok(profile),
                    None => sleep(Duration::from_millis(100)).await,
                }
            }
        })
        .await?;
        let (headless, width, height) = match cx.config.gate_type {
            GateType::Acbbank => (!cx.settings.acb_manual_login, 1365, 768),
            GateType::Techcombank => (cx.settings.techcombank_headless, 1365, 768),
            _ => (true, 1280, 720),
        };
        let viewport = Viewport {
            width,
            height,
            ..Default::default()
        };
        let (tab, version) = Self::launch(
            profile,
            headless,
            (width, height),
            Some(viewport),
            cx.proxy.as_ref(),
        )
        .await?;
        let ua = match cx.config.gate_type {
            GateType::Acbbank => ACB_UA.to_string(),
            GateType::Mbbank => format!("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/{} Safari/537.36",version.rsplit('/').next().unwrap_or_default()),
            // Empty keeps the browser's own.
            _ => cx.config.user_agent.as_deref().unwrap_or_default().trim().to_owned(),
        };
        tab.page
            .execute(emulation::SetUserAgentOverrideParams {
                // Without it Chrome stops sending sec-ch-ua, which gives the override away.
                user_agent_metadata: (!ua.is_empty()).then(|| platform(&ua)),
                user_agent: ua,
                accept_language: Some("vi-VN,vi".into()),
                platform: None,
            })
            .await
            .map_err(|_| anyhow!("Could not set the User-Agent"))?;
        tab.page
            .execute(emulation::SetLocaleOverrideParams {
                locale: Some("vi_VN".into()),
            })
            .await?;
        tab.page
            .execute(emulation::SetTimezoneOverrideParams::new("Asia/Ho_Chi_Minh"))
            .await?;
        if let Some(proxy) = &cx.proxy {
            tab.proxy(proxy.clone()).await?;
        }
        Ok(tab)
    }

    /// A plain browser window on this computer, in which the owner logs in by hand.
    pub async fn window(headless: bool) -> Result<Self> {
        let profile = Profile::claim(temporary_folder(), true)?.context("Invalid browser folder")?;
        let (tab, _) = Self::launch(profile, headless, (1100, 800), None, None).await?;
        Ok(tab)
    }

    async fn launch(
        profile: Profile,
        headless: bool,
        (width, height): (u32, u32),
        viewport: Option<Viewport>,
        proxy: Option<&ProxyConfig>,
    ) -> Result<(Self, String)> {
        let chrome = executable()?;
        let mut config = BrowserConfig::builder()
            .chrome_executable(chrome)
            .disable_default_args()
            .respect_https_errors()
            .with_head()
            .user_data_dir(&profile.path)
            // The default of 30 s would cut the longer waits given to goto() short.
            .request_timeout(Duration::from_secs(60))
            .window_size(width, height)
            .viewport(viewport)
            .args([
                "disable-blink-features=AutomationControlled",
                "lang=vi-VN",
                "no-first-run",
                "no-default-browser-check",
                "disable-background-networking",
                "disable-sync",
                "disable-dev-shm-usage",
            ]);
        if headless {
            config = config.arg("headless=new");
        }
        // Chromium refuses to start as root with its sandbox, and in most containers.
        #[cfg(target_os = "linux")]
        if std::env::var("CHROME_SANDBOX").is_ok_and(|value| value == "false")
            || fs::read_to_string("/proc/self/status")?
                .lines()
                .any(|line| line.starts_with("Uid:") && line.split_whitespace().nth(2) == Some("0"))
        {
            config = config.no_sandbox();
        }
        if let Some(proxy) = proxy {
            // "https" in config.yml has always meant a plain HTTP proxy for the browser.
            let server = proxy.server().replacen("https://", "http://", 1);
            config = config
                .arg(format!("proxy-server={server}"))
                .enable_request_intercept();
        }
        let config = config
            .build()
            .map_err(|_| anyhow!("Invalid Chromium configuration"))?;
        let (ready, started) = oneshot::channel();
        let (stop, done) = oneshot::channel();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        #[cfg(test)]
        let path = profile.path.clone();
        let thread = thread::Builder::new().spawn(move || {
            runtime.block_on(async move {
                let Ok((mut browser,mut handler)) = Browser::launch(config).await else {
                    let _ = ready.send(Err(anyhow!("Chromium did not start within 20 seconds. Check CHROME_PATH, the display and the browser folder.")));
                    return;
                };
                #[cfg(all(test,target_os="linux"))]
                let pid = browser.get_mut_child().unwrap().inner.id().unwrap();
                tokio::spawn(async move { while let Some(Ok(_)) = handler.next().await {} });
                let start = async {
                    let version = browser.version().await?.product;
                    let page = browser.new_page("about:blank").await?;
                    Ok::<_,chromiumoxide::error::CdpError>((page,version))
                };
                let mut done = done;
                tokio::select! {
                    _ = &mut done => (),
                    result = timeout(WAIT,start) => {
                        let result = result.ok().and_then(Result::ok).context("Could not open a Chromium page within 30 seconds");
                        if ready.send(result).is_ok() { let _ = done.await; }
                    }
                }
                if !matches!(timeout(Duration::from_secs(3),async { browser.close().await?; browser.wait().await?; Ok::<_,anyhow::Error>(()) }).await,Ok(Ok(()))) {
                    let _ = browser.kill().await;
                    let _ = browser.wait().await;
                }
                #[cfg(all(test,target_os="linux"))]
                assert!(!std::path::Path::new(&format!("/proc/{pid}")).exists());
            });
            drop(profile);
        })?;
        let driver = Driver {
            #[cfg(test)]
            profile: path,
            stop: Some(stop),
            thread: Some(thread),
        };
        let (page, version) = started.await.context("Chromium has closed")??;
        let tab = Self {
            page,
            _driver: driver,
        };
        Ok((tab, version))
    }

    async fn proxy(&self, proxy: ProxyConfig) -> Result<()> {
        let mut requests = self.page.event_listener::<fetch::EventRequestPaused>().await?;
        // The library answers the proxy's login request itself, so it has to hold the password.
        if let Some((username, password)) = proxy.credentials() {
            self.page.authenticate(Credentials { username, password }).await?;
        }
        let page = self.page.clone();
        tokio::spawn(async move {
            while let Some(event) = requests.next().await {
                let url = &event.request.url;
                let id = event.request_id.clone();
                let picture = matches!(
                    event.resource_type,
                    network::ResourceType::Image | network::ResourceType::Media
                );
                if picture && !url.contains("Captcha.jpg") && !url.contains("/getCaptchaImage") {
                    let reason = network::ErrorReason::BlockedByClient;
                    let _ = page.execute(fetch::FailRequestParams::new(id, reason)).await;
                } else {
                    let _ = page.execute(fetch::ContinueRequestParams::new(id)).await;
                }
            }
        });
        Ok(())
    }

    pub async fn cookies(&self) -> Result<Vec<network::Cookie>> {
        self.page
            .get_cookies()
            .await
            .map_err(|_| anyhow!("Could not read the browser cookies"))
    }

    pub async fn goto(&self, url: &str, seconds: u64) -> Result<()> {
        wait(Duration::from_secs(seconds), "the login page", async {
            self.page
                .goto(url)
                .await
                .map_err(|_| anyhow!("Could not open the login page"))?;
            Ok(())
        })
        .await
    }
    pub async fn eval(&self, js: &str) -> Result<Value> {
        self.page
            .evaluate(js)
            .await
            .map_err(|_| anyhow!("Could not run a script on the bank page"))?
            .into_value()
            .map_err(|_| anyhow!("Could not read the result from the bank page"))
    }
    /// Like `eval`, and waits for the promise the script returns.
    pub async fn eval_async(&self, js: &str) -> Result<Value> {
        let mut params = runtime::EvaluateParams::new(js);
        params.await_promise = Some(true);
        params.return_by_value = Some(true);
        let answer = self
            .page
            .execute(params)
            .await
            .map_err(|_| anyhow!("Could not run a script on the bank page"))?;
        answer
            .result
            .result
            .value
            .context("Could not read the result from the bank page")
    }
    pub async fn visible(&self, selector: &str) -> bool {
        matches!(
            self.eval(&format!(
                "!!document.querySelector({})?.checkVisibility({{visibilityProperty:true}})",
                json!(selector)
            ))
            .await,
            Ok(Value::Bool(true))
        )
    }
    pub async fn until_visible(&self, selector: &str) -> Result<()> {
        wait(WAIT, selector, async {
            while !self.visible(selector).await {
                sleep(Duration::from_millis(100)).await;
            }
            Ok(())
        })
        .await
    }
    pub async fn fill(&self, selector: &str, text: &str) -> Result<()> {
        self.until_visible(selector).await?;
        ensure!(self.eval(&format!("(()=>{{const e=document.querySelector({});e.focus();e.select();return document.activeElement===e}})()",json!(selector))).await? == true,"Could not select {selector}");
        self.page
            .execute(input::InsertTextParams::new(text))
            .await
            .map_err(|_| anyhow!("Could not type into {selector}"))?;
        Ok(())
    }
    pub async fn click(&self, selector: &str) -> Result<()> {
        self.until_visible(selector).await?;
        self.page
            .find_element(selector)
            .await
            .map_err(|_| anyhow!("Could not find {selector}"))?
            .click()
            .await
            .map_err(|_| anyhow!("Could not click {selector}"))?;
        Ok(())
    }
    pub async fn press(&self, key: &str) -> Result<()> {
        self.page
            .find_element(":focus")
            .await
            .map_err(|_| anyhow!("Could not find the focused field"))?
            .press_key(key)
            .await
            .map_err(|_| anyhow!("Could not press {key}"))?;
        Ok(())
    }
    pub async fn text(&self) -> Result<String> {
        Ok(self
            .eval("document.body.innerText")
            .await?
            .as_str()
            .unwrap_or_default()
            .into())
    }

    pub async fn response(
        &self,
        path: &'static str,
        seconds: u64,
    ) -> Result<impl Future<Output = Result<String>> + Send + 'static> {
        let mut responses = self
            .page
            .event_listener::<network::EventResponseReceived>()
            .await?;
        let mut finished = self
            .page
            .event_listener::<network::EventLoadingFinished>()
            .await?;
        let page = self.page.clone();
        // The time counts from when the caller waits: a slow page must not use it up.
        Ok(async move {
            wait(Duration::from_secs(seconds), path, async {
                while let Some(event) = responses.next().await {
                    let response = &event.response;
                    if path == "/getCaptchaImage"
                        && (event.r#type == network::ResourceType::Document || response.url.contains(path))
                        && response.status == 403
                    {
                        bail!("MBBank rejected the browser with HTTP 403");
                    }
                    if !(if path == "doLogin" {
                        response.url.ends_with(path)
                    } else {
                        response.url.contains(path) && response.status == 200
                    }) {
                        continue;
                    }
                    while let Some(done) = finished.next().await {
                        if done.request_id == event.request_id {
                            let data = page
                                .execute(network::GetResponseBodyParams::new(event.request_id.clone()))
                                .await
                                .map_err(|_| anyhow!("Could not read the response of {path}"))?
                                .result;
                            use base64::{engine::general_purpose::STANDARD, Engine};
                            return match (path == "/Captcha.jpg", data.base64_encoded) {
                                (true, false) => Ok(STANDARD.encode(data.body)),
                                (false, true) => Ok(String::from_utf8(STANDARD.decode(data.body)?)
                                    .map_err(|_| anyhow!("Invalid response"))?),
                                _ => Ok(data.body),
                            };
                        }
                    }
                }
                bail!("Chromium closed while waiting for {path}")
            })
            .await
        })
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::{
        captcha::CaptchaSolver,
        gates::config::GateConfig,
        gates::login::{ChallengeKind, LoginChallenge, Owner},
        settings::Settings,
    };
    use std::sync::Arc;
    struct Captcha;
    #[async_trait::async_trait]
    impl CaptchaSolver for Captcha {
        async fn solve(&self, image: &str) -> Result<String> {
            ensure!(image == "YWJj" || image.starts_with("iVBOR"), "wrong image");
            Ok("1234".into())
        }
    }
    /// Without a captcha service the owner types the captcha.
    pub struct NoCaptchaService;
    #[async_trait::async_trait]
    impl CaptchaSolver for NoCaptchaService {
        fn available(&self) -> bool {
            false
        }
        async fn solve(&self, _: &str) -> Result<String> {
            bail!("no captcha service")
        }
    }
    /// The owner at the dashboard: answers the next question of this kind.
    pub async fn answer(owner: &Owner, kind: ChallengeKind, value: &str) -> LoginChallenge {
        loop {
            if let Some(challenge) = owner.challenge().filter(|challenge| challenge.kind == kind) {
                assert!(owner.answer(&challenge.id, value));
                return challenge;
            }
            sleep(Duration::from_millis(50)).await;
        }
    }
    pub fn context(bank: GateType) -> (GateContext, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let mut settings = Settings::for_embedding(dir.path().join("config.yml"));
        settings.browser_data_dir = dir.path().into();
        settings.techcombank_headless = true;
        settings.techcombank_login_timeout = Duration::from_secs(3);
        (
            GateContext {
                config: GateConfig::for_test(bank),
                settings: Arc::new(settings),
                captcha: Arc::new(Captcha),
                proxy: None,
            },
            dir,
        )
    }
    pub async fn serve(router: axum::Router) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        base
    }

    #[tokio::test]
    async fn logs_in_to_the_proxy() {
        use axum::http::{HeaderMap, StatusCode};
        let proxy = serve(axum::Router::new().fallback(|headers: HeaderMap| async move {
            match headers.get("proxy-authorization") {
                // user:p@ss
                Some(login) if login == "Basic dXNlcjpwQHNz" => {
                    (StatusCode::OK, [("x-proxy", "")], "qua proxy")
                }
                _ => (
                    StatusCode::PROXY_AUTHENTICATION_REQUIRED,
                    [("proxy-authenticate", "Basic realm=proxy")],
                    "",
                ),
            }
        }))
        .await;
        let (mut cx, _dir) = context(GateType::Mbbank);
        cx.proxy = Some(ProxyConfig {
            schema: "https".into(),
            ip: "127.0.0.1".into(),
            port: proxy.rsplit(':').next().unwrap().into(),
            username: "user".into(),
            password: "p%40ss".into(),
            ..Default::default()
        });
        let tab = Tab::open(&cx).await.unwrap();
        tab.goto("http://bank.test/", 30).await.unwrap();
        assert_eq!(tab.text().await.unwrap(), "qua proxy");
    }

    #[tokio::test]
    async fn waiting_for_a_response_starts_with_the_caller() {
        let base = serve(axum::Router::new().route("/late", axum::routing::get(|| async { "here" }))).await;
        let (cx, _dir) = context(GateType::Mbbank);
        let tab = Tab::open(&cx).await.unwrap();
        let answer = tab.response("/late", 1).await.unwrap();
        // Typing in the login takes a while.
        sleep(Duration::from_millis(1500)).await;
        tab.goto(&format!("{base}/late"), 30).await.unwrap();
        assert_eq!(answer.await.unwrap(), "here");
    }

    #[test]
    fn chrome_does_not_check_passwords_for_leaks() {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("Default/Preferences");
        let settings = || -> Value {
            drop(Profile::claim(temp.path().into(), false).unwrap().unwrap());
            serde_json::from_slice(&fs::read(&file).unwrap()).unwrap()
        };
        let off = json!({ "profile": { "password_manager_leak_detection": false } });
        assert_eq!(settings(), off);
        // Chrome keeps its own settings in the same file.
        fs::write(
            &file,
            r#"{"a":1,"profile":{"name":"x","password_manager_leak_detection":true}}"#,
        )
        .unwrap();
        let kept = json!({ "a": 1, "profile": { "name": "x", "password_manager_leak_detection": false } });
        assert_eq!(settings(), kept);
        fs::write(&file, "{").unwrap();
        assert_eq!(settings(), off);
    }

    #[test]
    fn only_old_folders_of_mypay_are_removed() {
        let temp = tempfile::tempdir().unwrap();
        let old = std::time::SystemTime::now() - Duration::from_secs(25 * 60 * 60);
        let make = |name: String, is_old: bool| {
            let path = temp.path().join(name);
            fs::create_dir(&path).unwrap();
            if is_old {
                let mut options = fs::File::options();
                options.read(true);
                // Windows opens a folder only with FILE_FLAG_BACKUP_SEMANTICS, and lets its time be
                // changed only with FILE_WRITE_ATTRIBUTES.
                #[cfg(windows)]
                {
                    use std::os::windows::fs::OpenOptionsExt;
                    options.custom_flags(0x0200_0000).access_mode(0x0100);
                }
                options.open(&path).unwrap().set_modified(old).unwrap();
            }
            path
        };
        let uuid = uuid::Uuid::new_v4;
        let leftover = make(format!("mypay-{}", uuid()), true);
        let kept = [
            make(format!("mypay-{}", uuid()), false),
            make("mypay-notes".into(), true),
            make(uuid().to_string(), true),
        ];
        remove_leftovers(temp.path());
        assert!(!leftover.exists());
        assert!(kept.iter().all(|path| path.exists()));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn cancellation_reaps_chrome() {
        let (cx, _dir) = context(GateType::Mbbank);
        let tab = Tab::open(&cx).await.unwrap();
        assert_eq!(tab.eval("[navigator.webdriver,navigator.language,new Date().getTimezoneOffset(),innerWidth,innerHeight]").await.unwrap(),json!([false,"vi-VN",-420,1280,720]));
        let profile = tab._driver.profile.clone();
        assert!(profile.exists());
        let result = timeout(Duration::from_millis(100), async move {
            tab.until_visible("#missing").await
        })
        .await;
        assert!(result.is_err());
        assert!(!profile.exists());
    }
}
