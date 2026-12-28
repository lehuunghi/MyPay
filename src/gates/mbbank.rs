use super::login::{Owner, LOGIN_REQUIRED};
use super::{refused, session_ended, Bank, GateContext, LoginRefused};
use crate::{
    browser::{wait, Tab},
    http,
    types::{integer, parse_vn, readable, vn_now, GateType, Payment},
};
use anyhow::{anyhow, ensure, Context, Result};
use async_trait::async_trait;
use chrono::Days;
use serde_json::{json, Value};
use std::time::Duration;
use tokio::time::sleep;

const HISTORY: &str = "/api/retail-transactionms/transactionms/get-account-transaction-history";
const USER: &str = "input[placeholder='Tên đăng nhập']";
const CODE: &str = "input[placeholder='NHẬP MÃ KIỂM TRA']";
const FIND_LOGIN: &str = r#"(()=>{
    const button = [...document.querySelectorAll('button,[role=button],input[type=submit]')]
        .find(e=>e.checkVisibility() && !e.disabled && (e.getAttribute('aria-label')||e.innerText||e.value||'').trim().toLowerCase().includes('đăng nhập'));
    button?.setAttribute('data-mypay-login','');
    return !!button;
})()"#;

pub struct MbBank {
    base: String,
    session: Option<(String, String)>,
    outage: bool,
}

impl MbBank {
    pub fn new() -> Self {
        Self {
            base: "https://online.mbbank.com.vn".into(),
            session: None,
            outage: false,
        }
    }

    /// The owner types the captcha when there is no captcha service.
    async fn sign_in(&mut self, cx: &GateContext, owner: Option<&Owner>) -> Result<()> {
        let tab = Tab::open(cx).await?;
        let captcha = tab.response("/getCaptchaImage", 60).await?;
        tab.goto(&format!("{}/pl/login", self.base), 60).await?;
        let image: Value = serde_json::from_str(&captcha.await?)
            .map_err(|_| anyhow!("MBBank captcha response is invalid"))?;
        let image = image["imageString"]
            .as_str()
            .filter(|s| !s.is_empty())
            .context("MBBank captcha image is missing")?;
        let answer = match owner {
            Some(owner) => owner.ask_captcha(image).await?,
            None => cx.captcha.solve(image).await?,
        };
        tab.click("#form1 img, #form1 [role=img]").await?;
        tab.click(USER).await?;
        tab.fill(USER, cx.config.login_id()).await?;
        tab.press("Tab").await?;
        tab.fill("input[placeholder='Nhập mật khẩu']", cx.config.password())
            .await?;
        tab.click(CODE).await?;
        tab.fill(CODE, &answer).await?;
        let login = tab.response("doLogin", 30).await?;
        sleep(Duration::from_secs(1)).await;
        wait(Duration::from_secs(30), "the login button", async {
            while tab.eval(FIND_LOGIN).await? != true {
                sleep(Duration::from_millis(100)).await;
            }
            Ok(())
        })
        .await?;
        tab.click("[data-mypay-login]").await?;
        let data: Value =
            serde_json::from_str(&login.await?).map_err(|_| anyhow!("MBBank login response is invalid"))?;
        self.session = Some(login_session(&data)?);
        Ok(())
    }

    async fn fetch(&self, cx: &GateContext) -> Result<Vec<Payment>> {
        let (session, device) = self
            .session
            .as_ref()
            .context("MBBank session is not initialized")?;
        let now = vn_now();
        let from = now - Days::new(cx.config.get_transaction_day_limit.into());
        let stamp = now.format("%d%m%Y%H%M%S%3f").to_string();
        let reference = format!("{}{stamp}", cx.config.account.to_uppercase());
        let response = http::client(cx.proxy.as_ref())?.post(format!("{}{HISTORY}",self.base))
            .header("X-Request-Id",stamp).header("Cache-Control","no-cache")
            .header("Accept","application/json, text/plain, */*")
            .header("Authorization","Basic RU1CUkVUQUlMV0VCOlNEMjM0ZGZnMzQlI0BGR0AzNHNmc2RmNDU4NDNm")
            .header("Deviceid",device).header("User-Agent","Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/115.0.0.0 Safari/537.36")
            .header("Origin","https://online.mbbank.com.vn").header("Referer","https://online.mbbank.com.vn/").header("Refno",&reference)
            .header("Content-Type","application/json; charset=UTF-8")
            .json(&json!({"accountNo":cx.config.account,"fromDate":from.format("%d/%m/%Y").to_string(),"toDate":now.format("%d/%m/%Y").to_string(),"sessionId":session,"refNo":reference,"deviceIdCommon":device}))
            .send().await?;
        let data: Value = http::check_status(response)?.json().await?;
        payments(&data)
    }
}

