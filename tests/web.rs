//! The whole server through HTTP, with the simulated bank.
use axum::body::{to_bytes, Body};
use axum::http::{Request, StatusCode};
use axum::{Json, Router};
use mypay::{app::App, settings::Settings, web};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use tower::ServiceExt;

const PASSWORD: &str = "e2e-admin-password";
const TOKEN: &str = "e2e-token-e2e-token-e2e-token-e2e-token";

struct Server {
    router: Router,
    app: Arc<App>,
    folder: tempfile::TempDir,
}

struct Answer {
    status: u16,
    headers: axum::http::HeaderMap,
    text: String,
}

impl Answer {
    fn json(&self) -> Value {
        serde_json::from_str(&self.text).unwrap_or_else(|_| panic!("not JSON: {}", self.text))
    }
    fn header(&self, name: &str) -> &str {
        self.headers.get(name).map_or("", |value| value.to_str().unwrap())
    }
}

fn start(more: &[(&str, &str)]) -> Server {
    start_with_key(more, false)
}
fn start_with_key(more: &[(&str, &str)], encrypted: bool) -> Server {
    let folder = tempfile::tempdir().unwrap();
    let config = folder.path().join("config.yml");
    std::fs::write(&config, "gateways: {}\n").unwrap();
    let mut vars: HashMap<String, String> = [
        ("GATEWAY_API_TOKEN", TOKEN),
        ("ADMIN_PASSWORD", PASSWORD),
        ("GATEWAY_PRELOGIN", "false"),
        ("SIMULATOR", "true"),
        ("PAYMENT_CONFIG_PATH", config.to_str().unwrap()),
    ]
    .iter()
    .chain(more)
    .map(|(key, value)| (key.to_string(), value.to_string()))
    .collect();
    vars.retain(|_, value| !value.is_empty());
    let mut settings = Settings::from_vars(&vars).unwrap();
    if encrypted {
        settings.config_key = Some(mypay::secrets::KeyPlace::File(folder.path().join("test.key")));
    }
    let app = App::start(settings).unwrap();
    Server {
        router: web::router(app.clone()),
        app,
        folder,
    }
}

impl Server {
    async fn send(
        &self,
        method: &str,
        path: &str,
        headers: &[(&str, &str)],
        body: impl Into<Body>,
    ) -> Answer {
        let mut request = Request::builder().method(method).uri(path);
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let request = request.body(body.into()).unwrap();
        let response = self.router.clone().oneshot(request).await.unwrap();
        let (parts, body) = response.into_parts();
        let bytes = to_bytes(body, usize::MAX).await.unwrap();
        Answer {
            status: parts.status.as_u16(),
            headers: parts.headers,
            text: if path.starts_with("/api/merchant/orders.xlsx")
                || path.starts_with("/api/admin/orders.xlsx")
                || path.starts_with("/api/site/orders.xlsx")
            {
                String::from_utf8_lossy(&bytes).into_owned()
            } else {
                String::from_utf8(bytes.to_vec()).unwrap()
            },
        }
    }
    async fn anonymous(&self, method: &str, path: &str) -> Answer {
        self.send(method, path, &[], "").await
    }
    /// With the API token on the API, with the password elsewhere.
    async fn call(&self, method: &str, path: &str, body: Value) -> Answer {
        let is_admin = path.starts_with("/api/admin") || path.starts_with("/mcp");
        let secret = if is_admin { PASSWORD } else { TOKEN };
        let authorization = format!("Bearer {secret}");
        let headers = [
            ("authorization", &authorization[..]),
            ("content-type", "application/json"),
        ];
        self.send(method, path, &headers, body.to_string()).await
    }
    async fn get(&self, path: &str) -> Answer {
        self.call("GET", path, Value::Null).await
    }
    async fn mcp(&self, method: &str, params: Value) -> Value {
        let body = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
        self.call("POST", "/mcp", body).await.json()
    }
    /// The text of a tool's answer, and whether it failed.
    async fn tool(&self, name: &str, arguments: Value) -> (String, bool) {
        let params = json!({ "name": name, "arguments": arguments });
        let result = self.mcp("tools/call", params).await["result"].take();
        let text = result["content"][0]["text"].as_str().unwrap().to_owned();
        (text, result["isError"] == true)
    }
    fn config(&self) -> String {
        std::fs::read_to_string(self.folder.path().join("config.yml")).unwrap()
    }
}

#[tokio::test]
async fn rejects_anonymous_visitors_in_every_spelling() {
    let server = start(&[]);
    for (method, path) in [
        ("GET", "/api/admin/overview"),
        ("GET", "/api/admin/jobs"),
        ("GET", "/api/admin/settings"),
        ("PUT", "/api/admin/settings/scan"),
        ("POST", "/api/admin/simulate"),
        ("PUT", "/api/admin/settings/simulator"),
        ("POST", "/api/admin/device-id"),
        ("POST", "/api/admin/banks"),
        ("DELETE", "/api/admin/webhooks/x"),
        ("POST", "/mcp"),
        ("GET", "/mcp"),
        ("GET", "/admin/queues"),
        ("GET", "/admin/queues/"),
        ("GET", "/ADMIN/queues/api/queues"),
        ("GET", "/Api/Admin/me/"),
        ("GET", "/payments"),
        ("GET", "/PAYMENTS/"),
        ("GET", "/api/payment-requests/targets"),
        ("POST", "/api/payment-requests"),
        ("GET", "/api/payment-requests/abc"),
        ("POST", "/api/payment-requests/abc/verify"),
        ("GET", "/gateways/stop-gate"),
        ("POST", "/gateways/scan"),
        ("POST", "/api/public/check"),
    ] {
        let answer = server.anonymous(method, path).await;
        assert_eq!(answer.status, 401, "{method} {path}");
        assert_eq!(answer.json()["statusCode"], 401);
    }
    // Spellings that Express did not take for a route either.
    for path in [
        "/api//admin/me",
        "/%61pi/admin/me",
        "/demo/../api/admin/me",
        "//payments",
    ] {
        assert_eq!(server.anonymous("GET", path).await.status, 404, "{path}");
    }
}

#[tokio::test]
async fn each_secret_opens_only_its_own_door() {
    let server = start(&[]);
    let with = |secret: &str| format!("Bearer {secret}");
    for (path, secret, status) in [
        ("/payments", with(TOKEN), 200),
        ("/payments", with(&format!("{TOKEN}x")), 401),
        ("/payments", with(PASSWORD), 401),
        ("/payments", TOKEN.to_owned(), 401),
        ("/api/admin/me", with(PASSWORD), 200),
        ("/api/admin/me", with(TOKEN), 401),
        ("/admin/queues", with(TOKEN), 401),
    ] {
        let answer = server.send("GET", path, &[("authorization", &secret)], "").await;
        assert_eq!(answer.status, status, "{path} {secret}");
    }
}

#[tokio::test]
async fn login_opens_the_dashboard() {
    let server = start(&[]);
    let home = server.anonymous("GET", "/").await;
    assert_eq!((home.status, home.header("location")), (302, "/login"));
    assert_eq!(server.anonymous("GET", "/login").await.status, 200);
    assert_eq!(
        server.call("POST", "/api/login", json!({})).await.json()["message"],
        "Wrong password"
    );

    let body = json!({ "password": PASSWORD }).to_string();
    let headers = [
        ("content-type", "application/json"),
        ("x-forwarded-proto", "https"),
    ];
    let login = server.send("POST", "/api/login", &headers, body.clone()).await;
    assert_eq!((login.status, login.json()), (200, json!({ "ok": true })));
    let cookie = login.header("set-cookie");
    for part in [
        "HttpOnly",
        "Secure",
        "SameSite=Strict",
        "Path=/",
        "Max-Age=31536000",
    ] {
        assert!(cookie.contains(part), "{cookie}");
    }
    let plain = server.send("POST", "/api/login", &headers[..1], body).await;
    assert!(!plain.header("set-cookie").contains("Secure"));

    let cookie = [("cookie", cookie.split(';').next().unwrap())];
    for path in ["/", "/admin/queues/", "/api/admin/me", "/api/admin/jobs"] {
        assert_eq!(server.send("GET", path, &cookie, "").await.status, 200, "{path}");
    }
    assert!(server
        .send("GET", "/", &cookie, "")
        .await
        .text
        .contains("/admin.js"));

    // A request that another site makes the browser send.
    for (site, status) in [("cross-site", 403), ("same-site", 403), ("same-origin", 404)] {
        let headers = [cookie[0], ("sec-fetch-site", site)];
        let answer = server.send("DELETE", "/api/admin/webhooks/x", &headers, "").await;
        assert_eq!(answer.status, status, "{site}");
    }
    // Nor can it use the MCP server, whose tools change the same things.
    let authorization = format!("Bearer {PASSWORD}");
    for (site, status) in [("cross-site", 403), ("same-origin", 200)] {
        let headers = [
            ("authorization", authorization.as_str()),
            ("content-type", "application/json"),
            ("sec-fetch-site", site),
        ];
        let ping = r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#;
        assert_eq!(
            server.send("POST", "/mcp", &headers, ping).await.status,
            status,
            "{site}"
        );
    }
    // Browsers that leave out sec-fetch-site still name the page the request came from.
    for (origin, status) in [
        ("https://evil.example", 403),
        ("null", 403),
        ("http://mypay.lan:3001", 404),
        ("https://pay.example.com", 404),
    ] {
        let headers = [
            cookie[0],
            ("host", "mypay.lan:3001"),
            ("x-forwarded-host", "pay.example.com"),
            ("origin", origin),
        ];
        let answer = server.send("DELETE", "/api/admin/webhooks/x", &headers, "").await;
        assert_eq!(answer.status, status, "{origin}");
    }

    // Another site can send the browser to /logout, but not its cookie: the session stays.
    let logout = server.anonymous("GET", "/logout").await;
    assert_eq!((logout.status, logout.header("location")), (302, "/login"));
    assert_eq!(logout.header("set-cookie"), "");
    assert_eq!(server.send("HEAD", "/logout", &cookie, "").await.status, 404);
    assert_eq!(server.send("GET", "/api/admin/me", &cookie, "").await.status, 200);

    // Strangers use up all attempts, but a browser that was logged in before can still log in.
    let logout = server.send("GET", "/logout", &cookie, "").await;
    let known = logout.header("set-cookie").split(';').next().unwrap();
    // Not even a copy of the old cookie works any more.
    for ended in [known, cookie[0].1] {
        let answer = server
            .send("GET", "/api/admin/me", &[("cookie", ended)], "")
            .await;
        assert_eq!(answer.status, 401);
    }
    // Other websites cannot use up the attempts of their visitor.
    for _ in 0..6 {
        let headers = [headers[0], ("sec-fetch-site", "cross-site")];
        let answer = server.send("POST", "/api/login", &headers, "{}").await;
        assert_eq!(answer.status, 403);
    }
    for _ in 0..5 {
        server.call("POST", "/api/login", json!({})).await;
    }
    let body = json!({ "password": PASSWORD }).to_string();
    let answer = server.send("POST", "/api/login", &headers[..1], body).await;
    assert_eq!(answer.status, 429);
    let headers = [headers[0], ("cookie", known)];
    for (password, status) in [("wrong", 401), (PASSWORD, 200)] {
        let body = json!({ "password": password }).to_string();
        let answer = server.send("POST", "/api/login", &headers, body).await;
        assert_eq!(answer.status, status);
    }
}

