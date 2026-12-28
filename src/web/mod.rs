//! The dashboard, REST API and MCP endpoint.
mod admin;
pub(crate) mod auth;
mod mcp;
mod merchant;
mod reports;

use crate::app::App;
use crate::error::{AppError, Result};
use crate::jobs::JobKind;
use crate::types::{integer, js_string, vn_now, GateType, Payment};
use auth::AdminAuth;
use axum::body::{Body, Bytes};
use axum::extract::{Request, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Json, Router};
use chrono::{Datelike, NaiveDate, TimeDelta};
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const BODY_LIMIT: usize = 100 * 1024;
const BODY_TIMEOUT: Duration = Duration::from_secs(30);
const MANUAL_SCAN_COOLDOWN: Duration = Duration::from_secs(15);

const PAGE_CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline' https://fonts.googleapis.com; font-src https://fonts.gstatic.com; img-src 'self' data:; connect-src 'self'; frame-ancestors 'none'; base-uri 'self'; form-action 'self'";
const DEMO_CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline' https://fonts.googleapis.com; font-src https://fonts.gstatic.com; img-src 'self' data:; connect-src 'none'; frame-ancestors 'none'; base-uri 'self'; form-action 'none'";

/// Theme and language of every page, with the Vietnamese texts in front.
const PREFS_JS: &str = concat!(
    "const VI = ",
    include_str!("../../public/vi.json"),
    ";\n",
    include_str!("../../public/prefs.js")
);
const ADMIN_HTML: &str = include_str!("../../admin-ui/admin.html");
const HTML: &str = "text/html; charset=utf-8";
const CSS: &str = "text/css; charset=utf-8";
const JS: &str = "text/javascript; charset=utf-8";
const SVG: &str = "image/svg+xml; charset=utf-8";

struct Web {
    started: Instant,
    app: Arc<App>,
    auth: Arc<AdminAuth>,
    /// When each gateway was last scanned through `POST /gateways/scan`.
    manual_scans: Mutex<HashMap<String, Instant>>,
    login_slots: Arc<tokio::sync::Semaphore>,
    /// Two edits of one bank must not overwrite each other.
    editing_banks: tokio::sync::Mutex<()>,
}

pub fn router(app: Arc<App>) -> Router {
    let web = Web {
        started: Instant::now(),
        auth: Arc::new(AdminAuth::new(app.settings.clone(), app.db.clone())),
        app,
        manual_scans: Mutex::default(),
        login_slots: Arc::new(tokio::sync::Semaphore::new(4)),
        editing_banks: tokio::sync::Mutex::default(),
    };
    Router::new().fallback(handle).with_state(Arc::new(web))
}

async fn handle(State(web): State<Arc<Web>>, request: Request) -> Response {
    let mut response = web.route(request).await.unwrap_or_else(AppError::into_response);
    let headers = response.headers_mut();
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    // The server of the fonts need not know where the dashboard is.
    headers
        .entry(header::REFERRER_POLICY)
        .or_insert(HeaderValue::from_static("same-origin"));
    // Windows PowerShell reads JSON without a charset as Latin-1.
    if headers
        .get(header::CONTENT_TYPE)
        .is_some_and(|kind| kind == "application/json")
    {
        headers.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/json; charset=utf-8"),
        );
    }
    response
}