fn login_session(data: &Value) -> Result<(String, String)> {
    let result = &data["result"];
    if result["ok"] != true {
        let filled = |value: &Value| value.as_str().filter(|s| !s.is_empty()).map(str::to_owned);
        let code = filled(&result["responseCode"]).unwrap_or_else(|| "UNKNOWN".into());
        let message = &result["message"];
        let reason = filled(message)
            .or_else(|| filled(&message["message"]))
            .unwrap_or_else(|| "Unknown error".into());
        return Err(refused(format!("MBBank login failed ({code}): {reason}")));
    }
    match (data["sessionId"].as_str(), data["cust"]["deviceId"].as_str()) {
        (Some(session), Some(device)) if !session.is_empty() && !device.is_empty() => {
            Ok((session.into(), device.into()))
        }
        _ => Err(refused(
            "MBBank login response is missing session information".into(),
        )),
    }
}

fn payments(data: &Value) -> Result<Vec<Payment>> {
    ensure!(data["result"]["responseCode"] != "GW200", "Session expired");
    ensure!(
        data["result"]["ok"] == true,
        "{}",
        data["result"]["message"]
            .as_str()
            .unwrap_or("MBBank transaction history failed")
    );
    Ok(data["transactionHistoryList"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| {
            Some(Payment {
                transaction_id: format!("mbbank-{}", row["refNo"].as_str().filter(|s| !s.is_empty())?),
                amount: integer(&row["creditAmount"])?,
                content: row["description"].as_str().unwrap_or_default().into(),
                account_receiver: row["accountNo"].as_str()?.into(),
                date: readable(parse_vn(row["transactionDate"].as_str()?, "%d/%m/%Y %H:%M:%S"))?,
                gate: GateType::Mbbank,
            })
        })
        .collect())
}