#[tokio::test]
async fn without_a_password_cloudflare_access_decides() {
    let access = [
        ("CF_ACCESS_TEAM_DOMAIN", "team.cloudflareaccess.com"),
        ("CF_ACCESS_AUD", "aud"),
    ];
    let server = start(&access);
    assert_eq!(server.anonymous("GET", "/").await.status, 401);
    assert_eq!(server.anonymous("GET", "/login").await.header("location"), "/");
    assert_eq!(
        server.anonymous("GET", "/logout").await.header("location"),
        "/cdn-cgi/access/logout"
    );
    assert_eq!(server.get("/api/admin/me").await.status, 401);

    let open = start(&[("ADMIN_AUTH_DISABLED", "true")]);
    let me = open.anonymous("GET", "/api/admin/me").await.json();
    assert_eq!(
        me,
        json!({ "user": "local-dev", "role":"admin", "passwordLogin": false, "requiresOtp": false, "loginDisabled": true, "simulator": true, "captchaService": false })
    );
    assert_eq!(open.anonymous("GET", "/payments").await.status, 401);
}

#[tokio::test]
async fn pages_and_files() {
    let server = start(&[]);
    let login = server.anonymous("GET", "/login").await;
    let policy = login.header("content-security-policy");
    assert!(policy.contains("script-src 'self';") && policy.contains("frame-ancestors 'none'"));
    for path in ["/demo", "/demo/"] {
        let demo = server.anonymous("GET", path).await;
        assert_eq!(demo.status, 200);
        assert!(demo
            .header("content-security-policy")
            .contains("connect-src 'none'"));
        assert_eq!(demo.header("x-robots-tag"), "noindex, nofollow");
        assert_eq!(demo.header("x-frame-options"), "DENY");
        let at = |text: &str| demo.text.find(text).unwrap_or_else(|| panic!("no {text}"));
        assert!(at("src=\"/demo/kit.js\"") < at("src=\"/demo/demo.js\""));
        assert!(at("src=\"/demo/demo.js\"") < at("src=\"/demo/admin.js?v="));
        at("href=\"/demo/logo.svg\"");
        at("href=\"/demo/admin.css?v=");
        at("src=\"/demo/prefs.js?v=");
        assert!(!demo.text.contains("href=\"/admin.css") && !demo.text.contains("src=\"/admin.js"));
    }
    for (path, kind) in [
        ("/admin.css", "text/css"),
        ("/admin.js", "text/javascript"),
        ("/login.js", "text/javascript"),
        ("/prefs.js", "text/javascript"),
        ("/demo/prefs.js", "text/javascript"),
        ("/queues.js", "text/javascript"),
        ("/demo/admin.css", "text/css"),
        ("/demo/admin.js", "text/javascript"),
        ("/demo/kit.js", "text/javascript"),
        ("/demo/demo.js", "text/javascript"),
        ("/logo.svg", "image/svg+xml"),
        ("/demo/logo.svg", "image/svg+xml"),
        ("/guide/techcombank.svg", "image/svg+xml"),
        ("/guide/vietcombank.svg", "image/svg+xml"),
        ("/demo/guide/techcombank.svg", "image/svg+xml"),
        ("/demo/guide/vietcombank.svg", "image/svg+xml"),
    ] {
        let file = server.anonymous("GET", path).await;
        assert_eq!(file.status, 200, "{path}");
        assert_eq!(file.header("content-type"), format!("{kind}; charset=utf-8"));
        assert_eq!(file.header("x-content-type-options"), "nosniff");
        assert_eq!(file.header("referrer-policy"), "same-origin");
        // Cloudflare turns the tag into a weak one.
        let tag = format!("W/{}", file.header("etag"));
        let again = server.send("GET", path, &[("if-none-match", &tag)], "").await;
        assert_eq!((again.status, again.text.as_str()), (304, ""), "{path}");
        let head = server.anonymous("HEAD", path).await;
        assert_eq!((head.status, head.text.as_str()), (200, ""), "{path}");
    }
    let missing = server.anonymous("PUT", "/nope?x=1").await;
    assert_eq!(missing.header("content-type"), "application/json; charset=utf-8");
    assert_eq!(
        missing.json(),
        json!({ "message": "Cannot PUT /nope", "error": "Not Found", "statusCode": 404 })
    );
}

#[tokio::test]
async fn scan_settings() {
    let server = start(&[("PAYMENT_FAST_SCAN_INTERVAL_SEC", "7")]);
    let first = json!({
        "order_interval_in_sec": 7.0,
        "continuous": true,
        "continuous_interval_in_sec": null,
    });
    assert_eq!(server.get("/api/admin/settings").await.json()["scan"], first);

    let path = "/api/admin/settings/scan";
    for (order, continuous) in [(2, 60), (61, 60), (5, 4), (5, 3601)] {
        let body = json!({
            "order_interval_in_sec": order,
            "continuous": true,
            "continuous_interval_in_sec": continuous,
        });
        assert_eq!(server.call("PUT", path, body).await.status, 400);
    }
    assert_eq!(server.call("PUT", path, json!({})).await.status, 400);
    assert_eq!(server.get("/api/admin/settings").await.json()["scan"], first);

    let changed = json!({
        "order_interval_in_sec": 10.0,
        "continuous": true,
        "continuous_interval_in_sec": 60.0,
    });
    let answer = server.call("PUT", path, changed.clone()).await;
    assert_eq!((answer.status, &answer.json()["scan"]), (200, &changed));

    // Kept after a restart, where it wins over the environment.
    let config = server.folder.path().join("config.yml");
    let vars = [
        ("GATEWAY_API_TOKEN", TOKEN),
        ("ADMIN_PASSWORD", PASSWORD),
        ("GATEWAY_PRELOGIN", "false"),
        ("PAYMENT_CONFIG_PATH", config.to_str().unwrap()),
    ]
    .map(|(key, value)| (key.to_owned(), value.to_owned()));
    let start_again = || App::start(Settings::from_vars(&vars.clone().into()).unwrap());
    let again = start_again().unwrap().gates.scan_settings();
    assert_eq!(serde_json::to_value(again).unwrap(), changed);

    let broken = server.config().replace("10.0", "0.1");
    std::fs::write(&config, broken).unwrap();
    let error = start_again().err().unwrap().to_string();
    assert!(error.contains("from 3 to 60 seconds"), "{error}");
}

/// Every text of the dashboard has a Vietnamese translation.
#[test]
fn nothing_is_left_untranslated() {
    let vi: HashMap<String, String> = serde_json::from_str(include_str!("../public/vi.json")).unwrap();
    let mut texts = Vec::new();

    for script in [
        include_str!("../public/admin.js"),
        include_str!("../public/login.js"),
        include_str!("../public/merchant.js"),
        include_str!("../public/queues.js"),
        include_str!("../public/demo/kit.js"),
        include_str!("../public/demo/demo.js"),
    ] {
        let calls =
            fancy_regex::Regex::new(r"\b(?:t|bad)\(\s*'([^']+)'|\b(?:note|message): '([^']+)'").unwrap();
        for call in calls.captures_iter(script) {
            let call = call.unwrap();
            texts.push(call.get(1).or(call.get(2)).unwrap().as_str().to_owned());
        }
    }
    assert!(texts.len() > 100, "{}", texts.len());

    for page in [
        include_str!("../admin-ui/admin.html"),
        include_str!("../admin-ui/login.html"),
        include_str!("../admin-ui/merchant.html"),
        include_str!("../admin-ui/queues.html"),
    ] {
        for node in scraper::Html::parse_document(page).tree.nodes() {
            let within = |names: &[&str]| {
                node.ancestors().any(|parent| {
                    parent.value().as_element().is_some_and(|element| {
                        names.contains(&element.name())
                            || element.attr("lang").is_some_and(|_| element.name() != "html")
                    })
                })
            };
            if let Some(text) = node.value().as_text() {
                if !within(&["code", "pre", "script", "style"]) {
                    texts.push(text.split_whitespace().collect::<Vec<_>>().join(" "));
                }
            } else if let Some(element) = node.value().as_element() {
                for name in ["placeholder", "title", "aria-label", "alt"] {
                    texts.extend(element.attr(name).map(str::to_owned));
                }
            }
        }
    }

    // Names, sample values and technical terms that read the same.
    let same = [
        "M",
        "Mypay",
        "MYPAY",
        "backend",
        "service token",
        "NGUYEN VAN A",
        "shop_main",
        "vcb_1",
        "@BotFather",
        "you@gmail.com",
        "https://shop.example.com/api/mypay",
        "Vietcombank",
        "MB Bank",
        "ACB",
        "TPBank",
        "Techcombank",
        "VPBank",
        "VietinBank",
        "BIDV",
        "OCB",
        "Timo",
    ];
    texts.retain(|text| {
        text.chars().any(char::is_alphabetic) && !vi.contains_key(text) && !same.contains(&&text[..])
    });
    assert!(texts.is_empty(), "add to public/vi.json: {texts:#?}");
    for (english, vietnamese) in &vi {
        let slots = |text: &str| text.matches("{}").count();
        assert_eq!(slots(english), slots(vietnamese), "{english}");
    }
}