impl Web {
    /// One place for every route, so the guards run before anything reads the request.
    /// Like Express did, it ignores case and one trailing slash.
    async fn route(&self, request: Request) -> Result<Response> {
        let (parts, body) = request.into_parts();
        let headers = &parts.headers;
        let path = parts.uri.path();
        let trimmed = path.strip_prefix('/').unwrap_or(path);
        let raw: Vec<&str> = match trimmed.strip_suffix('/').unwrap_or(trimmed) {
            "" => vec![],
            path => path.split('/').collect(),
        };
        let lower: Vec<String> = raw.iter().map(|part| part.to_ascii_lowercase()).collect();
        let lower: Vec<&str> = lower.iter().map(String::as_str).collect();
        let method = match parts.method {
            // These two change something, which HEAD must not do.
            Method::HEAD if !matches!(lower[..], ["logout"] | ["gateways", "stop-gate"]) => "GET",
            ref method => method.as_str(),
        };

        let mut user = String::new();
        let mut site = None;
        match lower[..] {
            ["api", "merchant", ..] => {
                if self.app.settings.admin_auth_disabled {
                    return Err(AppError::new(
                        StatusCode::FORBIDDEN,
                        "Enable administrator authentication first",
                    ));
                }
                check_same_site(headers)?;
                if !matches!((method, lower.as_slice()), ("POST", ["api", "merchant", "login"])) {
                    site = Some(merchant::authorize(&self.app, headers)?);
                }
            }
            ["api", "site", ..] | ["api", "payment-requests", ..]
                if lower[1] == "site" || self.auth.check_api_token(headers).is_err() =>
            {
                site = Some(self.app.sites.authorize(bearer(headers).unwrap_or_default())?);
            }
            ["payments", ..] | ["gateways", ..] | ["api", "payment-requests", ..] => {
                self.auth.check_api_token(headers)?;
            }
            ["api", "admin", ..] | ["mcp", ..] | ["admin", "queues", ..] => {
                user = self.auth.authenticate(headers).await?;
                if matches!(user.as_str(), "staff" | "accountant") {
                    let read = method == "GET"
                        && matches!(
                            lower.as_slice(),
                            [
                                "api",
                                "admin",
                                "me" | "orders" | "events" | "transactions" | "stats" | "overview"
                            ]
                        );
                    let accounting = user == "accountant"
                        && matches!(
                            (method, lower.as_slice()),
                            ("GET", ["api", "admin", "orders.xlsx" | "reviews"])
                                | ("POST", ["api", "admin", "reviews", _])
                        );
                    if !read && !accounting {
                        return Err(AppError::new(
                            StatusCode::FORBIDDEN,
                            "Access denied for this role",
                        ));
                    }
                }
                if method != "GET" {
                    check_same_site(headers)?;
                }
            }
            _ => {}
        }

        let param = |index: usize| {
            percent_encoding::percent_decode_str(raw[index])
                .decode_utf8()
                .map(String::from)
                .map_err(|_| AppError::bad_request("Invalid path"))
        };
        let query = |key: &str| {
            url::form_urlencoded::parse(parts.uri.query().unwrap_or_default().as_bytes())
                .find(|(name, _)| name == key)
                .map(|(_, value)| value.into_owned())
        };
        let app = &self.app;

        let scoped_order = |mut order: crate::checkout::CheckoutRequest| {
            if site.is_some() {
                if let Some(p) = &mut order.payment {
                    p.content = order.description.clone();
                }
            }
            order
        };
        if let (Some(scope), ["api", "payment-requests", id, ..]) = (&site, &lower[..]) {
            if *id != "targets" {
                let order = app.checkout.get(&param(2)?)?;
                if order.site_id.as_deref() != Some(scope.name.as_str()) {
                    return Err(AppError::not_found("Payment request not found"));
                }
                if method == "POST" && !scope.active_target(&order.target, &app.checkout.targets()) {
                    return Err(AppError::conflict("Receiving account changed"));
                }
            }
        }
        Ok(match (method, &lower[..]) {
            ("GET", ["readyz"]) => {
                let db = app.db.clone();
                let ready = tokio::time::timeout(
                    Duration::from_secs(2),
                    tokio::task::spawn_blocking(move || {
                        db.connection
                            .lock()
                            .unwrap()
                            .query_row(
                                "SELECT EXISTS(SELECT 1 FROM checkout_orders) AND EXISTS(SELECT 1 FROM jobs)",
                                [],
                                |r| r.get::<_, bool>(0),
                            )
                            .is_ok()
                    }),
                )
                .await;
                if matches!(ready, Ok(Ok(true))) {
                    ok(json!({"ready":true}))
                } else {
                    (StatusCode::SERVICE_UNAVAILABLE, ok(json!({"ready":false}))).into_response()
                }
            }
            ("GET", ["api", "admin", "health"]) => ok(self.health()?),
            // Pages
            ("GET", []) => match self.auth.authenticate(headers).await {
                Ok(_) => page(headers, ADMIN_HTML),
                Err(_) if self.auth.uses_password() => redirect("/login"),
                Err(error) => return Err(error),
            },
            ("GET", ["merchant"]) => page(headers, include_str!("../../admin-ui/merchant.html")),
            ("GET", ["merchant.js"]) => file(headers, JS, include_str!("../../public/merchant.js")),
            ("POST", ["api", "merchant", "login"]) => {
                let input: Value = read(headers, body).await?;
                merchant::login(app, headers, &input)?
            }
            ("POST", ["api", "merchant", "2fa", action]) => {
                let input: Value = read(headers, body).await?;
                merchant::two_factor(app, headers, site.as_ref().unwrap(), action, &input)?
            }
            ("POST", ["api", "merchant", "logout"]) => {
                merchant::logout(app, headers, site.as_ref().unwrap())?
            }
            ("GET", ["api", "merchant", "session"]) => ok(json!({"ok":true})),
            ("GET", ["api", "merchant", "renewals"]) => ok(app.db.renewals(&site.as_ref().unwrap().name)?),
            ("GET", ["api", "merchant", "overview"]) => merchant::overview(
                app,
                site.as_ref().unwrap(),
                query("group").as_deref().unwrap_or("day"),
            )?,
            ("POST", ["api", "merchant", "renew"]) => {
                let input: Value = read(headers, body).await?;
                let shop = merchant::authorize(app, headers)?;
                app.sites.check_rate(&shop)?;
                let (offer, pending) = app
                    .db
                    .offer(&shop.name, input["revision"].as_str().unwrap_or_default())?;
                if !app.checkout.targets().iter().any(|t| offer.matches(t)) {
                    return Err(AppError::conflict("Receiving account changed"));
                }
                let order = if let Some(id) = pending {
                    app.checkout.get(&id)?
                } else {
                    app.checkout.renew(&offer)?
                };
                if !order.review_reasons.is_empty() || order.payment.is_some() {
                    return Err(AppError::conflict("Refresh the store plan before renewing"));
                }
                created(
                    json!({"id":order.id,"code":order.description,"amount":order.amount,"expiresAt":order.expires_at,
                    "bank":order.target.bank_name,"account":order.target.account_no,"name":order.target.account_name,
                    "test":order.target.gate_type==GateType::Test,"qr":order.qr_url}),
                )
            }
            ("GET", ["api", "merchant", "renew", _]) => {
                let shop = site.as_ref().unwrap();
                let id = param(3)?;
                let until = app.db.renewal_status(&shop.name, &id)?;
                let order = app.checkout.get(&id)?;
                let available = app.checkout.targets().iter().any(|t| {
                    t.gateway_name == order.target.gateway_name
                        && t.gate_type == order.target.gate_type
                        && t.account_no == order.target.account_no
                        && t.bank_id == order.target.bank_id
                });
                ok(
                    json!({"status":order.status,"review":!order.review_reasons.is_empty(),"appliedUntil":until,"available":available}),
                )
            }
            ("POST", ["api", "merchant", "links"]) => {
                let input: Value = read(headers, body).await?;
                let shop = merchant::authorize(app, headers)?;
                app.sites.check_rate(&shop)?;
                let order = app.checkout.create_for(
                    integer(&input["amount"]),
                    input["gatewayName"].as_str().unwrap_or_default(),
                    None,
                    Some(&shop),
                    "merchant",
                )?;
                created(
                    json!({"paymentPath":order.payment_path,"code":order.description,"expiresAt":order.expires_at}),
                )
            }
            ("GET", ["login"]) if !self.auth.uses_password() => redirect("/"),
            ("GET", ["login"]) => {
                let html = include_str!("../../admin-ui/login.html");
                if app.settings.admin_totp.is_some() {
                    page(headers, html)
                } else {
                    page(
                        headers,
                        &html.replace("id=\"admin-code\"", "id=\"admin-code\" style=\"display:none\""),
                    )
                }
            }
            ("GET", ["logout"]) => {
                let mut response = redirect(if self.auth.uses_password() {
                    "/login"
                } else {
                    "/cdn-cgi/access/logout"
                });
                if let Some(cookie) = self.auth.logout(headers) {
                    set_cookie(&mut response, cookie);
                }
                response
            }
            ("POST", ["api", "login"]) => {
                // Or any website could use up the attempts of its visitor.
                check_same_site(headers)?;
                let body: Value = read(headers, body).await?;
                let auth = self.auth.clone();
                let slot = self
                    .login_slots
                    .clone()
                    .try_acquire_owned()
                    .map_err(|_| AppError::new(StatusCode::TOO_MANY_REQUESTS, "Try again shortly"))?;
                let login_headers = headers.clone();
                let cookie = tokio::task::spawn_blocking(move || {
                    let _slot = slot;
                    auth.login(body["password"].as_str(), &login_headers)
                })
                .await
                .map_err(|_| AppError::internal("Login task failed"))??;
                let mut response = Json(json!({ "ok": true })).into_response();
                set_cookie(&mut response, cookie);
                response
            }
            ("GET", ["demo"]) => {
                let mut response = page(headers, &demo_html());
                let headers = response.headers_mut();
                headers.insert(
                    header::CONTENT_SECURITY_POLICY,
                    HeaderValue::from_static(DEMO_CSP),
                );
                headers.insert("x-robots-tag", HeaderValue::from_static("noindex, nofollow"));
                response
            }
            ("GET", ["admin", "queues"]) => page(headers, include_str!("../../admin-ui/queues.html")),
            ("GET", ["admin.css"] | ["demo", "admin.css"]) => {
                file(headers, CSS, include_str!("../../public/admin.css"))
            }
            ("GET", ["admin.js"] | ["demo", "admin.js"]) => {
                file(headers, JS, include_str!("../../public/admin.js"))
            }
            ("GET", ["prefs.js"] | ["demo", "prefs.js"]) => file(headers, JS, PREFS_JS),
            ("GET", ["logo.svg"] | ["demo", "logo.svg"]) => {
                file(headers, SVG, include_str!("../../public/logo.svg"))
            }
            ("GET", ["guide", "techcombank.svg"] | ["demo", "guide", "techcombank.svg"]) => {
                file(headers, SVG, include_str!("../../public/guide/techcombank.svg"))
            }
            ("GET", ["guide", "vietcombank.svg"] | ["demo", "guide", "vietcombank.svg"]) => {
                file(headers, SVG, include_str!("../../public/guide/vietcombank.svg"))
            }
            ("GET", ["login.js"]) => file(headers, JS, include_str!("../../public/login.js")),
            ("GET", ["queues.js"]) => file(headers, JS, include_str!("../../public/queues.js")),
            ("GET", ["demo", "kit.js"]) => file(headers, JS, include_str!("../../public/demo/kit.js")),
            ("GET", ["demo", "demo.js"]) => file(headers, JS, include_str!("../../public/demo/demo.js")),

            ("GET", ["pay.js"]) => file(headers, JS, include_str!("../../public/pay.js")),
            ("GET", ["pay", _] | ["pay", _, "status"]) => {
                let (id, site_id) = app.db.link_order(&param(1)?)?;
                let shop = app.sites.get(&site_id)?;
                if !shop.enabled {
                    return Err(AppError::not_found("Payment link not found"));
                }
                if lower.len() == 2 {
                    let mut response = page(headers, include_str!("../../admin-ui/pay.html"));
                    response.headers_mut().insert(header::CONTENT_SECURITY_POLICY,HeaderValue::from_static(
                        "default-src 'none'; script-src 'self'; style-src 'unsafe-inline'; img-src data: https://img.vietqr.io; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'"));
                    response
                        .headers_mut()
                        .insert(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
                    response
                        .headers_mut()
                        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
                    response
                } else {
                    let order = app.checkout.get(&id)?;
                    let available = shop.active_target(&order.target, &app.checkout.targets());
                    let can_pay = available
                        && matches!(
                            order.status,
                            crate::checkout::CheckoutStatus::Pending
                                | crate::checkout::CheckoutStatus::Failed
                                | crate::checkout::CheckoutStatus::Checking
                        )
                        && order.review_reasons.is_empty();
                    ok(
                        json!({"shop":shop.title,"logo":shop.logo,"status":order.status,"amount":order.amount,
                        "review":!order.review_reasons.is_empty(),"code":order.description,"expiresAt":order.expires_at,
                        "test":order.target.gate_type==GateType::Test,
                        "available":available,"details":can_pay.then(||json!({"bank":order.target.bank_name,"account":order.target.account_no,"name":order.target.account_name,"qr":order.qr_url}))}),
                    )
                }
            }
            ("GET", ["api", "site", "summary"]) => {
                let shop = site
                    .as_ref()
                    .ok_or_else(|| AppError::unauthorized("Site key required"))?;
                let mut totals = app.db.site_summary(&shop.name)?;
                totals.as_object_mut().unwrap().remove("activity");
                totals["title"] = json!(shop.title);
                ok(totals)
            }
            // API for the owner's apps
            ("GET", ["payments"]) => ok(app.payments.list()),
            ("GET", ["api", "payment-requests", "targets"]) => {
                let mut targets = app.checkout.targets();
                if let Some(s) = &site {
                    targets.retain(|g| s.allows(g));
                }
                ok(targets)
            }
            ("POST", ["api", "payment-requests"]) => {
                let body: Value = read(headers, body).await?;
                let gateway = body["gatewayName"].as_str().unwrap_or_default();
                let key = headers
                    .get("idempotency-key")
                    .map(|h| {
                        h.to_str()
                            .map_err(|_| AppError::bad_request("Invalid Idempotency-Key"))
                    })
                    .transpose()?;
                created(scoped_order(app.checkout.create_for(
                    integer(&body["amount"]),
                    gateway,
                    key,
                    site.as_ref(),
                    "api",
                )?))
            }
            ("GET", ["api", "payment-requests", _]) => ok(scoped_order(app.checkout.get(&param(2)?)?)),
            ("POST", ["api", "payment-requests", _, "verify"]) => {
                created(scoped_order(app.checkout.verify(&param(2)?).await?))
            }
            ("POST", ["gateways", "scan"]) => {
                let body: Value = read(headers, body).await?;
                let name = body["name"].as_str().unwrap_or_default().trim();
                ok(json!({ "payments": self.manual_scan(name).await? }))
            }
            ("GET", ["gateways", "stop-gate"]) => {
                // At most a year: a longer pause is a typing mistake.
                let seconds = query("time_in_sec")
                    .and_then(|text| text.trim().parse::<f64>().ok())
                    .filter(|seconds| seconds.is_finite())
                    .unwrap_or(0.0)
                    .clamp(0.0, 31_536_000.0);
                let pause = Duration::from_secs_f64(seconds);
                app.gates.stop_cron(&query("name").unwrap_or_default(), pause)?;
                ok(json!({
                    "message": "ok",
                    "next_run": (vn_now() + pause).format("%d-%m-%Y %H:%M:%S").to_string(),
                }))
            }

            // Public: merchants use their webhook token and only see payments of that webhook.
            ("POST", ["api", "public", "check"]) => {
                let webhook = bearer(headers)
                    .and_then(|token| app.webhooks.find_by_token(token.trim()))
                    .ok_or_else(|| AppError::unauthorized("Invalid token"))?;
                let body: Value = read(headers, body).await?;
                let payment = app
                    .checkout
                    .find_transfer(
                        &js_string(&body["content"]),
                        integer(&body["amount"]),
                        webhook.conditions.as_ref(),
                    )
                    .await?;
                ok(json!({ "paid": payment.is_some(), "payment": payment }))
            }
            // Telegram: the bots check the secret themselves.
            ("POST", ["bot", _]) => {
                let secret = headers
                    .get("x-telegram-bot-api-secret-token")
                    .and_then(|secret| secret.to_str().ok());
                app.bots.telegram_update(secret, &read(headers, body).await?);
                created(json!({ "status": "ok" }))
            }

            // Dashboard
            ("GET", ["api", "admin", "me"]) => ok(json!({
                "user": user,
                "role": match user.as_str() {"staff"|"accountant"=>user.as_str(),_=>"admin"},
                "passwordLogin": self.auth.uses_password(),
                "requiresOtp": app.settings.admin_totp.is_some(),
                "loginDisabled": app.settings.admin_auth_disabled,
                "simulator": app.gates.is_simulator_on(),
                "captchaService": !app.gates.needs_owner(GateType::Mbbank),
            })),
            ("PUT", ["api", "admin", "password"]) => {
                let data: Value = read(headers, body).await?;
                let auth = self.auth.clone();
                let headers = headers.clone();
                tokio::task::spawn_blocking(move || {
                    auth.change_password(
                        data["current"].as_str().unwrap_or_default(),
                        data["newPassword"].as_str().unwrap_or_default(),
                        &headers,
                    )
                })
                .await
                .map_err(|_| AppError::internal("Password task failed"))??;
                let mut response = ok(json!({"ok":true}));
                set_cookie(
                    &mut response,
                    "mypay_session=; Path=/; HttpOnly; SameSite=Strict; Max-Age=0".into(),
                );
                response
            }
            ("GET", ["api", "admin", "settings"]) => ok(self.settings()),
            ("PUT", ["api", "admin", "settings", "scan"]) => {
                ok(self.save_scan_settings(read(headers, body).await?).await?)
            }
            ("PUT", ["api", "admin", "settings", "simulator"]) => {
                let body: Value = read(headers, body).await?;
                ok(self.save_simulator(&body).await?)
            }
            ("POST", ["api", "admin", "device-id"]) => {
                let body: Value = read(headers, body).await?;
                created(self.find_device(&body)?)
            }
            ("GET", ["api", "admin", "device-id"]) => ok(app.devices.state()),
            ("DELETE", ["api", "admin", "device-id"]) => {
                ok(json!({ "closed": app.devices.close(&query("id").unwrap_or_default()) }))
            }
            ("GET", ["api", "admin", "plan-templates"]) => ok(app.db.templates()?),
            ("POST", ["api", "admin", "plan-templates"]) => {
                app.db.save_template(read(headers, body).await?)?;
                ok(app.db.templates()?)
            }
            ("DELETE", ["api", "admin", "plan-templates", _]) => {
                app.db.remove_template(
                    param(3)?
                        .parse()
                        .map_err(|_| AppError::bad_request("Template not found"))?,
                )?;
                ok(app.db.templates()?)
            }
            ("GET", ["api", "admin", "customers"]) => {
                let items = app.sites.list();
                let db = app.db.clone();
                let customers = tokio::task::spawn_blocking(move || db.customers(items))
                    .await
                    .map_err(|_| AppError::internal("Cannot load customers"))??;
                ok(
                    json!({"sites":customers,"targets":app.checkout.targets(),"templates":app.db.templates()?}),
                )
            }
            ("POST", ["api", "admin", "sites", _, "profile"]) => {
                let input = read(headers, body).await?;
                ok(app.sites.profile(&param(3)?, input, &user).await?)
            }
            ("GET", ["api", "admin", "sites", _, "renewals"]) => {
                let shop = app.sites.get(&param(3)?)?;
                ok(app.db.renewals(&shop.name)?)
            }
            ("GET", ["api", "admin", "sites"]) => {
                ok(json!({"sites":app.sites.list(),"targets":app.checkout.targets()}))
            }
            ("POST", ["api", "admin", "sites"]) => {
                let input = read(headers, body).await?;
                created(app.sites.create(input, &app.checkout.targets(), &user).await?)
            }
            ("POST", ["api", "admin", "sites", _, "links"]) => {
                let shop = app.sites.get(&param(3)?)?;
                if !shop.enabled {
                    return Err(AppError::conflict("Website disabled"));
                }
                let body: Value = read(headers, body).await?;
                created(app.checkout.create_for(
                    integer(&body["amount"]),
                    body["gatewayName"].as_str().unwrap_or_default(),
                    None,
                    Some(&shop),
                    &user,
                )?)
            }
            ("GET", ["api", "admin", "sites", _, "plan"]) => {
                let shop = app.sites.get(&param(3)?)?;
                ok(app.db.plan(&shop.name)?)
            }
            ("POST", ["api", "admin", "sites", _, "plan"]) => {
                let shop = app.sites.get(&param(3)?)?;
                let input = read(headers, body).await?;
                app.db
                    .set_plan(&shop.name, input, &user, &app.checkout.targets())?;
                ok(app.db.plan(&shop.name)?)
            }
            ("POST", ["api", "admin", "sites", _, action]) => {
                if *action == "owner-login" && app.settings.admin_auth_disabled {
                    return Err(AppError::new(
                        StatusCode::FORBIDDEN,
                        "Enable administrator authentication first",
                    ));
                }
                ok(app.sites.change(&param(3)?, action, &user).await?)
            }
            ("GET", ["api", "admin", "sites", _]) => {
                let shop = app.sites.get(&param(3)?)?;
                ok(app.db.site_summary(&shop.name)?)
            }
            ("GET", ["api", "admin" | "site" | "merchant", "orders" | "orders.xlsx"]) => {
                let filter = reports::Filter {
                    site: site
                        .as_ref()
                        .map(|s| s.name.clone())
                        .or_else(|| query("site").filter(|s| !s.is_empty())),
                    query: query("query").unwrap_or_default(),
                    status: query("status").unwrap_or_default(),
                    before: query("before").and_then(|n| n.parse().ok()),
                };
                reports::report(
                    app.db.clone(),
                    filter,
                    days(query("from"), query("to"))?,
                    lower[2] == "orders.xlsx",
                )
                .await?
            }
            ("GET", ["api", "admin", "events"]) => {
                use axum::response::sse::{Event, KeepAlive, Sse};
                let receiver = app.db.changes.subscribe();
                let deadline = tokio::time::Instant::now() + Duration::from_secs(300);
                let stream = futures::stream::unfold(receiver, move |mut rx| async move {
                    tokio::time::timeout_at(deadline, rx.changed()).await.ok()?.ok()?;
                    let event = Ok::<_, std::convert::Infallible>(Event::default().data("refresh"));
                    Some((event, rx))
                });
                (
                    [("x-accel-buffering", "no")],
                    Sse::new(stream).keep_alive(KeepAlive::default()).into_response(),
                )
                    .into_response()
            }
            ("GET", ["api", "admin", "overview"]) => ok(self.overview()?),
            ("GET", ["api", "admin", "stats"]) => {
                let today = vn_now().date_naive();
                let (first, last) =
                    days(query("from"), query("to"))?.unwrap_or((today - TimeDelta::days(29), today));
                ok(app.payments.totals(first, last)?)
            }
            ("GET", ["api", "admin", "banks"]) => ok(self.banks()?),
            ("POST", ["api", "admin", "banks"]) => {
                created(self.create_bank(read(headers, body).await?).await?)
            }
            ("PATCH", ["api", "admin", "banks", _]) => {
                ok(self.update_bank(&param(3)?, read(headers, body).await?).await?)
            }
            ("PATCH", ["api", "admin", "banks", _, "toggle"]) => {
                let body: Value = read(headers, body).await?;
                ok(self.toggle_bank(&param(3)?, enabled(&body)?).await?)
            }
            ("POST", ["api", "admin", "banks", _, "login"]) => created(app.gates.start_login(&param(3)?)?),
            ("GET", ["api", "admin", "banks", _, "login"]) => ok(app.gates.login_state(&param(3)?)?),
            ("POST", ["api", "admin", "banks", _, "login", "answer"]) => {
                let body: Value = read(headers, body).await?;
                created(self.answer_login(&param(3)?, &body)?)
            }
            ("GET", ["api", "admin", "reviews"]) => {
                let before = query("before").and_then(|n| n.parse().ok()).unwrap_or(i64::MAX);
                ok(app.db.reviews(
                    query("history").as_deref() == Some("true"),
                    before,
                    query("code").as_deref().unwrap_or_default(),
                )?)
            }
            ("POST", ["api", "admin", "reviews", _]) => {
                let id = param(3)?
                    .parse()
                    .map_err(|_| AppError::bad_request("Invalid review id"))?;
                let body: Value = read(headers, body).await?;
                ok(app.db.decide(
                    id,
                    body["decision"].as_str().unwrap_or_default(),
                    &user,
                    body["note"].as_str().unwrap_or_default().trim(),
                )?)
            }
            ("GET", ["api", "admin", "transactions"]) => {
                let limit = query("limit").and_then(|text| text.trim().parse().ok());
                let days = days(query("from"), query("to"))?;
                ok(self.transactions(query("query").as_deref(), query("gate").as_deref(), limit, days)?)
            }
            ("POST", ["api", "admin", "simulate"]) => {
                let body: Value = read(headers, body).await?;
                let content = js_string(&body["content"]);
                created(app.gates.simulate_payment(integer(&body["amount"]), &content)?)
            }
            ("GET", ["api", "admin", "webhooks"]) => ok(app.webhooks.list()),
            ("POST", ["api", "admin", "webhooks"]) => {
                created(app.webhooks.save(read(headers, body).await?, None).await?)
            }
            ("PATCH", ["api", "admin", "webhooks", _]) => ok(app
                .webhooks
                .save(read(headers, body).await?, Some(&param(3)?))
                .await?),
            ("DELETE", ["api", "admin", "webhooks", _]) => {
                app.webhooks.remove(&param(3)?).await?;
                ok(json!({ "deleted": true }))
            }
            ("POST", ["api", "admin", "webhooks", _, "test"]) => {
                created(app.webhooks.test(&param(3)?).await?)
            }
            ("GET", ["api", "admin", "bots"]) => ok(app.bots.list()),
            ("POST", ["api", "admin", "bots"]) => {
                created(app.bots.save(read(headers, body).await?, None).await?)
            }
            ("PATCH", ["api", "admin", "bots", _]) => ok(app
                .bots
                .save(read(headers, body).await?, Some(&param(3)?))
                .await?),
            ("DELETE", ["api", "admin", "bots", _]) => {
                app.bots.remove(&param(3)?).await?;
                ok(json!({ "deleted": true }))
            }
            ("POST", ["api", "admin", "bots", _, "test"]) => created(app.bots.test(&param(3)?).await?),
            ("POST", ["api", "admin", "telegram-link"]) => {
                created(app.bots.start_link(read(headers, body).await?).await?)
            }
            ("GET", ["api", "admin", "telegram-link", _]) => ok(app.bots.link_state(&param(3)?)?),
            ("GET", ["api", "admin", "jobs"]) => ok(app
                .jobs
                .list(200, query("state").filter(|state| !state.is_empty()).as_deref())?),
            ("POST", ["api", "admin", "jobs", "webhook", _, "replay"]) => {
                let input: Value = read(headers, body).await?;
                let updated = input["updated"]
                    .as_i64()
                    .ok_or_else(|| AppError::bad_request("Missing delivery time"))?;
                app.jobs.replay(&param(4)?, updated, &app.webhooks)?;
                created(json!({"ok":true}))
            }
            ("POST", ["api", "admin", "jobs", kind @ ("webhook" | "bot"), _, "retry"]) => {
                let kind = match *kind {
                    "bot" => JobKind::Bot,
                    _ => JobKind::Webhook,
                };
                app.jobs.retry(kind, &param(4)?)?;
                created(json!({ "ok": true }))
            }

            ("POST", ["mcp"]) => self.mcp(headers, read_bytes(body).await?).await,
            (_, ["mcp"]) => (
                StatusCode::METHOD_NOT_ALLOWED,
                Json(json!({ "error": "Method not allowed" })),
            )
                .into_response(),
            _ => return Err(AppError::not_found(format!("Cannot {} {path}", parts.method))),
        })
    }

    async fn manual_scan(&self, name: &str) -> Result<Vec<Payment>> {
        if name.is_empty() {
            return Err(AppError::bad_request("Missing gateway name"));
        }
        {
            let mut scans = self.manual_scans.lock().unwrap();
            let waited = scans.get(name).map_or(MANUAL_SCAN_COOLDOWN, Instant::elapsed);
            if waited < MANUAL_SCAN_COOLDOWN {
                return Err(AppError {
                    extra: Some(json!({
                        "retryAfterSeconds": (MANUAL_SCAN_COOLDOWN - waited).as_secs_f64().ceil() as u64,
                    })),
                    ..AppError::new(
                        StatusCode::TOO_MANY_REQUESTS,
                        "This gateway was just checked, please wait a moment",
                    )
                });
            }
            scans.insert(name.to_owned(), Instant::now());
        }
        let result = self.app.gates.scan(name).await;
        // A bank that fails must rest too; only names that do not exist are not worth keeping.
        if result.as_ref().is_err_and(AppError::is_not_found) {
            self.manual_scans.lock().unwrap().remove(name);
        }
        // With the ids that the webhooks told.
        let stored = &self.app.payments;
        Ok(result?.iter().map(|payment| stored.stored(payment)).collect())
    }
}

fn enabled(body: &Value) -> Result<bool> {
    let enabled = body["enabled"].as_bool();
    enabled.ok_or_else(|| AppError::bad_request("enabled must be true or false"))
}

/// Both days are included; None when neither is given.
fn days(from: Option<String>, to: Option<String>) -> Result<Option<(NaiveDate, NaiveDate)>> {
    let given = |day: &Option<String>| day.as_ref().is_some_and(|day| !day.is_empty());
    if !given(&from) && !given(&to) {
        return Ok(None);
    }
    let day = |text: Option<String>| {
        let day = text.unwrap_or_default().parse::<NaiveDate>().ok()?;
        // Far beyond any transfer; the first and last days that exist cannot be calculated with.
        (2000..3000).contains(&day.year()).then_some(day)
    };
    match (day(from), day(to)) {
        (Some(from), Some(to)) if from <= to && to - from <= TimeDelta::days(366) => Ok(Some((from, to))),
        _ => Err(AppError::bad_request(
            "Choose a start date and an end date, at most a year apart",
        )),
    }
}

fn ok(value: impl Serialize) -> Response {
    // Payments and settings have no place in the cache of a browser or proxy.
    ([(header::CACHE_CONTROL, "no-store")], Json(value)).into_response()
}

fn created(value: impl Serialize) -> Response {
    (StatusCode::CREATED, ok(value)).into_response()
}

fn redirect(to: &'static str) -> Response {
    (StatusCode::FOUND, [(header::LOCATION, to)]).into_response()
}

fn set_cookie(response: &mut Response, cookie: String) {
    if let Ok(cookie) = HeaderValue::from_str(&cookie) {
        response.headers_mut().insert(header::SET_COOKIE, cookie);
    }
}

fn page(headers: &HeaderMap, html: &str) -> Response {
    let mut response = file(headers, HTML, html);
    let headers = response.headers_mut();
    headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(PAGE_CSP),
    );
    response
}