#[async_trait]
impl Bank for MbBank {
    async fn prepare(&mut self, cx: &GateContext) -> Result<()> {
        if self.session.is_none() {
            ensure!(cx.captcha.available(), LOGIN_REQUIRED);
            self.sign_in(cx, None).await?;
        }
        Ok(())
    }
    fn has_session(&self) -> bool {
        self.session.is_some()
    }
    async fn login(&mut self, cx: &GateContext, owner: &Owner) -> Result<()> {
        self.sign_in(cx, Some(owner)).await
    }
    async fn history(&mut self, cx: &GateContext) -> Result<Vec<Payment>> {
        self.prepare(cx).await?;
        let result = self.fetch(cx).await;
        let ended = session_ended(result.as_ref().err(), &mut self.outage);
        if let Err(error) = &result {
            let network = error.downcast_ref::<wreq::Error>();
            if network.is_some_and(wreq::Error::is_connect) {
                sleep(Duration::from_secs(10)).await;
            } else if !cx.captcha.available() {
                // Only the owner can log in again, so not for a bank that is down or shows a page
                // instead of data.
                if !http::is_outage(error) && !network.is_some_and(wreq::Error::is_decode) {
                    self.session = None;
                }
            } else if ended {
                // MB refreshes for the next scan, never retries the failed request.
                match self.sign_in(cx, None).await {
                    Err(refusal) if refusal.is::<LoginRefused>() => {
                        self.session = None;
                        return Err(refusal);
                    }
                    Err(error) => tracing::error!("MBBank could not log in again: {error}"),
                    Ok(()) => {}
                }
            }
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::browser::tests::{answer, context, serve, NoCaptchaService};
    use crate::gates::login::ChallengeKind;
    use axum::{
        http::{HeaderMap, StatusCode},
        response::Html,
        routing::{get, post},
        Json, Router,
    };
    use std::sync::{
        atomic::{AtomicUsize, Ordering::SeqCst},
        Arc,
    };

    /// The recordings hold no login, so a refused history must not start one.
    struct Recorded(MbBank);
    #[async_trait]
    impl Bank for Recorded {
        async fn history(&mut self, cx: &GateContext) -> Result<Vec<Payment>> {
            self.0.fetch(cx).await
        }
    }

    #[tokio::test]
    async fn behaves_like_node() {
        crate::gates::golden::replay("mbbank", None, |base, _| {
            Box::new(Recorded(MbBank {
                base,
                session: Some(("SESSION".into(), "DEVICE".into())),
                outage: false,
            }))
        })
        .await;
    }

    #[test]
    fn response_checks() {
        for msg in [json!("Invalid captcha"), json!({"message":"Invalid captcha"})] {
            let err = login_session(&json!({"result":{"ok":false,"responseCode":"GW1","message":msg}}))
                .unwrap_err();
            assert_eq!(err.to_string(), "MBBank login failed (GW1): Invalid captcha");
            // A captcha that was read wrong is worth another try.
            assert!(!err.is::<LoginRefused>());
        }
        let wrong = json!({"result":{"ok":false,"responseCode":"GW21","message":"Sai mật khẩu"}});
        assert!(login_session(&wrong).unwrap_err().is::<LoginRefused>());
        let incomplete = login_session(&json!({"result":{"ok":true},"sessionId":"s"}));
        assert!(incomplete.unwrap_err().is::<LoginRefused>());
        assert!(payments(&json!({})).is_err());
        assert!(payments(&json!({"result":{"ok":true}})).unwrap().is_empty());
    }

    #[tokio::test]
    async fn login_and_expired_session() -> Result<()> {
        let (mut cx, _dir) = context(GateType::Mbbank);
        let calls = Arc::new(AtomicUsize::new(0));
        let logins = calls.clone();
        let mut bank = MbBank::new();
        bank.base = serve(Router::new().route("/pl/login", get(||async {Html(r#"<meta charset=utf-8><form id=form1><img width=24 height=24 onclick='window.clicked=true'>
            <input placeholder='Tên đăng nhập' oninput='window.user=this.value' onkeydown='window.tabbed=event.key==="Tab"'>
            <input placeholder='Nhập mật khẩu' type=password oninput='window.pass=this.value'>
            <input placeholder='NHẬP MÃ KIỂM TRA' oninput='window.code=this.value'>
            <button type=button onclick="fetch('/doLogin',{method:'POST',body:JSON.stringify([window.clicked,window.tabbed,window.user,window.pass,window.code,/Chrome\/\d+\.\d+\.\d{2,}\.\d+/.test(navigator.userAgent)])})">Đăng nhập</button>
            </form><script>fetch('/getCaptchaImage')</script>"#)}))
            .route("/getCaptchaImage",get(||async {Json(json!({"imageString":"YWJj"}))}))
            .route("/doLogin",post(move |body:String|async move {
                assert_eq!(serde_json::from_str::<Value>(&body).unwrap(),json!([true,true,"user","pass","1234",true]));
                logins.fetch_add(1,SeqCst);
                Json(json!({"result":{"ok":true},"sessionId":"new","cust":{"deviceId":"dev"}}))
            }))
            .route(HISTORY,post(|headers:HeaderMap,Json(body):Json<Value>|async move {
                assert_eq!(headers["refno"].to_str().unwrap(),body["refNo"]);
                assert_eq!(headers["x-request-id"].len(),17);
                assert_eq!(headers["deviceid"],"dev");
                assert_eq!(body["accountNo"],"123456789");
                assert_eq!(body["deviceIdCommon"],"dev");
                if body["sessionId"]=="expired" {return Json(json!({"result":{"responseCode":"GW200"}}));}
                Json(json!({"result":{"ok":true},"transactionHistoryList":[{}, {"refNo":"01","creditAmount":"11000.00","description":"PAY","accountNo":"123456789","transactionDate":"14/12/2023 04:29:00"}]}))
            }))).await;
        bank.session = Some(("expired".into(), "dev".into()));
        assert_eq!(
            bank.history(&cx).await.unwrap_err().to_string(),
            "Session expired"
        );
        assert_eq!(calls.load(SeqCst), 1);
        assert_eq!(
            bank.history(&cx).await?,
            vec![Payment {
                transaction_id: "mbbank-01".into(),
                amount: 11000,
                content: "PAY".into(),
                gate: GateType::Mbbank,
                account_receiver: cx.config.account.clone(),
                date: "2023-12-13T21:29:00Z".parse()?
            }]
        );
        assert_eq!(calls.load(SeqCst), 1);

        // MB Bank is down for a moment, which needs no other login.
        let up = std::mem::take(&mut bank.base);
        bank.base = serve(Router::new().fallback(|| async { StatusCode::BAD_GATEWAY })).await;
        assert!(bank.history(&cx).await.is_err());
        assert!(bank.has_session());

        // Without a captcha service only the owner logs in, never a scan.
        cx.captcha = Arc::new(NoCaptchaService);
        for _ in 0..2 {
            assert!(bank.history(&cx).await.is_err());
            assert!(bank.has_session());
        }
        bank.base = serve(Router::new().fallback(|| async { Html("Bảo trì") })).await;
        assert!(bank.history(&cx).await.is_err());
        assert!(bank.has_session());
        bank.base = up;
        bank.session = Some(("expired".into(), "dev".into()));
        for expected in ["Session expired", LOGIN_REQUIRED] {
            assert_eq!(bank.history(&cx).await.unwrap_err().to_string(), expected);
            assert!(!bank.has_session());
        }
        assert_eq!(calls.load(SeqCst), 1);
        let owner = Owner::default();
        let (_, challenge) = tokio::try_join!(bank.login(&cx, &owner), async {
            Ok(answer(&owner, ChallengeKind::Captcha, "1234").await)
        })?;
        assert_eq!(challenge.image.as_deref(), Some("data:image/png;base64,YWJj"));
        assert_eq!(bank.history(&cx).await?.len(), 1);
        assert_eq!(calls.load(SeqCst), 2);
        Ok(())
    }
}