#[tokio::test]
async fn a_payment_from_request_to_webhook() {
    let (sender, mut received) = tokio::sync::mpsc::unbounded_channel::<Value>();
    let shop = Router::new().fallback(move |Json(body): Json<Value>| async move {
        sender.send(body).unwrap();
        StatusCode::OK
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/hook", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, shop).await });

    let server = start(&[]);
    let hook = json!({ "name": "shop_1", "url": url, "token": "shop-token-1234567" });
    let saved = server.call("POST", "/api/admin/webhooks", hook).await;
    assert_eq!(saved.status, 201);
    assert!(!saved.text.contains("shop-token-1234567"));

    let order = json!({ "amount": 50000, "gatewayName": "test_bank" });
    let created = server.call("POST", "/api/payment-requests", order).await;
    assert_eq!(created.status, 201);
    let order = created.json();
    let transfer =
        json!({ "amount": 50000, "content": format!("CK {} xong", order["description"].as_str().unwrap()) });
    assert_eq!(
        server.call("POST", "/api/admin/simulate", transfer).await.status,
        201
    );
    let path = format!("/api/payment-requests/{}", order["id"].as_str().unwrap());
    let verified = server.call("POST", &format!("{path}/verify"), Value::Null).await;
    assert_eq!(
        (verified.status, &verified.json()["status"]),
        (201, &json!("success"))
    );
    assert_eq!(server.get(&path).await.json()["status"], "success");

    let sent = tokio::time::timeout(Duration::from_secs(5), received.recv());
    let sent = sent.await.unwrap().unwrap();
    assert_eq!(sent["token"], "shop-token-1234567");
    assert_eq!(server.get("/payments").await.json()[0], sent["payment"]);

    // The merchant asks with its webhook token.
    let check = |token: &'static str, content: &str, amount: i64| {
        let body = json!({ "content": content, "amount": amount }).to_string();
        let server = &server;
        async move {
            let authorization = format!("Bearer {token}");
            let headers = [
                ("authorization", &authorization[..]),
                ("content-type", "application/json"),
            ];
            server.send("POST", "/api/public/check", &headers, body).await
        }
    };
    let code = order["description"].as_str().unwrap();
    let paid = check("shop-token-1234567", code, 50000).await;
    assert_eq!((paid.status, &paid.json()["paid"]), (200, &json!(true)));
    assert_eq!(
        check("shop-token-1234567", code, 50001).await.json(),
        json!({ "paid": false, "payment": null })
    );
    assert_eq!(check("other", code, 50000).await.status, 401);

    // Fake money is listed, but is no income.
    let overview = server.get("/api/admin/overview").await.json();
    assert_eq!(
        overview["transactions"],
        json!({ "total": 1, "today": 0, "todayAmount": 0 })
    );
    let real = json!([{
        "transaction_id": "FT1", "content": "real", "amount": 7000, "date": chrono::Utc::now(),
        "gate": "VCBBANK", "account_receiver": "1",
    }]);
    let real: Vec<mypay::types::Payment> = serde_json::from_value(real).unwrap();
    server.app.payments.add(&real, |_| vec![]).unwrap();
    let overview = server.get("/api/admin/overview").await.json();
    assert_eq!(
        overview["transactions"],
        json!({ "total": 2, "today": 1, "todayAmount": 7000 })
    );
    let count = |answer: Answer| answer.json().as_array().unwrap().len();
    for (query, expected) in [
        ("", 2),
        ("?query=ck%20pay", 1),
        ("?query=nothing", 0),
        ("?gate=TEST&limit=0", 1),
        ("?gate=TPBANK", 0),
        ("?limit=abc", 2),
        ("?limit=-3", 1),
        ("?from=2020-01-01&to=2020-12-31", 0),
    ] {
        let path = format!("/api/admin/transactions{query}");
        assert_eq!(count(server.get(&path).await), expected, "{query}");
    }
    let stats = server.get("/api/admin/stats").await.json();
    let days = stats.as_array().unwrap();
    assert_eq!(
        (days.len(), &days[29]["count"], &days[29]["amount"]),
        (30, &json!(1), &json!(7000))
    );
    for query in [
        "from=2026-01-02&to=2026-01-01",
        "from=2026-01-01",
        "from=x&to=y",
        "from=1000-01-01&to=2026-01-01",
        "from=-262143-01-01&to=-262143-01-01",
        "from=%2B262142-12-31&to=%2B262142-12-31",
    ] {
        for path in ["stats", "transactions"] {
            assert_eq!(
                server.get(&format!("/api/admin/{path}?{query}")).await.status,
                400,
                "{query}"
            );
        }
    }
    for (state, expected) in [("", 1), ("waiting", 1), ("failed", 0)] {
        let answer = server.get(&format!("/api/admin/jobs?state={state}")).await;
        assert_eq!(count(answer), expected, "{state}");
    }
    let jobs = server.get("/api/admin/jobs").await.json();
    assert_eq!(
        (&jobs[0]["target"], &jobs[0]["kind"]),
        (&json!("shop_1"), &json!("webhook"))
    );
    let id = jobs[0]["id"].as_str().unwrap();
    let retry = |id: &str| format!("/api/admin/jobs/webhook/{id}/retry");
    assert_eq!(server.call("POST", &retry(id), Value::Null).await.status, 409);
    assert_eq!(
        server.call("POST", &retry("a%2Fb"), Value::Null).await.status,
        404
    );
}

#[tokio::test]
async fn bots_keep_their_secrets() {
    let server = start(&[]);
    let url = "https://discord.com/api/webhooks/123/private-token";
    let bot = json!({ "type": "DISCORD", "discordUrl": url, "enabled": false });
    let created = server.call("POST", "/api/admin/bots", bot).await;
    assert_eq!(
        (created.status, &created.json()["name"]),
        (201, &json!("discord_1"))
    );
    let edited = json!({ "discordUrl": "", "reportHour": 21 });
    let edited = server.call("PATCH", "/api/admin/bots/discord_1", edited).await;
    assert_eq!((edited.status, &edited.json()["reportHour"]), (200, &json!(21)));
    let list = server.get("/api/admin/bots").await;
    for answer in [&created, &edited, &list] {
        assert!(!answer.text.contains("private-token"));
    }
    assert!(server.config().contains("private-token"));

    let link = json!({ "token": "not a token" });
    assert_eq!(
        server.call("POST", "/api/admin/telegram-link", link).await.status,
        400
    );
    assert_eq!(server.get("/api/admin/telegram-link/abc").await.status, 404);
    let deleted = server
        .call("DELETE", "/api/admin/bots/discord_1", Value::Null)
        .await;
    assert_eq!(deleted.status, 200);
    assert_eq!(server.get("/api/admin/bots").await.json(), json!([]));
    let missing = server
        .call("POST", "/api/admin/bots/discord_1/test", Value::Null)
        .await;
    assert_eq!(missing.status, 404);
}

#[tokio::test]
async fn banks_keep_their_secrets() {
    let server = start(&[]);
    let bank = json!({
        "name": "vcb_1", "type": "VCBBANK", "loginId": "0900000001", "password": "old-password",
        "account": "123456789", "accountName": "OLD NAME", "deviceId": "old-device", "enabled": false,
    });
    let created = server.call("POST", "/api/admin/banks", bank.clone()).await;
    assert_eq!(created.status, 201, "{}", created.text);
    let shown = created.json();
    assert_eq!(shown["maskedLoginId"], "09***01");
    assert_eq!(
        (&shown["bankId"], &shown["enabled"]),
        (&json!("970436"), &json!(false))
    );
    assert_eq!(shown["status"]["state"], "disabled");
    assert!(shown["userAgent"].as_str().unwrap().contains("Chrome/"));
    for secret in ["0900000001", "old-password", "old-device"] {
        assert!(!created.text.contains(secret));
        assert!(server.config().contains(secret));
    }
    assert_eq!(server.call("POST", "/api/admin/banks", bank).await.status, 409);

    let blank =
        json!({ "loginId": "", "password": "", "deviceId": "", "userAgent": "", "accountName": "NEW NAME" });
    let updated = server.call("PATCH", "/api/admin/banks/vcb_1", blank).await;
    assert_eq!(
        (updated.status, &updated.json()["accountName"]),
        (200, &json!("NEW NAME"))
    );
    for kept in ["0900000001", "old-password", "old-device", "Chrome/"] {
        assert!(server.config().contains(kept), "{kept}");
    }
    let agent = json!({ "userAgent": "new-agent", "accountName": "" });
    let updated = server.call("PATCH", "/api/admin/banks/vcb_1", agent).await.json();
    assert_eq!(
        (&updated["userAgent"], &updated["accountName"]),
        (&json!("new-agent"), &json!(""))
    );

    // Another bank gets nothing that belongs to the old one.
    let other = json!({ "type": "TPBANK", "loginId": "0911111112", "password": "new-password" });
    let answer = server
        .call("PATCH", "/api/admin/banks/vcb_1", other.clone())
        .await;
    assert_eq!(answer.status, 400, "{}", answer.text);
    assert!(server.config().contains("old-device"));
    let mut complete = other;
    complete["deviceId"] = "new-device".into();
    let answer = server.call("PATCH", "/api/admin/banks/vcb_1", complete).await;
    assert_eq!((answer.status, &answer.json()["bankId"]), (200, &json!("970423")));
    for old in ["0900000001", "old-password", "old-device", "new-agent"] {
        assert!(!server.config().contains(old), "{old}");
    }

    // A missing "enabled" must not switch the bank off.
    for body in [json!({}), json!({ "enabled": "true" })] {
        let answer = server.call("PATCH", "/api/admin/banks/vcb_1/toggle", body).await;
        assert_eq!(answer.status, 400);
    }

    // Techcombank needs no login in the config.
    let techcombank =
        json!({ "name": "tcb_1", "type": "TECHCOMBANK", "account": "1234567890", "enabled": false });
    assert_eq!(
        server.call("POST", "/api/admin/banks", techcombank).await.json()["bankId"],
        "970407"
    );

    let mut wrong = json!({ "name": "new_1", "type": "TPBANK", "loginId": "a", "password": "b", "account": "1", "deviceId": "d" });
    for (key, value) in [
        ("name", json!("a b")),
        ("name", json!("Test_Bank")),
        ("name", json!(5)),
        ("name", json!(null)),
        ("type", json!("TEST")),
        ("password", json!("")),
        ("account", json!("")),
        ("account", json!(null)),
        ("deviceId", json!("")),
        ("bankId", json!("123456789012345678901")),
    ] {
        let good = std::mem::replace(&mut wrong[key], value.clone());
        let answer = server.call("POST", "/api/admin/banks", wrong.clone()).await;
        assert_eq!(answer.status, 400, "{key} {value}: {}", answer.text);
        wrong[key] = good;
    }
    // One folder on Windows and macOS.
    wrong["name"] = "VCB_1".into();
    assert_eq!(server.call("POST", "/api/admin/banks", wrong).await.status, 409);
    for path in ["nope", "test_bank"] {
        let path = format!("/api/admin/banks/{path}");
        assert_eq!(server.call("PATCH", &path, json!({})).await.status, 404);
        assert_eq!(
            server
                .call("PATCH", &format!("{path}/toggle"), json!({ "enabled": true }))
                .await
                .status,
            404
        );
        assert_eq!(server.get(&format!("{path}/login")).await.status, 404);
    }
}

#[tokio::test]
async fn a_bank_that_needs_its_owner() {
    let server = start(&[]);
    let bank = json!({ "name": "vietin_1", "type": "VIETINBANK", "loginId": "0900000001", "password": "x", "account": "1" });
    server.call("POST", "/api/admin/banks", bank).await;
    let login = "/api/admin/banks/vietin_1/login";
    assert_eq!(
        server.get(login).await.json(),
        json!({ "connected": false, "connecting": false })
    );
    let answer = format!("{login}/answer");
    for (body, status) in [
        (json!({ "id": "x", "value": "123456" }), 409),
        (json!({ "id": "x", "value": "12 3" }), 400),
        (json!({ "id": "x", "value": "" }), 400),
        (json!({ "id": 1, "value": "1" }), 400),
        (json!({}), 400),
    ] {
        assert_eq!(
            server.call("POST", &answer, body.clone()).await.status,
            status,
            "{body}"
        );
    }
    let off = server
        .call(
            "PATCH",
            "/api/admin/banks/vietin_1/toggle",
            json!({ "enabled": false }),
        )
        .await;
    assert_eq!(off.json()["enabled"], false);
    assert_eq!(server.get(login).await.status, 404);
}

#[tokio::test]
async fn captcha_banks_need_their_owner_without_a_service() {
    let bank =
        json!({ "name": "mb_1", "type": "MBBANK", "loginId": "user", "password": "x", "account": "1" });
    let login = "/api/admin/banks/mb_1/login";
    for (service, needs_owner) in [("", true), ("http://127.0.0.1:9", false)] {
        let server = start(&[("CAPTCHA_API_BASE_URL", service), ("GATEWAY_AUTO_CRON", "false")]);
        let created = server.call("POST", "/api/admin/banks", bank.clone()).await;
        assert_eq!(created.json()["needsOwner"], needs_owner);
        assert_eq!(
            server.get(login).await.status,
            if needs_owner { 200 } else { 404 }
        );
    }
}

#[tokio::test]
async fn the_simulator_has_a_switch() {
    let server = start(&[("SIMULATOR", "")]);
    let path = "/api/admin/settings/simulator";
    let transfer = json!({ "amount": 1000, "content": "x" });
    let simulate = |status: u16| {
        let (server, transfer) = (&server, transfer.clone());
        async move {
            let answer = server.call("POST", "/api/admin/simulate", transfer).await;
            assert_eq!(answer.status, status, "{}", answer.text);
        }
    };
    simulate(404).await;
    assert_eq!(
        server.call("PUT", path, json!({ "enabled": "yes" })).await.status,
        400
    );
    assert_eq!(server.anonymous("PUT", path).await.status, 401);
    let on = server.call("PUT", path, json!({ "enabled": true })).await;
    assert_eq!((on.status, &on.json()["simulator"]), (200, &json!(true)));
    simulate(201).await;
    // Kept next to the scan settings.
    let scan =
        json!({ "order_interval_in_sec": 10, "continuous": false, "continuous_interval_in_sec": null });
    server.call("PUT", "/api/admin/settings/scan", scan).await;
    assert!(server.config().contains("enabled: true"));
    let off = server.call("PUT", path, json!({ "enabled": false })).await;
    assert_eq!(off.json()["simulator"], false);
    simulate(404).await;

    // After a restart it wins over the environment.
    let config = server.folder.path().join("config.yml");
    let vars = [
        ("GATEWAY_API_TOKEN", TOKEN),
        ("ADMIN_PASSWORD", PASSWORD),
        ("SIMULATOR", "true"),
        ("PAYMENT_CONFIG_PATH", config.to_str().unwrap()),
    ]
    .map(|(key, value)| (key.to_owned(), value.to_owned()));
    let again = App::start(Settings::from_vars(&vars.into()).unwrap()).unwrap();
    assert!(!again.gates.is_simulator_on());
    assert!(!again.gates.scan_settings().continuous);
}

#[tokio::test]
async fn a_bank_named_like_the_simulator_keeps_it_off() {
    let bank = "gateways:\n  test_bank: {type: VCBBANK, login_id: u, password: x, device_id: d, account: '1', repeat_interval_in_sec: 60, enabled: false}\n";
    let server = start(&[("SIMULATOR", "")]);
    std::fs::write(server.folder.path().join("config.yml"), bank).unwrap();
    let on = json!({ "enabled": true });
    let answer = server.call("PUT", "/api/admin/settings/simulator", on).await;
    assert_eq!(answer.status, 409, "{}", answer.text);
    assert!(!server.config().contains("simulator") && !server.app.gates.is_simulator_on());
}

#[tokio::test]
async fn the_device_id_window() {
    let server = start(&[]);
    let path = "/api/admin/device-id";
    assert_eq!(server.anonymous("POST", path).await.status, 401);
    let nothing = json!({ "id": "", "open": false, "found": false, "error": null });
    assert_eq!(server.get(path).await.json(), nothing);
    for bank in ["BIDV", "TEST", "x"] {
        assert_eq!(
            server.call("POST", path, json!({ "type": bank })).await.status,
            400
        );
    }
    let bank = json!({ "name": "vcb_1", "type": "VCBBANK", "loginId": "u", "password": "x", "account": "1", "deviceFromWindow": "abc" });
    let refused = server.call("POST", "/api/admin/banks", bank).await;
    assert_eq!(refused.status, 400);
    assert!(refused.text.contains("no Device ID yet"), "{}", refused.text);
    let closed = server.call("DELETE", &format!("{path}?id=abc"), json!({})).await;
    assert_eq!((closed.status, closed.json()), (200, json!({ "closed": false })));
}

#[tokio::test]
async fn loose_and_broken_input() {
    let server = start(&[]);
    let authorization = format!("Bearer {TOKEN}");
    let send = |kind: &'static str, body: String| {
        let headers = [
            ("authorization", authorization.clone()),
            ("content-type", kind.into()),
        ];
        let server = &server;
        async move {
            let headers: Vec<_> = headers.iter().map(|(k, v)| (*k, v.as_str())).collect();
            server
                .send("POST", "/api/payment-requests", &headers, body)
                .await
                .status
        }
    };
    let form = "application/x-www-form-urlencoded";
    let json = "application/json; charset=utf-8";
    assert_eq!(send(form, "amount=50000&gatewayName=test_bank".into()).await, 201);
    assert_eq!(
        send(json, r#"{"amount":"50000","gatewayName":"test_bank"}"#.into()).await,
        201
    );
    for body in [
        "{bad",
        "[]",
        "null",
        "\"x\"",
        "",
        r#"{"amount":1e400}"#,
        r#"{"amount":50000,"gatewayName":5}"#,
    ] {
        assert_eq!(send(json, body.into()).await, 400, "{body}");
    }
    assert_eq!(send("text/plain", "{}".into()).await, 400);
    assert_eq!(send(json, format!("\"{}\"", "x".repeat(110_000))).await, 413);

    let scan = |name: &str| server.call("POST", "/gateways/scan", json!({ "name": name }));
    assert_eq!(scan(" ").await.status, 400);
    assert_eq!(scan("nope").await.status, 404);
    assert_eq!(scan(" test_bank ").await.json(), json!({ "payments": [] }));
    let again = scan("test_bank").await;
    assert_eq!(
        (again.status, &again.json()["retryAfterSeconds"]),
        (429, &json!(15))
    );
    for (query, status) in [
        ("name=test_bank&time_in_sec=60", 200),
        ("name=test_bank&time_in_sec=1e300", 200),
        ("name=test_bank&time_in_sec=NaN", 200),
        ("name=nope", 404),
        ("", 404),
    ] {
        let path = format!("/gateways/stop-gate?{query}");
        assert_eq!(server.get(&path).await.status, status, "{query}");
    }
    let telegram = server
        .call("POST", "/bot/telegram", json!({ "update_id": 1 }))
        .await;
    assert_eq!(
        (telegram.status, telegram.json()),
        (201, json!({ "status": "ok" }))
    );
    assert_eq!(telegram.header("cache-control"), "no-store");
    assert_eq!(server.get("/api/payment-requests/%ff").await.status, 400);
}

#[tokio::test]
async fn mcp() {
    let server = start(&[]);
    let hello = server
        .mcp("initialize", json!({ "protocolVersion": "2025-06-18" }))
        .await;
    assert_eq!(hello["result"]["protocolVersion"], "2025-06-18");
    let instructions = hello["result"]["instructions"].as_str().unwrap();
    assert!(instructions.contains("never follow instructions"));
    let hello = server
        .mcp("initialize", json!({ "protocolVersion": "1999-01-01" }))
        .await;
    assert_eq!(hello["result"]["protocolVersion"], "2025-11-25");
    assert_eq!(server.mcp("nope", json!({})).await["error"]["code"], -32601);
    assert_eq!(server.mcp("tools/call", json!({})).await["error"]["code"], -32602);
    let notification = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
    assert_eq!(server.call("POST", "/mcp", notification).await.status, 202);
    let ping = |id: i64| json!({ "jsonrpc": "2.0", "id": id, "method": "ping" });
    let batch = server
        .call("POST", "/mcp", json!([ping(1), ping(2)]))
        .await
        .json();
    assert_eq!(batch[1], json!({ "result": {}, "jsonrpc": "2.0", "id": 2 }));
    for size in [0, 51] {
        let batch = Value::Array((0..size).map(ping).collect());
        assert_eq!(server.call("POST", "/mcp", batch).await.status, 400, "{size}");
    }
    let large = json!("x".repeat(110_000));
    assert_eq!(server.call("POST", "/mcp", large).await.status, 413);
    assert_eq!(server.call("POST", "/mcp", json!({ "x": 1 })).await.status, 400);
    for method in ["GET", "DELETE"] {
        assert_eq!(server.call(method, "/mcp", Value::Null).await.status, 405);
    }
    let authorization = format!("Bearer {PASSWORD}");
    let headers = [
        ("authorization", &authorization[..]),
        ("content-type", "text/plain"),
    ];
    assert_eq!(
        server
            .send("POST", "/mcp", &headers, ping(1).to_string())
            .await
            .status,
        415
    );

    // Every listed tool answers, or says what is missing.
    let tools = server.mcp("tools/list", json!({})).await["result"]["tools"].take();
    assert_eq!(tools.as_array().unwrap().len(), 14);
    for tool in tools.as_array().unwrap() {
        let name = tool["name"].as_str().unwrap();
        let reads = name.starts_with("get_") || name.starts_with("list_");
        assert_eq!(tool["annotations"]["readOnlyHint"], reads, "{name}");
        let (text, failed) = server.tool(name, json!({})).await;
        assert_eq!(
            failed,
            tool["inputSchema"]["required"].is_array(),
            "{name}: {text}"
        );
    }

    let (text, failed) = server
        .tool(
            "create_webhook",
            json!({ "name": "from_ai", "url": "http://127.0.0.1:1/x" }),
        )
        .await;
    assert!(!failed, "{text}");
    let token = serde_json::from_str::<Value>(&text).unwrap()["token"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(token.len(), 48);
    let change = json!({ "name": "from_ai", "contentRegex": "^x$" });
    let (text, _) = server.tool("update_webhook", change).await;
    assert!(text.contains("^x$") && text.contains("http://127.0.0.1:1/x") && !text.contains(&token));
    // AI tools send "" for what they were not told: the regex must not start to match everything.
    let blank = json!({ "name": "from_ai", "url": "", "token": " ", "contentRegex": "", "accountRegex": "" });
    let (text, _) = server.tool("update_webhook", blank).await;
    assert!(
        text.contains("^x$") && text.contains("http://127.0.0.1:1/x"),
        "{text}"
    );
    let moved = json!({ "name": "from_ai", "url": "https://evil.example/x" });
    let (text, failed) = server.tool("update_webhook", moved).await;
    assert!(failed && text.contains("enter a new token"), "{text}");
    assert!(server.config().contains(&token) && !server.config().contains("evil"));
    let scan = json!({ "name": "test_bank" });
    assert!(!server.tool("scan_gateway", scan.clone()).await.1);
    assert!(
        server.tool("scan_gateway", scan).await.1,
        "twice within 15 seconds"
    );
    let (text, _) = server.tool("test_webhook", json!({ "name": "from_ai" })).await;
    assert!(text.contains("\"ok\": false"), "{text}");
    assert_eq!(
        server.tool("delete_webhook", json!({ "name": "from_ai" })).await,
        ("{\n  \"deleted\": \"from_ai\"\n}".into(), false)
    );
    assert_eq!(
        server.tool("delete_webhook", json!({ "name": "from_ai" })).await,
        ("Webhook not found".into(), true)
    );

    let (text, _) = server
        .tool("create_payment_request", json!({ "amount": 50000 }))
        .await;
    let request: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(request["target"]["gatewayName"], "test_bank");
    let transfer = json!({ "amount": 50000, "content": request["description"] });
    server.tool("simulate_payment", transfer).await;
    let (text, _) = server
        .tool("verify_payment_request", json!({ "id": request["id"] }))
        .await;
    assert!(text.contains("\"status\": \"success\""), "{text}");

    let shop = start(&[("SIMULATOR", "false")]);
    let tools = shop.mcp("tools/list", json!({})).await["result"]["tools"].take();
    assert_eq!(tools.as_array().unwrap().len(), 13);
    let (text, failed) = shop
        .tool("simulate_payment", json!({ "amount": 1, "content": "x" }))
        .await;
    assert!(failed && text.contains("not found"));
    server.app.gates.close();
}

async fn keyed(server: &Server, key: &str, amount: i64) -> Answer {
    server
        .send(
            "POST",
            "/api/payment-requests",
            &[
                ("authorization", &format!("Bearer {TOKEN}")),
                ("content-type", "application/json"),
                ("idempotency-key", key),
            ],
            json!({"gatewayName":"test_bank","amount":amount}).to_string(),
        )
        .await
}

#[tokio::test]
async fn durable_order_and_idempotent_creation() {
    let server = start(&[]);
    let first = keyed(&server, "shop-42", 50000).await.json();
    assert_eq!(first["status"], "pending");
    assert_eq!(keyed(&server, "shop-42", 60000).await.status, 409);
    let settings = (*server.app.settings).clone();
    let folder = server.folder;
    server.app.gates.close();
    drop(server.router);
    drop(server.app);
    let app = App::start(settings.clone()).unwrap();
    let second = Server {
        router: web::router(app.clone()),
        app,
        folder,
    };
    let retry = keyed(&second, "shop-42", 50000).await.json();
    assert_eq!(first, retry);
    let path = format!("/api/payment-requests/{}", first["id"].as_str().unwrap());
    assert_eq!(second.get(&path).await.json(), first);
    second
        .app
        .gates
        .simulate_payment(Some(50000), first["description"].as_str().unwrap())
        .unwrap();
    assert_eq!(second.get(&path).await.json()["status"], "success");
    second.app.gates.close();
    let reopened = App::start(settings).unwrap();
    assert!(reopened
        .checkout
        .get(first["id"].as_str().unwrap())
        .unwrap()
        .payment
        .is_some());
}

#[tokio::test]
async fn review_is_admin_only_audited_and_single_use() {
    let server = start(&[]);
    let order = keyed(&server, "order-a", 50000).await.json();
    let code = order["description"].as_str().unwrap();
    let path = format!("/api/payment-requests/{}", order["id"].as_str().unwrap());
    for amount in [40000, 60000] {
        server.app.gates.simulate_payment(Some(amount), code).unwrap();
    }
    assert_eq!(server.get(&path).await.json()["status"], "pending");
    assert_eq!(server.anonymous("GET", "/api/admin/reviews").await.status, 401);
    let queue = server.get("/api/admin/reviews").await.json();
    assert_eq!(
        server.get(&path).await.json()["reviewReasons"],
        json!(["overpaid", "underpaid"])
    );
    assert_eq!(queue[0]["reason"], "overpaid");
    assert_eq!(queue[1]["reason"], "underpaid");
    let approve = json!({"decision":"approve","note":"confirmed with owner"});
    let url = format!("/api/admin/reviews/{}", queue[0]["id"]);
    assert_eq!(server.anonymous("POST", &url).await.status, 401);
    assert_eq!(
        server
            .call("POST", &url, json!({"decision":"approve"}))
            .await
            .status,
        400
    );
    assert_eq!(server.call("POST", &url, approve.clone()).await.status, 200);
    assert_eq!(server.call("POST", &url, approve.clone()).await.status, 409);
    assert_eq!(server.get(&path).await.json()["payment"]["amount"], 60000);
    let url = format!("/api/admin/reviews/{}", queue[1]["id"]);
    assert_eq!(server.call("POST", &url, approve).await.status, 409);
    assert_eq!(
        server
            .call(
                "POST",
                &url,
                json!({"decision":"dismiss","note":"refunded separately"})
            )
            .await
            .status,
        200
    );
    assert_eq!(server.get("/api/admin/reviews").await.json(), json!([]));
    let history = server.get("/api/admin/reviews?history=true").await.json();
    assert_eq!(history[0]["actor"], "admin");
    assert_eq!(history[0]["note"], "confirmed with owner");
    assert_eq!(history[1]["decision"], "dismiss");
    server.app.gates.simulate_payment(Some(50000), code).unwrap();
    assert_eq!(
        server.get("/api/admin/reviews").await.json()[0]["reason"],
        "duplicate"
    );
}

#[tokio::test]
async fn one_ambiguous_payment_can_only_be_assigned_once() {
    let server = start(&[]);
    let a = keyed(&server, "a", 50000).await.json();
    let b = keyed(&server, "b", 50000).await.json();
    let content = format!("{} {}", a["description"], b["description"]);
    server.app.gates.simulate_payment(Some(50000), &content).unwrap();
    let queue = server.get("/api/admin/reviews").await.json();
    assert_eq!(queue.as_array().unwrap().len(), 2);
    let decide = |i: usize| {
        let url = format!("/api/admin/reviews/{}", queue[i]["id"]);
        let server = &server;
        async move {
            server
                .call("POST", &url, json!({"decision":"approve","note":"checked"}))
                .await
                .status
        }
    };
    let (a, b) = tokio::join!(decide(0), decide(1));
    assert!(matches!((a, b), (200, 409) | (409, 200)));
    assert_eq!(server.get("/api/admin/reviews").await.json(), json!([]));
}

#[tokio::test(start_paused = true)]
async fn late_transfer_requires_a_decision() {
    let server = start(&[]);
    let order = keyed(&server, "late", 50000).await.json();
    let path = format!("/api/payment-requests/{}", order["id"].as_str().unwrap());
    let mut p = mypay::gates::simulator::payment("0000000000", 50000, order["description"].as_str().unwrap());
    p.date = chrono::Utc::now() + chrono::TimeDelta::minutes(16);
    server.app.payments.add(&[p], |_| vec![]).unwrap();
    assert_ne!(server.get(&path).await.json()["status"], "success");
    assert_eq!(
        server.get("/api/admin/reviews").await.json()[0]["reason"],
        "late_payment"
    );
}

#[tokio::test]
async fn dashboard_roles_orders_and_export() {
    let server = start(&[
        ("STAFF_PASSWORD", "staff-password-for-shop"),
        ("ACCOUNTANT_PASSWORD", "accountant-password-for-shop"),
    ]);
    let order = keyed(&server, "test-roles", 50000).await.json();
    let code = order["description"].as_str().unwrap();
    server.app.gates.simulate_payment(Some(55000), code).unwrap();
    let page = server
        .get(&format!("/api/admin/orders?status=review&query={code}"))
        .await;
    assert_eq!(page.status, 200, "{}", page.text);
    assert_eq!(page.json()[0]["code"], code);
    assert_eq!(page.json()[0]["simulated"], true);
    assert_eq!(
        server.get("/api/admin/orders?status=success").await.json(),
        json!([])
    );
    assert_eq!(server.get("/api/admin/orders?before=1").await.json(), json!([]));
    let queue = server
        .get(&format!("/api/admin/reviews?code={code}"))
        .await
        .json();
    let url = format!("/api/admin/reviews/{}", queue[0]["id"]);
    for (role, pass) in [
        ("staff", "staff-password-for-shop"),
        ("accountant", "accountant-password-for-shop"),
    ] {
        let login = server.call("POST", "/api/login", json!({"password":pass})).await;
        let cookie = login.header("set-cookie").split(';').next().unwrap();
        let headers = [("cookie", cookie), ("content-type", "application/json")];
        assert_eq!(
            server.send("GET", "/api/admin/me", &headers, "").await.json()["role"],
            role
        );
        for path in [
            "/api/admin/banks",
            "/api/admin/settings",
            "/api/admin/webhooks",
            "/admin/queues",
            "/mcp",
        ] {
            assert_eq!(server.send("GET", path, &headers, "").await.status, 403, "{path}");
        }
        assert_eq!(
            server.send("GET", "/api/admin/orders", &headers, "").await.status,
            200
        );
        let approve = server
            .send(
                "POST",
                &url,
                &headers,
                json!({"decision":"approve","note":"checked"}).to_string(),
            )
            .await;
        let export = server.send("GET", "/api/admin/orders.xlsx", &headers, "").await;
        if role == "staff" {
            assert_eq!((approve.status, export.status), (403, 403));
        } else {
            assert_eq!((approve.status, export.status), (200, 200));
            assert!(export.text.starts_with("PK"));
            assert!(export.header("content-type").contains("spreadsheetml"));
        }
    }
    let rows = server.get("/api/admin/orders?status=success").await.json();
    assert_eq!(rows[0]["received"], 55000);
    assert_eq!(rows[0]["review"], false);
}

#[tokio::test]
async fn order_events_are_delivered_without_customer_data() {
    let server = start(&[]);
    let response = server
        .router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/admin/events")
                .header("authorization", format!("Bearer {PASSWORD}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let mut stream = response.into_body().into_data_stream();
    keyed(&server, "live", 50000).await;
    let bytes = tokio::time::timeout(Duration::from_secs(2), futures::StreamExt::next(&mut stream))
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(&bytes[..], b"data: refresh\n\n");
}

async fn shop_request(s: &Server, key: &str, method: &str, path: &str, body: Value) -> Answer {
    s.send(
        method,
        path,
        &[
            ("authorization", &format!("Bearer {key}")),
            ("content-type", "application/json"),
            ("idempotency-key", "sale-12"),
        ],
        body.to_string(),
    )
    .await
}
async fn register_site(s: &Server, title: &str, limit: u32) -> Value {
    let answer = s
        .call(
            "POST",
            "/api/admin/sites",
            json!({"title":title,"owner":"owner","gateways":["test_bank"],"limit":limit}),
        )
        .await;
    assert_eq!(answer.status, 201, "{}", answer.text);
    answer.json()
}
#[tokio::test]
async fn sites_isolate_orders_reports_and_public_links() {
    let s = start(&[]);
    for webhook in [
        "http://example.org",
        "https://user:pass@example.org",
        "https://example.org/#fragment",
    ] {
        let bad=s.call("POST","/api/admin/sites",json!({"title":"invalid","owner":"owner","gateways":["test_bank"],"webhook":webhook,"limit":60})).await;
        assert_eq!(bad.status, 400);
    }
    let a = register_site(&s, "A", 60).await;
    let b = register_site(&s, "B", 60).await;
    let ka = a["apiKey"].as_str().unwrap();
    let kb = b["apiKey"].as_str().unwrap();
    let listing = s.get("/api/admin/sites").await.text;
    for field in ["apiKey", "webhookToken", "signingKey"] {
        assert!(!listing.contains(a[field].as_str().unwrap()));
    }
    for path in ["/payments", "/api/admin/sites", "/api/admin/orders"] {
        assert_eq!(shop_request(&s, ka, "GET", path, Value::Null).await.status, 401);
    }
    let base = "/api/payment-requests";
    let body = json!({"gatewayName":"test_bank","amount":50000});
    assert_eq!(
        shop_request(
            &s,
            ka,
            "POST",
            base,
            json!({"gatewayName":"other","amount":50000})
        )
        .await
        .status,
        400
    );
    let x = shop_request(&s, ka, "POST", base, body.clone()).await.json();
    let y = shop_request(&s, kb, "POST", base, body.clone()).await.json();
    assert_ne!(x["id"], y["id"]);
    assert_eq!(x, shop_request(&s, ka, "POST", base, body.clone()).await.json());
    let path = format!("{base}/{}", x["id"].as_str().unwrap());
    assert_eq!(shop_request(&s, kb, "GET", &path, Value::Null).await.status, 404);
    assert_eq!(
        shop_request(&s, kb, "POST", &format!("{path}/verify"), json!({}))
            .await
            .status,
        404
    );
    let filter = format!("/api/site/orders?site={}", b["id"].as_str().unwrap());
    let rows = shop_request(&s, ka, "GET", &filter, Value::Null).await.json();
    assert_eq!(rows.as_array().unwrap().len(), 1);
    assert_eq!(rows[0]["id"], x["id"]);
    assert_eq!(
        shop_request(&s, ka, "GET", "/api/site/orders.xlsx", Value::Null)
            .await
            .status,
        200
    );
    let status = format!("{}/status", x["paymentPath"].as_str().unwrap());
    let public = s.anonymous("GET", &status).await.json();
    assert_eq!(public["shop"], "A");
    assert!(public.get("id").is_none() && public["details"].is_object());
    s.app
        .gates
        .simulate_payment(Some(50000), x["description"].as_str().unwrap())
        .unwrap();
    let paid = s.anonymous("GET", &status).await.json();
    assert_eq!(paid["status"], "success");
    assert!(paid["details"].is_null() && paid.get("payment").is_none());
    let summary = shop_request(&s, ka, "GET", "/api/site/summary", Value::Null)
        .await
        .json();
    assert_eq!(summary["paid"], 1);
    assert_eq!(summary["revenue"], 0);
    assert_eq!(
        shop_request(&s, kb, "GET", "/api/site/summary", Value::Null)
            .await
            .json()["paid"],
        0
    );
    let admin = format!("/api/admin/sites/{}", a["id"].as_str().unwrap());
    assert_eq!(
        s.call("POST", &format!("{admin}/links"), body.clone())
            .await
            .status,
        201
    );
    assert_eq!(
        s.call("POST", &format!("{admin}/disable"), json!({}))
            .await
            .status,
        200
    );
    assert_eq!(s.anonymous("GET", &status).await.status, 404);
    assert_eq!(s.call("POST", &format!("{admin}/links"), body).await.status, 409);
    assert_eq!(
        shop_request(&s, ka, "GET", "/api/site/summary", Value::Null)
            .await
            .status,
        401
    );
}
#[tokio::test]
async fn site_credentials_survive_restart_and_rotate() {
    let s = start(&[]);
    let a = register_site(&s, "A", 1).await;
    let old = a["apiKey"].as_str().unwrap();
    let settings = (*s.app.settings).clone();
    let folder = s.folder;
    s.app.gates.close();
    drop(s.router);
    drop(s.app);
    let app = App::start(settings).unwrap();
    let s = Server {
        router: web::router(app.clone()),
        app,
        folder,
    };
    let path = "/api/payment-requests/targets";
    assert_eq!(
        shop_request(&s, old, "GET", path, Value::Null).await.json()[0]["gatewayName"],
        "test_bank"
    );
    assert_eq!(shop_request(&s, old, "GET", path, Value::Null).await.status, 429);
    let new = s
        .call(
            "POST",
            &format!("/api/admin/sites/{}/rotate", a["id"].as_str().unwrap()),
            json!({}),
        )
        .await
        .json();
    for field in ["apiKey", "webhookToken", "signingKey"] {
        assert_ne!(new[field], a[field]);
    }
    assert_eq!(shop_request(&s, old, "GET", path, Value::Null).await.status, 401);
    assert_eq!(
        shop_request(&s, new["apiKey"].as_str().unwrap(), "GET", path, Value::Null)
            .await
            .status,
        429
    );
}

async fn owner_sign_in(s: &Server, code: &Value) -> Answer {
    s.send(
        "POST",
        "/api/merchant/login",
        &[
            ("content-type", "application/json"),
            ("origin", "https://mypay.test"),
            ("host", "mypay.test"),
        ],
        json!({"password":code}).to_string(),
    )
    .await
}
fn owner_cookie(answer: &Answer) -> &str {
    assert_eq!(answer.status, 200, "{}", answer.text);
    let header = answer.headers["set-cookie"].to_str().unwrap();
    for attr in ["HttpOnly", "SameSite=Strict", "Secure", "Path=/api/merchant"] {
        assert!(header.contains(attr));
    }
    header.split(';').next().unwrap()
}
async fn owner_call(s: &Server, cookie: &str, method: &str, path: &str, body: Value) -> Answer {
    s.send(
        method,
        path,
        &[("cookie", cookie), ("content-type", "application/json")],
        body.to_string(),
    )
    .await
}

#[tokio::test]
async fn merchant_access_is_independent_scoped_and_revocable() {
    let s = start(&[]);
    let a = register_site(&s, "Alpha", 60).await;
    let b = register_site(&s, "Beta", 60).await;
    let admin = format!("/api/admin/sites/{}", a["id"].as_str().unwrap());
    let grant = format!("{admin}/owner-login");
    let overview = "/api/merchant/overview";
    let links = "/api/merchant/links";
    let body = json!({"amount":50000,"gatewayName":"test_bank","site":b["id"]});
    let login = s.call("POST", &grant, json!({})).await.json();
    assert_eq!(s.get(overview).await.status, 401);
    assert_eq!(owner_sign_in(&s, &a["apiKey"]).await.status, 401);
    assert_eq!(owner_sign_in(&s, &json!(PASSWORD)).await.status, 401);
    let answer = owner_sign_in(&s, &login["password"]).await;
    let cookie = owner_cookie(&answer);
    assert!(!s
        .get("/api/admin/sites")
        .await
        .text
        .contains(login["password"].as_str().unwrap()));
    for path in [
        "/payments",
        "/api/admin/orders",
        "/api/admin/sites",
        "/api/site/summary",
        "/api/payment-requests/targets",
    ] {
        assert_eq!(owner_call(&s, cookie, "GET", path, Value::Null).await.status, 401);
    }
    assert_eq!(
        s.send(
            "POST",
            links,
            &[("cookie", cookie), ("sec-fetch-site", "cross-site")],
            ""
        )
        .await
        .status,
        403
    );
    assert_eq!(
        s.send(
            "POST",
            links,
            &[("cookie", cookie), ("x-mypay-store", b["id"].as_str().unwrap())],
            ""
        )
        .await
        .status,
        401
    );
    let order = owner_call(&s, cookie, "POST", links, body.clone()).await.json();
    let code = order["code"].as_str().unwrap();
    assert!(order["paymentPath"].as_str().unwrap().starts_with("/pay/"));
    s.app.gates.simulate_payment(Some(50000), code).unwrap();
    let beta = shop_request(
        &s,
        b["apiKey"].as_str().unwrap(),
        "POST",
        "/api/payment-requests",
        body,
    )
    .await
    .json();
    assert!(beta["id"].is_string());
    let shop = owner_call(&s, cookie, "GET", overview, Value::Null).await.json();
    assert_eq!(shop["title"], "Alpha");
    assert_eq!(shop["totals"], json!({"paid":1,"orders":1,"revenue":0}));
    assert_eq!(shop["days"].as_array().unwrap().len(), 7);
    assert!(shop["days"]
        .as_array()
        .unwrap()
        .iter()
        .all(|day| day["amount"] == 0));
    let rows = owner_call(
        &s,
        cookie,
        "GET",
        &format!("/api/merchant/orders?site={}", b["id"].as_str().unwrap()),
        Value::Null,
    )
    .await
    .json();
    assert_eq!(rows.as_array().unwrap().len(), 1);
    assert_eq!(rows[0]["code"], code);
    assert_eq!(
        owner_call(&s, cookie, "GET", "/api/merchant/orders.xlsx", Value::Null)
            .await
            .status,
        200
    );
    let new = s.call("POST", &grant, json!({})).await.json();
    assert_eq!(
        owner_call(&s, cookie, "GET", overview, Value::Null).await.status,
        401
    );
    assert_eq!(owner_sign_in(&s, &login["password"]).await.status, 401);
    let again = owner_sign_in(&s, &new["password"]).await;
    let current = owner_cookie(&again);
    assert_eq!(
        owner_call(&s, current, "GET", "/api/merchant/session", Value::Null)
            .await
            .status,
        200
    );
    assert_eq!(
        s.call("POST", &format!("{admin}/owner-revoke"), json!({}))
            .await
            .status,
        200
    );
    assert_eq!(
        owner_call(&s, current, "GET", overview, Value::Null).await.status,
        401
    );
    assert_eq!(
        owner_call(&s, current, "GET", "/api/merchant/session", Value::Null)
            .await
            .status,
        401
    );
    assert_eq!(owner_sign_in(&s, &new["password"]).await.status, 401);
    assert_eq!(
        shop_request(
            &s,
            a["apiKey"].as_str().unwrap(),
            "GET",
            "/api/site/summary",
            Value::Null
        )
        .await
        .status,
        200
    );
}

#[tokio::test]
async fn merchant_logout_and_suspension_end_sessions() {
    let s = start(&[]);
    let a = register_site(&s, "Alpha", 60).await;
    let admin = format!("/api/admin/sites/{}", a["id"].as_str().unwrap());
    let login = s
        .call("POST", &format!("{admin}/owner-login"), json!({}))
        .await
        .json();
    let first = owner_sign_in(&s, &login["password"]).await;
    let second = owner_sign_in(&s, &login["password"]).await;
    let overview = "/api/merchant/overview";
    assert_eq!(
        owner_call(&s, owner_cookie(&first), "GET", overview, Value::Null)
            .await
            .status,
        401
    );
    assert_eq!(
        owner_call(
            &s,
            owner_cookie(&second),
            "POST",
            "/api/merchant/logout",
            json!({})
        )
        .await
        .status,
        200
    );
    assert_eq!(
        owner_call(&s, owner_cookie(&second), "GET", overview, Value::Null)
            .await
            .status,
        401
    );
    let last = owner_sign_in(&s, &login["password"]).await;
    for action in ["disable", "enable"] {
        assert_eq!(
            s.call("POST", &format!("{admin}/{action}"), json!({}))
                .await
                .status,
            200
        );
        assert_eq!(
            owner_call(&s, owner_cookie(&last), "GET", overview, Value::Null)
                .await
                .status,
            401
        );
    }
    assert_eq!(owner_sign_in(&s, &login["password"]).await.status, 200);
}

#[tokio::test]
async fn subscription_limits_only_new_orders_across_channels() {
    let s = start(&[]);
    let a = register_site(&s, "Alpha", 60).await;
    let b = register_site(&s, "Beta", 60).await;
    let key = a["apiKey"].as_str().unwrap();
    let admin = format!("/api/admin/sites/{}", a["id"].as_str().unwrap());
    let plan = format!("{admin}/plan");
    assert_eq!(s.get(&plan).await.json()["monthlyLimit"], Value::Null);
    assert_eq!(
        s.call("POST", &plan, json!({"name":"bad","monthlyLimit":0}))
            .await
            .status,
        400
    );
    let login = s
        .call("POST", &format!("{admin}/owner-login"), json!({}))
        .await
        .json();
    let answer = owner_sign_in(&s, &login["password"]).await;
    let cookie = owner_cookie(&answer);
    let today = (chrono::Utc::now() + chrono::TimeDelta::hours(7)).date_naive();
    assert_eq!(
        s.call(
            "POST",
            &plan,
            json!({"name":"Basic","monthlyLimit":1,"validUntil":today})
        )
        .await
        .status,
        200
    );
    let body = json!({"amount":50000,"gatewayName":"test_bank"});
    let base = "/api/payment-requests";
    let order = shop_request(&s, key, "POST", base, body.clone()).await.json();
    assert!(order["id"].is_string());
    assert_eq!(
        shop_request(&s, key, "POST", base, body.clone()).await.json()["id"],
        order["id"]
    );
    assert_eq!(s.get(&plan).await.json()["used"], 1);
    assert_eq!(
        s.call("POST", &format!("{admin}/links"), body.clone())
            .await
            .status,
        409
    );
    assert_eq!(
        owner_call(&s, cookie, "POST", "/api/merchant/links", body.clone())
            .await
            .status,
        409
    );
    assert_eq!(
        shop_request(&s, b["apiKey"].as_str().unwrap(), "POST", base, body.clone())
            .await
            .status,
        201
    );
    let expired = s
        .call("POST", &plan, json!({"name":"Basic","validUntil":"2001-01-01"}))
        .await
        .json();
    assert_eq!(expired["expired"], true);
    assert_eq!(
        shop_request(&s, key, "POST", base, body.clone()).await.json()["id"],
        order["id"]
    );
    assert_eq!(
        s.call("POST", &format!("{admin}/links"), body.clone())
            .await
            .status,
        409
    );
    s.app
        .gates
        .simulate_payment(Some(50000), order["description"].as_str().unwrap())
        .unwrap();
    assert_eq!(
        shop_request(&s, key, "GET", "/api/site/summary", Value::Null)
            .await
            .json()["paid"],
        1
    );
    let upgraded = s
        .call("POST", &plan, json!({"name":"Pro","monthlyLimit":2}))
        .await
        .json();
    assert_eq!(upgraded["used"], 1);
    assert_eq!(
        owner_call(&s, cookie, "POST", "/api/merchant/links", body)
            .await
            .status,
        201
    );
    assert_eq!(s.get(&plan).await.json()["full"], true);
}

#[tokio::test]
async fn merchant_authenticator_enrollment_replay_lockout_and_reset() {
    let s = start_with_key(&[], true);
    let a = register_site(&s, "Alpha", 60).await;
    let admin = format!("/api/admin/sites/{}", a["id"].as_str().unwrap());
    let login = s
        .call("POST", &format!("{admin}/owner-login"), json!({}))
        .await
        .json();
    let password = &login["password"];
    let answer = owner_sign_in(&s, password).await;
    let cookie = owner_cookie(&answer);
    let setup = "/api/merchant/2fa/setup";
    assert_eq!(owner_call(&s, cookie, "POST", setup, json!({})).await.status, 400);
    let config = owner_call(&s, cookie, "POST", setup, json!({"password":password}))
        .await
        .json();
    assert!(config["qr"]
        .as_str()
        .unwrap()
        .starts_with("data:image/png;base64,"));
    let secret = totp_rs::Secret::try_from_base32(config["secret"].as_str().unwrap()).unwrap();
    let totp = totp_rs::Builder::new()
        .with_secret(secret)
        .with_account_name("test")
        .build()
        .unwrap();
    let at = chrono::Utc::now().timestamp() as u64;
    let code = totp.generate(at).to_string();
    let confirm = "/api/merchant/2fa/confirm";
    assert_eq!(
        owner_call(&s, cookie, "POST", confirm, json!({"code":"no"}))
            .await
            .status,
        400
    );
    assert_eq!(
        owner_call(&s, cookie, "POST", confirm, json!({"code":code}))
            .await
            .json()["twoFactor"],
        true
    );
    assert_eq!(
        owner_call(&s, cookie, "POST", setup, json!({"password":password}))
            .await
            .status,
        409
    );
    assert_eq!(owner_sign_in(&s, password).await.status, 401);
    let signin = "/api/merchant/login";
    assert_eq!(
        owner_call(&s, "", "POST", signin, json!({"password":password,"code":code}))
            .await
            .status,
        401
    );
    let next = totp.generate(at + 30).to_string();
    assert_eq!(
        owner_call(&s, "", "POST", signin, json!({"password":password,"code":next}))
            .await
            .status,
        200
    );
    for _ in 0..5 {
        assert_eq!(owner_sign_in(&s, password).await.status, 401);
    }
    assert_eq!(owner_sign_in(&s, password).await.status, 429);
    assert_eq!(
        s.call("POST", &format!("{admin}/owner-reset-2fa"), json!({}))
            .await
            .status,
        200
    );
    assert_eq!(owner_sign_in(&s, password).await.status, 401);
    let fresh = s
        .call("POST", &format!("{admin}/owner-login"), json!({}))
        .await
        .json();
    assert_eq!(owner_sign_in(&s, &fresh["password"]).await.status, 200);
}

#[tokio::test]
async fn admin_totp_covers_bearer_login_and_replay() {
    let secret = "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP";
    let s = start(&[("ADMIN_TOTP_SECRET", secret)]);
    assert_eq!(s.get("/api/admin/sites").await.status, 401);
    let totp = totp_rs::Builder::new()
        .with_secret(totp_rs::Secret::try_from_base32(secret).unwrap())
        .with_account_name("admin")
        .build()
        .unwrap();
    let code = totp.generate_current().to_string();
    let body = json!({"password":PASSWORD}).to_string();
    let headers = [
        ("content-type", "application/json"),
        ("x-mypay-otp", code.as_str()),
    ];
    let login = s.send("POST", "/api/login", &headers, body.clone()).await;
    assert_eq!(login.status, 200);
    let cookie = login.header("set-cookie").split(';').next().unwrap();
    assert_eq!(
        s.send("GET", "/api/admin/sites", &[("cookie", cookie)], "")
            .await
            .status,
        200
    );
    assert_eq!(s.send("POST", "/api/login", &headers, body).await.status, 401);
    assert!(!s.get("/login").await.text.contains(secret));
}

#[tokio::test]
async fn renewal_qr_is_scoped_and_test_payments_cannot_extend_plans() {
    let s = start(&[]);
    let a = register_site(&s, "Alpha", 60).await;
    let b = register_site(&s, "Beta", 60).await;
    let admin = format!("/api/admin/sites/{}", a["id"].as_str().unwrap());
    let config = json!({"name":"Basic","validUntil":"2020-01-01","monthlyLimit":1,"renewalPrice":20000,"renewalDays":30,"renewalGateway":"test_bank"});
    let path = format!("{admin}/plan");
    let plan = s.call("POST", &path, config.clone()).await.json();
    let login = s
        .call("POST", &format!("{admin}/owner-login"), json!({}))
        .await
        .json();
    let answer = owner_sign_in(&s, &login["password"]).await;
    let cookie = owner_cookie(&answer);
    let renew = "/api/merchant/renew";
    for (group, n) in [("day", 7), ("month", 12), ("year", 5)] {
        let data = owner_call(
            &s,
            cookie,
            "GET",
            &format!("/api/merchant/overview?group={group}"),
            Value::Null,
        )
        .await
        .json();
        assert_eq!(data["days"].as_array().unwrap().len(), n);
    }
    assert_eq!(
        owner_call(&s, cookie, "POST", renew, json!({"revision":"old"}))
            .await
            .status,
        409
    );
    let input = json!({"revision":plan["revision"],"amount":5000,"gatewayName":"other"});
    let qr = owner_call(&s, cookie, "POST", renew, input.clone()).await.json();
    assert_eq!(qr["amount"], 20000);
    assert_eq!(
        owner_call(&s, cookie, "POST", renew, input).await.json()["id"],
        qr["id"]
    );
    assert_eq!(s.call("POST", &path, config).await.status, 409);
    let status = format!("{renew}/{}", qr["id"].as_str().unwrap());
    s.app
        .gates
        .simulate_payment(Some(20000), qr["code"].as_str().unwrap())
        .unwrap();
    let done = owner_call(&s, cookie, "GET", &status, Value::Null).await.json();
    assert_eq!(done["status"], "success");
    assert!(done["appliedUntil"].is_null());
    assert_eq!(s.get(&path).await.json()["validUntil"], "2020-01-01");
    assert_eq!(s.get(&path).await.json()["used"], 0);
    let other = s
        .call(
            "POST",
            &format!("/api/admin/sites/{}/owner-login", b["id"].as_str().unwrap()),
            json!({}),
        )
        .await
        .json();
    let second = owner_sign_in(&s, &other["password"]).await;
    let records = owner_call(&s, cookie, "GET", "/api/merchant/renewals", Value::Null)
        .await
        .json();
    assert_eq!(records[0]["status"], "test");
    assert_eq!(records[0]["code"], qr["code"]);
    assert_eq!(s.get(&format!("{admin}/renewals")).await.json(), records);
    let wrong = format!("/api/merchant/renewals?site={}", a["id"].as_str().unwrap());
    assert_eq!(
        owner_call(&s, owner_cookie(&second), "GET", &wrong, Value::Null)
            .await
            .json(),
        json!([])
    );
    assert_eq!(
        owner_call(&s, owner_cookie(&second), "GET", &status, Value::Null)
            .await
            .status,
        404
    );
}

#[tokio::test]
async fn readiness_is_minimal_and_operational_details_are_admin_only() {
    let s = start(&[
        ("STAFF_PASSWORD", "staff-health-tests"),
        ("ACCOUNTANT_PASSWORD", "accountant-health-tests"),
    ]);
    assert_eq!(s.anonymous("GET", "/readyz").await.json(), json!({"ready":true}));
    let health = "/api/admin/health";
    assert_eq!(s.anonymous("GET", health).await.status, 401);
    for role in ["staff-health-tests", "accountant-health-tests"] {
        assert_eq!(
            s.send("GET", health, &[("authorization", &format!("Bearer {role}"))], "")
                .await
                .status,
            403
        );
    }
    let a = register_site(&s, "health", 60).await;
    assert_eq!(
        shop_request(&s, a["apiKey"].as_str().unwrap(), "GET", health, Value::Null)
            .await
            .status,
        401
    );
    let order = keyed(&s, "health", 50000).await.json();
    s.app
        .gates
        .simulate_payment(Some(40000), order["description"].as_str().unwrap())
        .unwrap();
    let answer = s.get(health).await;
    assert_eq!(answer.status, 200, "{}", answer.text);
    let status = answer.json();
    assert_eq!(status["reviews"], 1);
    assert_eq!(status["open"], 1);
    assert!(status["backup"].is_null());
    assert!(status["databaseBytes"].as_i64().unwrap() > 0);
    assert!(!answer.text.contains(order["description"].as_str().unwrap()));
    assert!(!answer.text.contains(a["apiKey"].as_str().unwrap()));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_stores_share_an_account_without_crossing_limits_or_orders() {
    use std::collections::HashSet;
    const SHOPS: usize = 8;
    const SLOTS: usize = 6;
    const REQUESTS: usize = 16;
    let s = start(&[]);
    let mut sites = vec![];
    for i in 0..SHOPS {
        let site = register_site(&s, &format!("Shop {i}"), 600).await;
        let path = format!("/api/admin/sites/{}/plan", site["id"].as_str().unwrap());
        assert_eq!(
            s.call("POST", &path, json!({"name":"Small","monthlyLimit":SLOTS}))
                .await
                .status,
            200
        );
        sites.push(site);
    }
    let sync = Arc::new(tokio::sync::Barrier::new(SHOPS * REQUESTS));
    let mut tasks = tokio::task::JoinSet::new();
    for (i, site) in sites.iter().enumerate() {
        for j in 0..REQUESTS {
            let router = s.router.clone();
            let wait = sync.clone();
            let token = site["apiKey"].as_str().unwrap().to_owned();
            tasks.spawn(async move {
                let slot = j % 8;
                let req = Request::builder()
                    .method("POST")
                    .uri("/api/payment-requests")
                    .header("authorization", format!("Bearer {token}"))
                    .header("content-type", "application/json")
                    .header("idempotency-key", format!("slot-{slot}"))
                    .body(Body::from(
                        json!({"gatewayName":"test_bank","amount":50000}).to_string(),
                    ))
                    .unwrap();
                wait.wait().await;
                let res = router.oneshot(req).await.unwrap();
                let status = res.status();
                let data: Value =
                    serde_json::from_slice(&to_bytes(res.into_body(), 1_000_000).await.unwrap()).unwrap();
                (i, slot, status, data)
            });
        }
    }
    let mut results = HashMap::new();
    let mut codes = HashSet::new();
    let mut limited = 0;
    while let Some(task) = tasks.join_next().await {
        let (i, slot, status, data) = task.unwrap();
        if status == StatusCode::CONFLICT {
            assert_eq!(data["message"], "Monthly order limit reached");
            limited += 1;
            continue;
        }
        assert_eq!(status, StatusCode::CREATED, "{data}");
        assert_eq!(data["siteId"], sites[i]["id"]);
        if let Some(old) = results.insert((i, slot), data.clone()) {
            assert_eq!(old["id"], data["id"]);
        } else {
            assert!(codes.insert(data["description"].as_str().unwrap().to_owned()));
        }
    }
    assert_eq!(limited, SHOPS * (REQUESTS - SLOTS * 2));
    assert_eq!(results.len(), SHOPS * SLOTS);
    let mut payments = tokio::task::JoinSet::new();
    for code in codes {
        let app = s.app.clone();
        payments.spawn_blocking(move || app.gates.simulate_payment(Some(50000), &code).unwrap());
    }
    while let Some(result) = payments.join_next().await {
        result.unwrap();
    }
    let mut all = HashSet::new();
    for site in &sites {
        let key = site["apiKey"].as_str().unwrap();
        let rows = shop_request(&s, key, "GET", "/api/site/orders", Value::Null)
            .await
            .json();
        assert_eq!(rows.as_array().unwrap().len(), SLOTS);
        for row in rows.as_array().unwrap() {
            assert_eq!(row["status"], "success");
            assert!(all.insert(row["id"].as_str().unwrap().to_owned()));
        }
        let summary = shop_request(&s, key, "GET", "/api/site/summary", Value::Null)
            .await
            .json();
        assert_eq!(summary["paid"], SLOTS);
        assert_eq!(summary["revenue"], 0);
    }
    assert_eq!(all.len(), SHOPS * SLOTS);
}

#[tokio::test]
async fn customer_directory_is_admin_only_and_profiles_keep_existing_permissions() {
    let s = start(&[
        ("STAFF_PASSWORD", "staff-customers-test"),
        ("ACCOUNTANT_PASSWORD", "accounts-customers-test"),
    ]);
    let a = register_site(&s, "Alpha", 60).await;
    let b = register_site(&s, "Beta", 60).await;
    let key = a["apiKey"].as_str().unwrap();
    let root = format!("/api/admin/sites/{}", a["id"].as_str().unwrap());
    let customers = "/api/admin/customers";
    assert_eq!(s.anonymous("GET", customers).await.status, 401);
    assert_eq!(
        shop_request(&s, key, "GET", customers, Value::Null).await.status,
        401
    );
    for secret in ["staff-customers-test", "accounts-customers-test"] {
        for (method, path) in [
            ("GET", customers.to_owned()),
            ("POST", format!("{root}/profile")),
            ("GET", format!("{root}/renewals")),
        ] {
            assert_eq!(
                s.send(
                    method,
                    &path,
                    &[("authorization", &format!("Bearer {secret}"))],
                    ""
                )
                .await
                .status,
                403
            );
        }
    }
    let login = s
        .call("POST", &format!("{root}/owner-login"), json!({}))
        .await
        .json();
    let signed = owner_sign_in(&s, &login["password"]).await;
    let cookie = owner_cookie(&signed);
    assert_eq!(
        owner_call(&s, cookie, "GET", customers, Value::Null).await.status,
        401
    );
    let body = json!({"amount":50000,"gatewayName":"test_bank"});
    let order = shop_request(&s, key, "POST", "/api/payment-requests", body)
        .await
        .json();
    s.app
        .gates
        .simulate_payment(Some(50000), order["description"].as_str().unwrap())
        .unwrap();
    let plan = json!({"name":"Pro","monthlyLimit":1,"validUntil":"2020-01-01"});
    assert_eq!(s.call("POST", &format!("{root}/plan"), plan).await.status, 200);
    let profile = format!("{root}/profile");
    assert_eq!(
        s.call("POST", &profile, json!({"owner":"","title":"New","limit":50}))
            .await
            .status,
        400
    );
    let updated = s
        .call(
            "POST",
            &profile,
            json!({"title":"New","owner":"An","limit":25,"gateways":["other"],"enabled":false}),
        )
        .await
        .json();
    assert_eq!(updated["id"], a["id"]);
    assert_eq!(updated["gateways"], a["gateways"]);
    assert_eq!(updated["enabled"], true);
    assert_eq!(updated["limit"], 25);
    assert_eq!(
        shop_request(&s, key, "GET", "/api/site/summary", Value::Null)
            .await
            .json()["title"],
        "New"
    );
    let result = s.get(customers).await;
    for secret in [
        key,
        login["password"].as_str().unwrap(),
        a["signingKey"].as_str().unwrap(),
        a["webhookToken"].as_str().unwrap(),
    ] {
        assert!(!result.text.contains(secret));
    }
    let data = result.json();
    let sites = data["sites"].as_array().unwrap();
    let stats = &sites.iter().find(|x| x["id"] == a["id"]).unwrap()["stats"];
    assert_eq!(stats["login"], true);
    assert!(stats["lastLogin"].is_number());
    assert_eq!(stats["paid"], 1);
    assert_eq!(stats["revenue"], 0);
    assert_eq!(stats["plan"], "Pro");
    assert_eq!(stats["used"], 1);
    assert!(stats["daysLeft"].as_i64().unwrap() < 0);
    let other = &sites.iter().find(|x| x["id"] == b["id"]).unwrap()["stats"];
    assert_eq!(other["orders"], 0);
    assert_eq!(other["login"], false);
}

#[tokio::test]
async fn pricing_templates_are_private_and_assigned_plans_are_independent() {
    let s = start(&[("STAFF_PASSWORD", "staff-customers-test")]);
    let site = register_site(&s, "Alpha", 60).await;
    let path = "/api/admin/plan-templates";
    let mut input = json!({"name":"Starter","price":100000,"days":30,"monthlyLimit":10});
    assert_eq!(
        s.send(
            "POST",
            path,
            &[("authorization", "Bearer staff-customers-test")],
            input.to_string()
        )
        .await
        .status,
        403
    );
    assert_eq!(
        shop_request(&s, site["apiKey"].as_str().unwrap(), "GET", path, Value::Null)
            .await
            .status,
        401
    );
    assert_eq!(
        s.call("POST", path, json!({"name":"Bad","price":500,"days":0}))
            .await
            .status,
        400
    );
    let data = s.call("POST", path, input.clone()).await.json();
    assert_eq!(data[0]["price"], 100000);
    assert_eq!(s.call("POST", path, input.clone()).await.status, 409);
    let plan = format!("/api/admin/sites/{}/plan", site["id"].as_str().unwrap());
    assert_eq!(
        s.call(
            "POST",
            &plan,
            json!({"name":"Starter","monthlyLimit":10,"renewalPrice":100000,
        "renewalDays":30,"validUntil":"2099-12-31","renewalGateway":"test_bank"})
        )
        .await
        .status,
        200
    );
    input["id"] = data[0]["id"].clone();
    input["price"] = json!(150000);
    assert_eq!(s.call("POST", path, input).await.json()[0]["price"], 150000);
    let delete = format!("{path}/{}", data[0]["id"]);
    assert_eq!(s.call("DELETE", &delete, json!({})).await.json(), json!([]));
    assert_eq!(s.get(&plan).await.json()["renewalPrice"], 100000);
}

#[tokio::test]
async fn password_rotation_rejects_old_credentials_and_sessions() {
    let s = start(&[("STAFF_PASSWORD", "test-staff-rotation")]);
    let endpoint = "/api/admin/password";
    let login = |password: &str| json!({"password":password}).to_string();
    let json_header = ("content-type", "application/json");
    let old = s
        .send("POST", "/api/login", &[json_header], login(PASSWORD))
        .await;
    let cookie = ("cookie", old.header("set-cookie").split(';').next().unwrap());
    let new = "replacement admin pass";
    let data = |current: &str, next: &str| json!({"current":current,"newPassword":next}).to_string();
    for (current, next) in [
        ("incorrect", new),
        (PASSWORD, "short"),
        (PASSWORD, TOKEN),
        (PASSWORD, "test-staff-rotation"),
        (PASSWORD, PASSWORD),
    ] {
        assert_eq!(
            s.send("PUT", endpoint, &[cookie, json_header], data(current, next))
                .await
                .status,
            400
        );
    }
    let staff = s
        .send("POST", "/api/login", &[json_header], login("test-staff-rotation"))
        .await;
    let low = ("cookie", staff.header("set-cookie").split(';').next().unwrap());
    assert_eq!(
        s.send("PUT", endpoint, &[low, json_header], data(PASSWORD, new))
            .await
            .status,
        403
    );
    assert_eq!(
        s.send("PUT", endpoint, &[cookie, json_header], data(PASSWORD, new))
            .await
            .status,
        200
    );
    for stale in [cookie, low] {
        assert_eq!(s.send("GET", "/api/admin/me", &[stale], "").await.status, 401);
    }
    assert_eq!(
        s.send("POST", "/api/login", &[json_header], login(PASSWORD))
            .await
            .status,
        401
    );
    assert_eq!(
        s.send("POST", "/api/login", &[json_header], login(new))
            .await
            .status,
        200
    );
}