fn file(headers: &HeaderMap, kind: &'static str, text: &str) -> Response {
    let tag = format!("\"{}\"", &hex::encode(Sha256::digest(text))[..20]);
    let known = headers
        .get(header::IF_NONE_MATCH)
        .and_then(|tags| tags.to_str().ok())
        .is_some_and(|tags| tags.contains(&tag));
    let caching = [
        (header::CACHE_CONTROL, "no-cache".to_owned()),
        (header::ETAG, tag),
    ];
    if known {
        return (StatusCode::NOT_MODIFIED, caching).into_response();
    }
    ([(header::CONTENT_TYPE, kind)], caching, text.to_owned()).into_response()
}

/// The dashboard with made-up data: its scripts are swapped and it cannot call the API.
fn demo_html() -> String {
    ADMIN_HTML
        .replace("href=\"/logo.svg", "href=\"/demo/logo.svg")
        .replace("href=\"/admin.css", "href=\"/demo/admin.css")
        .replace("src=\"/prefs.js", "src=\"/demo/prefs.js")
        .replace("<script src=\"/admin.js", "<script src=\"/demo/kit.js\" defer></script>\n    <script src=\"/demo/demo.js\" defer></script>\n    <script src=\"/demo/admin.js")
}

fn bearer(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(header::AUTHORIZATION)?
        .to_str()
        .ok()?
        .strip_prefix("Bearer ")
}

/// Cloudflare Access may let its cookie travel with requests that other sites make, so a
/// change must come from the dashboard. Browsers say so themselves; other clients send nothing.
fn check_same_site(headers: &HeaderMap) -> Result<()> {
    let text = |name: &str| headers.get(name).and_then(|value| value.to_str().ok());
    let is_ours = match (text("sec-fetch-site"), text("origin")) {
        (Some(site), _) => site == "same-origin" || site == "none",
        // Browsers leave the first one out where the address is not https:// or localhost.
        (None, Some(origin)) => {
            let from = origin.split_once("://").map(|(_, host)| host);
            from.is_some() && (from == text("host") || from == text("x-forwarded-host"))
        }
        (None, None) => true,
    };
    if is_ours {
        return Ok(());
    }
    Err(AppError::new(
        StatusCode::FORBIDDEN,
        "The request came from another website",
    ))
}

async fn read_bytes(body: Body) -> Result<Bytes> {
    match tokio::time::timeout(BODY_TIMEOUT, axum::body::to_bytes(body, BODY_LIMIT)).await {
        Ok(Ok(bytes)) => Ok(bytes),
        Ok(Err(_)) => Err(AppError::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            "The request body is too large",
        )),
        Err(_) => Err(AppError::new(
            StatusCode::REQUEST_TIMEOUT,
            "The request body was sent too slowly",
        )),
    }
}

fn is_type(headers: &HeaderMap, expected: &str) -> bool {
    headers
        .get(header::CONTENT_TYPE)
        .and_then(|kind| kind.to_str().ok())
        .and_then(|kind| kind.split(';').next())
        .is_some_and(|kind| kind.trim().eq_ignore_ascii_case(expected))
}

/// A JSON object or a form; anything else counts as an empty object, like in Express.
async fn read<T: DeserializeOwned>(headers: &HeaderMap, body: Body) -> Result<T> {
    let bytes = read_bytes(body).await?;
    let value = if is_type(headers, "application/x-www-form-urlencoded") {
        url::form_urlencoded::parse(&bytes)
            .map(|(key, value)| (key.into_owned(), Value::String(value.into_owned())))
            .collect()
    } else if is_type(headers, "application/json") && !bytes.is_empty() {
        serde_json::from_slice(&bytes).map_err(|_| AppError::bad_request("Invalid JSON"))?
    } else {
        json!({})
    };
    let value = if value.is_object() { value } else { json!({}) };
    serde_json::from_value(value)
        .map_err(|_| AppError::bad_request("A field in the request has the wrong type"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn a_body_that_never_ends_is_given_up() {
        let start = tokio::time::Instant::now();
        let stalled = futures::stream::pending::<std::io::Result<Bytes>>();
        let error = read_bytes(Body::from_stream(stalled)).await.unwrap_err();
        assert_eq!(error.status, StatusCode::REQUEST_TIMEOUT);
        assert_eq!(start.elapsed(), BODY_TIMEOUT);
    }
}
