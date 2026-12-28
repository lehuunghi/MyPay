//! Notifications on Telegram, Discord and by email, all under `bots` in config.yml.
mod mail;
mod text;

use crate::error::{AppError, Result};
use crate::gates::config::text_or_number;
use crate::gates::manager::GateManager;
use crate::http;
use crate::jobs::{JobKind, NewJob};
use crate::payment_config::PaymentConfig;
use crate::payments::Payments;
use crate::settings::{random_hex, same_secret, Settings};
use crate::types::{vn_day_start, vn_now, vn_zone, GateType, Payment};
use crate::webhooks::Conditions;
use chrono::{DateTime, FixedOffset, NaiveDate, TimeDelta, Timelike, Utc};
use mail::Mailbox;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock, RwLock, Weak};
use std::time::Duration;
use text::{gate_state, one_line, shorten, summary, Language, PaymentText};
use tokio::time::sleep;
use tokio_util::sync::{CancellationToken, DropGuard};

const LINK_LIFETIME: Duration = Duration::from_secs(15 * 60);
/// Minutes until an alert or report that could not be sent is tried again.
const RETRIES: [u64; 4] = [1, 5, 15, 45];
/// The longest messages. The description stands in a payment message twice, on Discord with a
/// backslash in front of many characters.
const TELEGRAM_LIMIT: usize = 4096;
const DISCORD_LIMIT: usize = 2000;
const DESCRIPTION_LIMIT: usize = 400;

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "UPPERCASE")]
pub enum Platform {
    Telegram,
    Discord,
    Email,
}

#[derive(Clone, Deserialize, Serialize)]
struct Id(#[serde(deserialize_with = "text_or_number")] String);

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct BotConfig {
    name: String,
    #[serde(rename = "type")]
    platform: Platform,
    #[serde(default = "on")]
    enabled: bool,
    /// The bot token, the token of the Discord webhook, or the mailbox password.
    #[serde(alias = "password")]
    token: String,
    /// The Telegram chat or the ID of the Discord webhook.
    #[serde(
        default,
        deserialize_with = "text_or_number",
        skip_serializing_if = "String::is_empty"
    )]
    chat_chanel_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    chat_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    discord_group_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    mail: Option<Mailbox>,
    #[serde(default)]
    language: Language,
    #[serde(default = "on")]
    payments: bool,
    /// Tell when a bank stops working and when it works again.
    #[serde(default = "on")]
    alerts: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    min_amount: Option<i64>,
    /// Hour in Vietnam at which the summary of the day is sent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    report_hour: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    conditions: Option<Conditions>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    admin_ids: Vec<Id>,
}

fn on() -> bool {
    true
}

impl BotConfig {
    fn new(name: String, platform: Platform) -> Self {
        Self {
            name,
            platform,
            enabled: true,
            token: String::new(),
            chat_chanel_id: String::new(),
            chat_name: None,
            discord_group_id: None,
            mail: None,
            language: Language::default(),
            payments: true,
            alerts: true,
            min_amount: None,
            report_hour: None,
            conditions: None,
            admin_ids: vec![],
        }
    }

    fn check(&self) -> Result<()> {
        let missing = match self.platform {
            Platform::Telegram if self.token.trim().is_empty() => "Paste the bot token from @BotFather",
            Platform::Telegram if self.chat_chanel_id.trim().is_empty() => {
                "Connect a chat first, or enter its chat id"
            }
            Platform::Discord if self.token.trim().is_empty() || self.chat_chanel_id.trim().is_empty() => {
                "Paste the whole URL of the Discord webhook"
            }
            Platform::Email if self.token.trim().is_empty() => "Enter the password of the mailbox",
            Platform::Email => match &self.mail {
                Some(mail) => return mail.check(),
                None => "Enter the email address",
            },
            _ => return Ok(()),
        };
        Err(AppError::bad_request(missing))
    }

    /// Whether this chat may know about a payment.
    fn covers(&self, payment: &Payment) -> bool {
        self.min_amount.is_none_or(|least| payment.amount >= least)
            && self.conditions.as_ref().is_none_or(|c| c.matches(payment))
    }

    fn info(&self) -> BotInfo {
        let regex = |pick: fn(&Conditions) -> &String| {
            self.conditions
                .as_ref()
                .map_or(".*", |conditions| pick(conditions))
                .to_owned()
        };
        BotInfo {
            name: self.name.clone(),
            platform: self.platform,
            enabled: self.enabled,
            chat_id: self.chat_chanel_id.clone(),
            chat_name: self.chat_name.clone(),
            mail: self.mail.clone(),
            language: self.language,
            payments: self.payments,
            alerts: self.alerts,
            min_amount: self.min_amount,
            report_hour: self.report_hour,
            content_regex: regex(|c| &c.content_regex),
            account_regex: regex(|c| &c.account_regex),
        }
    }
}

/// What the dashboard may see: never the token or password.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BotInfo {
    name: String,
    #[serde(rename = "type")]
    platform: Platform,
    enabled: bool,
    chat_id: String,
    chat_name: Option<String>,
    mail: Option<Mailbox>,
    language: Language,
    payments: bool,
    alerts: bool,
    min_amount: Option<i64>,
    report_hour: Option<u32>,
    content_regex: String,
    account_regex: String,
}

/// A missing field keeps its value while editing.
#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct BotInput {
    name: Option<String>,
    #[serde(rename = "type")]
    platform: Option<Platform>,
    enabled: Option<bool>,
    token: Option<String>,
    chat_id: Option<String>,
    chat_name: Option<String>,
    admin_id: Option<String>,
    discord_url: Option<String>,
    address: Option<String>,
    username: Option<String>,
    host: Option<String>,
    port: Option<u16>,
    /// Separated by commas.
    to: Option<String>,
    language: Option<Language>,
    payments: Option<bool>,
    alerts: Option<bool>,
    /// Zero for every amount.
    min_amount: Option<i64>,
    /// Anything but 0 to 23 turns the report off.
    report_hour: Option<i64>,
    content_regex: Option<String>,
    account_regex: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct LinkInput {
    /// The bot being edited, whose stored token is used when there is no new one.
    name: Option<String>,
    token: Option<String>,
    language: Language,
}

#[derive(Serialize)]
pub struct BotTest {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Waits for the owner to send `code` to the bot, which tells the chat to write to.
struct Link {
    token: String,
    code: String,
    language: Language,
    chat: Option<LinkedChat>,
    error: Option<String>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct LinkedChat {
    id: String,
    name: String,
    admin_id: Option<String>,
}

/// Telegram allows one reader per token, however many chats use the bot.
struct Listener {
    secret: String,
    _stop: DropGuard,
}

struct Api {
    client: http::Client,
    telegram: String,
    discord: String,
}

/// Everyone who is told about payments and bank errors.
pub struct Bots {
    config: PaymentConfig,
    items: RwLock<Vec<Arc<BotConfig>>>,
    editing: tokio::sync::Mutex<()>,
    api: Api,
    domain: Option<String>,
    app: OnceLock<(Weak<GateManager>, Arc<Payments>)>,
    listeners: Mutex<HashMap<String, Listener>>,
    link: Mutex<Option<Link>>,
    /// The newest alert of each gateway. An older one that still waits is no longer true.
    alerts: Mutex<HashMap<String, Arc<()>>>,
}

impl Bots {
    pub fn load(config: &PaymentConfig, settings: Arc<Settings>) -> Result<Self> {
        Ok(Self {
            items: RwLock::new(Self::read(config)?),
            config: config.clone(),
            editing: tokio::sync::Mutex::default(),
            api: Api {
                client: http::plain_client()?,
                telegram: "https://api.telegram.org".into(),
                discord: "https://discord.com/api".into(),
            },
            domain: settings.service_domain.clone(),
            app: OnceLock::new(),
            listeners: Mutex::default(),
            link: Mutex::default(),
            alerts: Mutex::default(),
        })
    }

    fn read(config: &PaymentConfig) -> Result<Vec<Arc<BotConfig>>> {
        let mut items = Vec::new();
        for entry in config.section("bots")? {
            if entry.get("token").and_then(|v| v.as_str()) == Some("--") {
                continue;
            }
            let name = entry
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("?")
                .to_owned();
            let invalid = || {
                AppError::internal(format!("config.yml is invalid: bots.{name} needs type TELEGRAM, DISCORD or EMAIL, token, chat_chanel_id (or mail) and conditions with valid regexes"))
            };
            if entry.get("conditions").is_some_and(|c| !c.is_mapping()) {
                return Err(invalid());
            }
            let bot: BotConfig = serde_norway::from_value(entry).map_err(|_| invalid())?;
            if bot.name.is_empty()
                || bot.check().is_err()
                || bot.report_hour.is_some_and(|hour| hour > 23)
                || bot.discord_group_id.as_ref().is_some_and(String::is_empty)
                || bot.admin_ids.iter().any(|id| id.0.is_empty())
            {
                return Err(invalid());
            }
            items.push(Arc::new(bot));
        }
        Ok(items)
    }

    /// Starts reading Telegram and sending the daily reports.
    pub fn start(self: &Arc<Self>, gates: &Arc<GateManager>, payments: Arc<Payments>) {
        if self.app.set((Arc::downgrade(gates), payments)).is_err() {
            return;
        }
        self.listen();
        let bots = self.clone();
        tokio::spawn(async move {
            let mut last = vn_now();
            loop {
                // Looks at the clock every minute: a computer may sleep in between.
                sleep(Duration::from_secs(60)).await;
                let now = vn_now();
                for hour in hours_since(std::mem::replace(&mut last, now), now) {
                    bots.report(hour);
                }
            }
        });
    }

    fn all(&self) -> Vec<Arc<BotConfig>> {
        let items = self.items.read().unwrap();
        items.iter().filter(|bot| bot.enabled).cloned().collect()
    }

    fn get(&self, name: &str) -> Result<Arc<BotConfig>> {
        let items = self.items.read().unwrap();
        let bot = items.iter().find(|bot| bot.name == name).cloned();
        bot.ok_or_else(|| AppError::not_found("Bot not found"))
    }

    pub fn list(&self) -> Vec<BotInfo> {
        self.items.read().unwrap().iter().map(|bot| bot.info()).collect()
    }

    /// Creates a bot, or edits `editing`; blank secrets keep the stored ones.
    pub async fn save(self: &Arc<Self>, input: BotInput, editing: Option<&str>) -> Result<BotInfo> {
        let _guard = self.editing.lock().await;
        let mut bot = match editing {
            Some(name) => (*self.get(name)?).clone(),
            None => {
                let platform = input
                    .platform
                    .ok_or_else(|| AppError::bad_request("Choose Telegram, Discord or email"))?;
                BotConfig::new(self.new_name(input.name.as_deref(), platform)?, platform)
            }
        };
        let filled = |text: &Option<String>| {
            let text = text.as_deref().map(str::trim);
            text.filter(|text| !text.is_empty()).map(str::to_owned)
        };
        match bot.platform {
            Platform::Telegram => {
                if let Some(token) = filled(&input.token) {
                    bot.token = check_token(token)?;
                }
                if let Some(chat) = filled(&input.chat_id) {
                    if chat != bot.chat_chanel_id {
                        bot.chat_name = None;
                        // Whoever connects the new chat takes over. A channel has a name but does
                        // not tell who that was.
                        if filled(&input.admin_id).or(filled(&input.chat_name)).is_some() {
                            bot.admin_ids.clear();
                        }
                    }
                    bot.chat_chanel_id = chat;
                }
                bot.chat_name = filled(&input.chat_name).or(bot.chat_name);
                if let Some(id) = filled(&input.admin_id) {
                    if !bot.admin_ids.iter().any(|known| known.0 == id) {
                        bot.admin_ids.push(Id(id));
                    }
                }
            }
            Platform::Discord => {
                if let Some(url) = filled(&input.discord_url) {
                    (bot.chat_chanel_id, bot.token) = discord_webhook(&url)
                        .ok_or_else(|| AppError::bad_request("Paste the whole URL of the Discord webhook"))?;
                }
            }
            Platform::Email => {
                let known = || bot.mail.as_ref().map(|mail| mail.address.clone());
                if let Some(address) = filled(&input.address).or_else(known) {
                    let password = filled(&input.token);
                    let old = bot.mail.take();
                    let moved = old.as_ref().is_none_or(|old| old.address != address);
                    let host = filled(&input.host).map(|host| host.to_ascii_lowercase());
                    let (host, port) = match (host, &old) {
                        (host, Some(old))
                            if !moved
                                && host
                                    .as_ref()
                                    .is_none_or(|host| host.eq_ignore_ascii_case(&old.host)) =>
                        {
                            (old.host.clone(), input.port.unwrap_or(old.port))
                        }
                        (Some(host), _) => (host, input.port.unwrap_or(465)),
                        (None, _) => mail::find_server(&mail::domain_of(&address)).await?,
                    };
                    let same_address = old.as_ref().filter(|_| !moved);
                    let mut to: Vec<String> = match (&input.to, same_address) {
                        (None, Some(old)) => old.to.clone(),
                        (to, _) => to
                            .iter()
                            .flat_map(|to| to.split([',', ';', '\n']))
                            .map(|to| to.trim().to_owned())
                            .filter(|to| !to.is_empty())
                            .collect(),
                    };
                    if to.is_empty() {
                        to.push(address.clone());
                    }
                    let mail = Mailbox {
                        address,
                        username: match (&input.username, same_address) {
                            (None, Some(old)) => old.username.clone(),
                            (username, _) => filled(username),
                        },
                        host,
                        port,
                        to,
                    };
                    // The stored password must not go to a server it was not given for.
                    let same_login = old.is_some_and(|old| {
                        old.address == mail.address
                            && old.host == mail.host
                            && old.port == mail.port
                            && old.username == mail.username
                    });
                    bot.token = match password {
                        // Google shows an app password in groups of four letters.
                        Some(password) if mail.host == "smtp.gmail.com" => {
                            password.split_whitespace().collect()
                        }
                        Some(password) => password,
                        None if same_login => bot.token,
                        None => return Err(AppError::bad_request("Enter the password of the mailbox")),
                    };
                    bot.mail = Some(mail);
                }
            }
        }
        bot.enabled = input.enabled.unwrap_or(bot.enabled);
        bot.language = input.language.unwrap_or(bot.language);
        bot.payments = input.payments.unwrap_or(bot.payments);
        bot.alerts = input.alerts.unwrap_or(bot.alerts);
        if let Some(amount) = input.min_amount {
            bot.min_amount = Some(amount).filter(|amount| *amount > 0);
        }
        if let Some(hour) = input.report_hour {
            bot.report_hour = u32::try_from(hour).ok().filter(|hour| *hour < 24);
        }
        if input.content_regex.is_some() || input.account_regex.is_some() {
            let old = bot.conditions.as_ref();
            let conditions = Conditions::from_input(input.content_regex, input.account_regex, old)?;
            bot.conditions = Some(conditions);
        }
        bot.check()?;
        let Ok(serde_norway::Value::Mapping(entry)) = serde_norway::to_value(&bot) else {
            return Err(AppError::internal("Could not store the bot"));
        };
        self.config.set("bots", &bot.name, Some(entry)).await?;
        *self.items.write().unwrap() = Self::read(&self.config)?;
        self.link.lock().unwrap().take_if(|link| link.token == bot.token);
        self.listen();
        if bot.platform == Platform::Telegram && bot.enabled {
            let (bots, bot) = (self.clone(), bot.clone());
            tokio::spawn(async move { bots.show_commands(&bot).await });
        }
        Ok(bot.info())
    }

    fn new_name(&self, wanted: Option<&str>, platform: Platform) -> Result<String> {
        let taken =
            |name: &str| -> Result<bool> { Ok(self.get(name).is_ok() || self.config.has("bots", name)?) };
        let wanted = wanted.unwrap_or_default().trim();
        if wanted.is_empty() {
            let kind = format!("{platform:?}").to_lowercase();
            let mut number = 1;
            while taken(&format!("{kind}_{number}"))? {
                number += 1;
            }
            return Ok(format!("{kind}_{number}"));
        }
        let allowed = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
        if !(3..=50).contains(&wanted.len()) || !wanted.chars().all(allowed) {
            return Err(AppError::bad_request(
                "The name must be 3-50 letters, digits, hyphens or underscores",
            ));
        }
        if taken(wanted)? {
            return Err(AppError::bad_request("This name is already used"));
        }
        Ok(wanted.to_owned())
    }

    pub async fn remove(self: &Arc<Self>, name: &str) -> Result<()> {
        let _guard = self.editing.lock().await;
        self.get(name)?;
        self.config.set("bots", name, None).await?;
        *self.items.write().unwrap() = Self::read(&self.config)?;
        self.listen();
        Ok(())
    }

    /// Sends one sample payment right away, without the queue.
    pub async fn test(&self, name: &str) -> Result<BotTest> {
        let bot = self.get(name)?;
        let now = Utc::now();
        let payment = Payment {
            transaction_id: format!("TEST-{}", now.timestamp_millis()),
            content: "MYPAY TEST".into(),
            amount: 10000,
            date: now,
            gate: GateType::Vcbbank,
            account_receiver: "0000000000".into(),
        };
        let error = self.send_payment(&bot, &payment).await.err();
        Ok(BotTest {
            ok: error.is_none(),
            error: error.map(|error| error.message),
        })
    }

    /// Starts waiting for the owner to open the bot, so nobody has to look up a chat id.
    pub async fn start_link(self: &Arc<Self>, input: LinkInput) -> Result<Value> {
        let stored = input.name.as_deref().map(|name| self.get(name)).transpose()?;
        let token = match (&input.token, stored) {
            (Some(token), _) if !token.trim().is_empty() => check_token(token.trim().to_owned())?,
            // The secret of a mailbox or of Discord must not go to Telegram.
            (_, Some(bot)) if bot.platform == Platform::Telegram => bot.token.clone(),
            _ => return Err(AppError::bad_request("Paste the bot token from @BotFather")),
        };
        let me = self.api.telegram(&token, "getMe", json!({})).await;
        let me = me.map_err(|error| AppError::bad_request(error.message))?;
        let username = me["username"].as_str().unwrap_or_default().to_owned();
        let code = random_hex(8);
        *self.link.lock().unwrap() = Some(Link {
            token,
            code: code.clone(),
            language: input.language,
            chat: None,
            error: None,
        });
        self.listen();
        let (bots, sent) = (self.clone(), code.clone());
        tokio::spawn(async move {
            sleep(LINK_LIFETIME).await;
            bots.link.lock().unwrap().take_if(|link| link.code == sent);
            bots.listen();
        });
        Ok(json!({
            "username": username,
            "url": format!("https://t.me/{username}?start={code}"),
            "groupUrl": format!("https://t.me/{username}?startgroup={code}"),
            "code": code,
        }))
    }

    pub fn link_state(&self, code: &str) -> Result<Value> {
        match &*self.link.lock().unwrap() {
            Some(link) if link.code == code => Ok(json!({ "chat": link.chat, "error": link.error })),
            _ => Err(AppError::not_found("The link has expired, connect again")),
        }
    }

    /// Reads exactly the Telegram bots that are in use.
    fn listen(self: &Arc<Self>) {
        if self.app.get().is_none() {
            return;
        }
        // Before the bots are read, or an older list could win over a newer one.
        let mut listeners = self.listeners.lock().unwrap();
        let mut tokens: HashSet<String> = self
            .all()
            .iter()
            .filter(|bot| bot.platform == Platform::Telegram)
            .map(|bot| bot.token.clone())
            .collect();
        tokens.extend(self.link.lock().unwrap().iter().map(|link| link.token.clone()));
        listeners.retain(|token, _| tokens.remove(token));
        for token in tokens {
            let (secret, stop) = (random_hex(16), CancellationToken::new());
            let listener = Listener {
                secret: secret.clone(),
                _stop: stop.clone().drop_guard(),
            };
            listeners.insert(token.clone(), listener);
            let bots = self.clone();
            tokio::spawn(async move {
                tokio::select! {
                    () = stop.cancelled() => {}
                    () = bots.receive(&token, &secret) => {}
                }
            });
        }
    }

    /// A webhook when SERVICE_DOMAIN is set, polling otherwise.
    async fn receive(self: &Arc<Self>, token: &str, secret: &str) {
        let webhook = self
            .domain
            .as_ref()
            // Without the token, which a proxy in front of Mypay would write to its log.
            .map(|domain| json!({"url": format!("https://{domain}/bot/telegram"), "secret_token": secret}));
        let mut ready = false;
        let mut offset = 0;
        let mut delay = 1;
        while self.app.get().is_some_and(|(gates, _)| gates.strong_count() > 0) {
            let result = if let Some(webhook) = &webhook {
                match self.api.telegram(token, "setWebhook", webhook.clone()).await {
                    Ok(_) => return self.link_error(token, None),
                    Err(error) => Err(error),
                }
            } else if !ready {
                let answer = self.api.telegram(token, "deleteWebhook", json!({})).await;
                answer.map(|_| ready = true)
            } else {
                let body = json!({"timeout":30,"offset":offset});
                let answer = self.api.telegram(token, "getUpdates", body).await;
                answer.and_then(|data| {
                    let updates = data
                        .as_array()
                        .ok_or_else(|| AppError::internal("Invalid response from Telegram"))?;
                    for update in updates {
                        if let Some(id) = update.get("update_id").and_then(Value::as_i64) {
                            offset = offset.max(id.saturating_add(1));
                            self.handle(token, update);
                        }
                    }
                    Ok(())
                })
            };
            if let Err(e) = result {
                tracing::warn!("Could not receive messages from Telegram: {e}");
                self.link_error(token, Some(e.message));
                sleep(Duration::from_secs(delay)).await;
                delay = (delay * 2).min(60);
            } else {
                self.link_error(token, None);
                delay = 1;
            }
        }
    }

    fn link_error(&self, token: &str, error: Option<String>) {
        if let Some(link) = &mut *self.link.lock().unwrap() {
            if link.token == token {
                link.error = error;
            }
        }
    }

    /// POST /bot/telegram from Telegram. The secret, random for each bot, says which one it is for.
    pub fn telegram_update(self: &Arc<Self>, secret: Option<&str>, update: &Value) {
        let (Some(_), Some(secret)) = (&self.domain, secret) else {
            return;
        };
        let token = {
            let listeners = self.listeners.lock().unwrap();
            let mut known = listeners.iter();
            known
                .find(|(_, listener)| same_secret(&listener.secret, secret))
                .map(|(token, _)| token.clone())
        };
        if let Some(token) = token {
            self.handle(&token, update);
        }
    }

    fn handle(self: &Arc<Self>, token: &str, update: &Value) {
        let Some(message) = update.get("message").or(update.get("channel_post")) else {
            return;
        };
        let id = |path: &str| match message.pointer(path)? {
            Value::Number(n) => Some(n.to_string()),
            Value::String(s) => Some(s.clone()),
            _ => None,
        };
        let (Some(chat_id), Some(text)) = (id("/chat/id"), message.get("text").and_then(Value::as_str))
        else {
            return;
        };
        // A post in a channel has no author. Anonymous administrators of every group in the world
        // write with the same id, and so do channels that write in a group.
        let user_id = id("/from/id").filter(|_| message.get("sender_chat").is_none());
        let Some(reply) = self
            .link_chat(token, text, &chat_id, user_id.clone(), message)
            .or_else(|| self.command(token, text, &chat_id, user_id.as_deref()))
        else {
            return;
        };
        let (bots, token) = (self.clone(), token.to_owned());
        let body = json!({"chat_id": message["chat"]["id"], "text": shorten(&reply, TELEGRAM_LIMIT)});
        tokio::spawn(async move {
            if let Err(e) = bots.api.telegram(&token, "sendMessage", body).await {
                tracing::error!("Could not reply on Telegram: {e}");
            }
        });
    }

    /// "/start <code>" from the link, or the code alone in a channel.
    fn link_chat(
        &self,
        token: &str,
        text: &str,
        chat_id: &str,
        admin_id: Option<String>,
        message: &Value,
    ) -> Option<String> {
        let mut link = self.link.lock().unwrap();
        let code = text.split_whitespace().last()?;
        // Once only: everybody in the group can read the code.
        let link = link
            .as_mut()
            .filter(|link| link.token == token && link.code == code && link.chat.is_none())?;
        let name = ["title", "first_name", "username"]
            .iter()
            .find_map(|key| message["chat"][key].as_str());
        link.chat = Some(LinkedChat {
            id: chat_id.into(),
            name: name.unwrap_or(chat_id).into(),
            admin_id,
        });
        Some(
            link.language
                .t("✅ Connected. Go back to Mypay and press “Save”.", &[]),
        )
    }

    fn command(
        self: &Arc<Self>,
        token: &str,
        text: &str,
        chat_id: &str,
        user_id: Option<&str>,
    ) -> Option<String> {
        let bots = self.all();
        let bots: Vec<_> = bots
            .iter()
            .map(|bot| &**bot)
            .filter(|bot| bot.platform == Platform::Telegram && bot.token == token)
            .collect();
        let is_admin = |bot: &BotConfig| bot.admin_ids.iter().any(|id| Some(&id.0[..]) == user_id);
        // One chat can have several entries, such as one for each account.
        let in_chat = |bot: &BotConfig| bot.chat_chanel_id == chat_id;
        let is_here = bots.iter().any(|bot| in_chat(bot));
        let entries: Vec<&BotConfig> = bots
            .iter()
            .copied()
            .filter(|bot| if is_here { in_chat(bot) } else { is_admin(bot) })
            .collect();
        let language = entries.first().or(bots.first())?.language;
        let admin = entries.iter().any(|bot| is_admin(bot));
        let member = !entries.is_empty();
        // Whoever is in the chat already sees these payments.
        let shown: Vec<_> = entries.iter().filter(|bot| admin || bot.payments).collect();
        let sees_payments = !shown.is_empty();
        let covers = |payment: &Payment| shown.iter().any(|bot| bot.covers(payment));
        let (gates, payments) = self.app.get()?;
        let gates = gates.upgrade()?;
        let say = |english: &str, values: &[&str]| language.t(english, values);

        let mut words = text.split_whitespace();
        // Groups write "/today@name_of_the_bot".
        let command = words.next()?.split('@').next()?.to_ascii_lowercase();
        Some(match &command[..] {
            "/chatid" => say("Your chat id: {}", &[chat_id]),
            "/userid" => say("Your user id: {}", &[user_id?]),
            "/stopcron" | "/pause" if admin => {
                let minutes = words.next().and_then(parse_minutes).unwrap_or(5);
                gates.stop_all_cron(minutes);
                say("Scans paused for {} minutes", &[&minutes.to_string()])
            }
            "/startcron" | "/resume" if admin => {
                gates.start_all_cron();
                say("Scans are running again", &[])
            }
            "/stopcron" | "/pause" | "/startcron" | "/resume" if member => {
                say("Only who connected this chat can do this.", &[])
            }
            "/today" if sees_payments => self.summary_of(language, covers, vn_now().date_naive(), 1).ok()?,
            "/week" if sees_payments => self.summary_of(language, covers, vn_now().date_naive(), 7).ok()?,
            "/latest" if sees_payments => {
                let mut latest = payments.list();
                latest.retain(covers);
                if latest.len() < 5 {
                    // They may be older than those in memory.
                    latest = payments
                        .between(DateTime::UNIX_EPOCH..Utc::now() + TimeDelta::days(1))
                        .ok()?;
                    latest.retain(covers);
                }
                if latest.is_empty() {
                    return Some(say("No transactions yet.", &[]));
                }
                let lines = latest.iter().take(5).map(|payment| {
                    let date = payment.date.with_timezone(&vn_zone()).format("%H:%M %d/%m");
                    format!(
                        "{date}  +{} · {}\n{}",
                        language.money(payment.amount),
                        payment.gate.bank().1,
                        shorten(&one_line(&payment.content), DESCRIPTION_LIMIT)
                    )
                });
                lines.collect::<Vec<_>>().join("\n\n")
            }
            "/today" | "/week" | "/latest" if member => {
                say("This chat gets no messages about transactions.", &[])
            }
            "/banks" if member => {
                let mut targets = gates.targets();
                targets.retain(|target| {
                    let mut conditions = entries.iter().map(|bot| bot.conditions.as_ref());
                    conditions.any(|c| c.is_none_or(|c| c.matches_account(&target.account_no)))
                });
                let lines = targets.into_iter().map(|target| {
                    let status = gates.status(&target.gateway_name);
                    let mut line = format!(
                        "{} · {} {}",
                        gate_state(language, status.state),
                        target.bank_name,
                        target.account_no
                    );
                    if let Some(message) = status.message {
                        line.push_str(&format!("\n{}", language.message(&message)));
                    }
                    line
                });
                let lines = lines.collect::<Vec<_>>().join("\n");
                if lines.is_empty() {
                    say("No gateway is turned on", &[])
                } else {
                    lines
                }
            }
            "/start" | "/help" if member => {
                let lines = COMMANDS
                    .iter()
                    .map(|(name, about)| format!("/{name} - {}", say(about, &[])));
                lines.collect::<Vec<_>>().join("\n")
            }
            _ => return None,
        })
    }

    /// The menu Telegram shows next to the message box.
    async fn show_commands(&self, bot: &BotConfig) {
        let commands: Vec<_> = COMMANDS
            .iter()
            .map(|(name, about)| json!({"command": name, "description": bot.language.t(about, &[])}))
            .collect();
        let body = json!({"commands": commands, "scope": {"type": "chat", "chat_id": bot.chat_chanel_id}});
        if let Err(e) = self.api.telegram(&bot.token, "setMyCommands", body).await {
            tracing::warn!("Could not set the Telegram menu: {e}");
        }
    }

    /// The transfers a chat may know about, in the days up to `last`.
    fn summary_of(
        &self,
        language: Language,
        covers: impl Fn(&Payment) -> bool,
        last: NaiveDate,
        days: i64,
    ) -> anyhow::Result<String> {
        let (_, payments) = self
            .app
            .get()
            .ok_or_else(|| anyhow::anyhow!("Bots have not started"))?;
        let first = last - TimeDelta::days(days - 1);
        let range = vn_day_start(first)..vn_day_start(last + TimeDelta::days(1));
        let date = last.format("%d/%m/%Y").to_string();
        let title = match days {
            1 if last == vn_now().date_naive() => language.t("Today, {}", &[&date]),
            1 => date,
            _ => language.t("Last {} days", &[&days.to_string()]),
        };
        let mut payments = payments.between(range)?;
        // Fake money is no income.
        payments.retain(|payment| payment.gate != GateType::Test && covers(payment));
        Ok(summary(language, &title, &payments))
    }

    /// The report of the day that is ending; at midnight that is the day before.
    fn report(self: &Arc<Self>, time: DateTime<FixedOffset>) {
        let day = (time - TimeDelta::hours(1)).date_naive();
        for bot in self.all() {
            if bot.report_hour == Some(time.hour()) {
                match self.summary_of(bot.language, |payment| bot.covers(payment), day, 1) {
                    Ok(text) => self.tell(bot, text, || true),
                    Err(error) => tracing::error!("Could not write the daily report: {error}"),
                }
            }
        }
    }

    pub(crate) fn plan_reminders(
        self: &Arc<Self>,
        db: std::sync::Weak<crate::db::Db>,
        sites: std::sync::Weak<crate::sites::Sites>,
    ) {
        let weak = Arc::downgrade(self);
        tokio::spawn(async move {
            loop {
                {
                    let (Some(bots), Some(db), Some(sites)) = (weak.upgrade(), db.upgrade(), sites.upgrade())
                    else {
                        return;
                    };
                    let today = vn_now().date_naive();
                    let recipients: Vec<_> = bots
                        .all()
                        .into_iter()
                        .filter(|bot| bot.platform == Platform::Telegram && bot.alerts)
                        .collect();
                    if !recipients.is_empty() && vn_now().hour() >= 8 {
                        for shop in sites.list() {
                            if shop["enabled"] != true {
                                continue;
                            }
                            let Some(id) = shop["id"].as_str() else { continue };
                            let end = match db.reminder(id, today) {
                                Ok(Some(end)) => end,
                                Ok(None) => continue,
                                Err(error) => {
                                    tracing::warn!("Plan reminder failed: {error}");
                                    continue;
                                }
                            };
                            for bot in &recipients {
                                let title = one_line(shop["title"].as_str().unwrap_or_default());
                                let text = bot
                                    .language
                                    .t("Store {} expires on {}", &[&title, &end.to_string()]);
                                let (db, id, sites) = (db.clone(), id.to_owned(), sites.clone());
                                bots.tell(bot.clone(), text, move || {
                                    vn_now().date_naive() == today
                                        && db.still_due(&id, end)
                                        && sites.get(&id).is_ok_and(|s| s.enabled)
                                });
                            }
                        }
                    }
                }
                sleep(Duration::from_secs(900)).await;
            }
        });
    }

    /// Tells every bot that wants to know about the banks.
    pub fn alert(self: &Arc<Self>, english: &str, gateway: &str, reason: &str) {
        let this = Arc::new(());
        self.alerts.lock().unwrap().insert(gateway.into(), this.clone());
        for bot in self.all() {
            if bot.alerts {
                let reason = bot.language.message(&one_line(reason));
                let text = bot.language.t(english, &[gateway, &reason]);
                let (bots, gateway, this) = (self.clone(), gateway.to_owned(), this.clone());
                self.tell(bot, text, move || {
                    Arc::ptr_eq(&bots.alerts.lock().unwrap()[&gateway], &this)
                });
            }
        }
    }

    /// Sends a text, again and again while it is still true.
    fn tell(
        self: &Arc<Self>,
        bot: Arc<BotConfig>,
        text: String,
        is_true: impl Fn() -> bool + Send + 'static,
    ) {
        let bots = self.clone();
        let entry = |bot: &BotConfig| serde_norway::to_value(bot).ok();
        tokio::spawn(async move {
            for minutes in RETRIES.into_iter().map(Some).chain([None]) {
                let Err(e) = bots.send(&bot, &text).await else {
                    return;
                };
                tracing::error!("[{}] Could not send the notification: {e}", bot.name);
                let Some(minutes) = minutes else { return };
                sleep(Duration::from_secs(minutes * 60)).await;
                // Changed or turned off meanwhile.
                if !is_true() || !bots.all().iter().any(|known| entry(known) == entry(&bot)) {
                    return;
                }
            }
        });
    }

    pub fn jobs_for(&self, payment: &Payment) -> Vec<NewJob> {
        self.all()
            .iter()
            .filter(|bot| bot.payments && bot.covers(payment))
            .map(|bot| NewJob {
                kind: JobKind::Bot,
                target: bot.name.clone(),
                payment: payment.clone(),
            })
            .collect()
    }

    /// One delivery attempt of a payment message.
    pub async fn deliver(&self, name: &str, payment: &Payment) -> Result<()> {
        let bot = self.get(name)?;
        if !bot.enabled {
            // Tried again, because it may be on again soon.
            return Err(AppError::internal("This bot is turned off"));
        }
        self.send_payment(&bot, payment).await
    }

    async fn send_payment(&self, bot: &BotConfig, payment: &Payment) -> Result<()> {
        let parts = PaymentText::new(bot.language, payment);
        let content = &shorten(&one_line(&payment.content), DESCRIPTION_LIMIT);
        let label = |english| bot.language.t(english, &[]);
        match bot.platform {
            Platform::Telegram => {
                let text = parts.plain(bot.language, content, "", "");
                self.send(bot, &text).await
            }
            Platform::Discord => {
                // In the code block nothing but the backticks counts.
                let block = content.replace('`', "'");
                let body = json!({
                    "content": parts.plain(bot.language, &discord_text(content), "*", "**"), "tts": false,
                    "embeds": [{
                        "title": format!("💳 ({}) - {}", parts.gate, parts.account), "description": "\n", "color": 2326507,
                        "fields": [
                            {"name": format!("📅 {}", label("Time")), "value": parts.date},
                            {"name": format!("💰 {}:", label("Amount")), "value": parts.amount, "inline": true},
                            {"name": format!("📇 {}: ", label("Description")), "value": format!("```{block}```")}
                        ],
                        "footer": {"text": parts.footer}
                    }], "components": [], "actions": {}
                });
                self.api.discord(bot, body).await
            }
            Platform::Email => {
                let mail = bot.mail.as_ref().ok_or_else(no_mailbox)?;
                let subject = format!("+{} {content}", parts.amount);
                let text = parts.plain(bot.language, content, "", "");
                let html = parts.html(bot.language, content);
                mail.send(&bot.token, &subject, text, Some(html)).await
            }
        }
    }

    async fn send(&self, bot: &BotConfig, text: &str) -> Result<()> {
        match bot.platform {
            Platform::Telegram => {
                let body = json!({"chat_id": bot.chat_chanel_id, "text": shorten(text, TELEGRAM_LIMIT)});
                let answer = self.api.telegram(&bot.token, "sendMessage", body).await;
                answer.map(drop)
            }
            Platform::Discord => {
                let body = json!({ "content": shorten(&discord_text(text), DISCORD_LIMIT) });
                self.api.discord(bot, body).await
            }
            Platform::Email => {
                let mail = bot.mail.as_ref().ok_or_else(no_mailbox)?;
                let subject = text.lines().next().unwrap_or("Mypay");
                mail.send(&bot.token, subject, text.to_owned(), None).await
            }
        }
    }
}

const COMMANDS: [(&str, &str); 6] = [
    ("today", "Money received today"),
    ("week", "Money received in the last 7 days"),
    ("latest", "The 5 latest transactions"),
    ("banks", "Status of the banks"),
    ("pause", "Pause the scans for some minutes"),
    ("resume", "Resume the scans"),
];

/// The hours that have begun since `last`, newest first and each of the day once at most.
fn hours_since(
    last: DateTime<FixedOffset>,
    now: DateTime<FixedOffset>,
) -> impl Iterator<Item = DateTime<FixedOffset>> {
    // The zone of Vietnam is a whole number of hours away.
    let hour = |time: DateTime<FixedOffset>| time.timestamp().div_euclid(3600);
    (hour(last) + 1..=hour(now))
        .rev()
        .take(24)
        .filter_map(|hour| DateTime::from_timestamp(hour * 3600, 0))
        .map(|time| time.with_timezone(&vn_zone()))
}

fn no_mailbox() -> AppError {
    AppError::internal("Enter the email address")
}

/// Also keeps anything else out of the URL it becomes a part of.
fn check_token(token: String) -> Result<String> {
    let allowed = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
    match token.split_once(':') {
        Some((id, key))
            if !id.is_empty()
                && id.bytes().all(|b| b.is_ascii_digit())
                && key.len() >= 20
                && key.chars().all(allowed) =>
        {
            Ok(token)
        }
        _ => Err(AppError::bad_request(
            "This is not a bot token. It looks like 123456789:AAF... in the message from @BotFather",
        )),
    }
}

/// Shown as written: a transfer description must not be able to hide a link behind other words.
fn discord_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if r"\*_~`|[]()<>#".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// The ID and token in https://discord.com/api/webhooks/<id>/<token>.
fn discord_webhook(url: &str) -> Option<(String, String)> {
    let url = url::Url::parse(url).ok()?;
    let host = url.host_str()?;
    if !["discord.com", "discordapp.com"]
        .iter()
        .any(|known| host == *known || host.ends_with(&format!(".{known}")))
    {
        return None;
    }
    let mut parts = url
        .path_segments()?
        .skip_while(|part| *part != "webhooks")
        .skip(1);
    let (id, token) = (parts.next()?, parts.next()?);
    let allowed = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
    let valid = !id.is_empty()
        && id.bytes().all(|b| b.is_ascii_digit())
        && !token.is_empty()
        && token.chars().all(allowed);
    valid.then(|| (id.into(), token.into()))
}

impl Api {
    async fn discord(&self, bot: &BotConfig, mut body: Value) -> Result<()> {
        // A transfer description must not be able to call @everyone.
        body["allowed_mentions"] = json!({"parse": []});
        // The URL holds the token, so it is never logged.
        let response = self
            .client
            .post(format!(
                "{}/webhooks/{}/{}",
                self.discord, bot.chat_chanel_id, bot.token
            ))
            .header(http::header::ACCEPT, "application/json, text/plain, */*")
            .header(http::header::USER_AGENT, "Mypay")
            .json(&body)
            .send()
            .await
            .map_err(|_| AppError::internal("Could not reach Discord"))?;
        match response.status().as_u16() {
            200..=299 => Ok(()),
            401 | 404 => Err(AppError::internal("This Discord webhook does not exist any more")),
            code => Err(AppError::internal(format!("Discord HTTP {code}"))),
        }
    }

    async fn telegram(&self, token: &str, method: &str, body: Value) -> Result<Value> {
        // Neither the request URL nor Telegram's error description is safe to log.
        let response = self
            .client
            .post(format!("{}/bot{token}/{method}", self.telegram))
            .json(&body)
            .send()
            .await
            .map_err(|_| AppError::internal("Could not reach Telegram"))?;
        match response.status().as_u16() {
            200..=299 => {}
            401 | 404 => return Err(AppError::internal("Telegram does not accept this bot token")),
            403 => return Err(AppError::internal("The bot was blocked or removed from the chat")),
            400 if method == "sendMessage" => {
                let answer: Value = response.json().await.unwrap_or_default();
                let moved = answer["parameters"].get("migrate_to_chat_id").is_some();
                return Err(AppError::internal(if moved {
                    "This Telegram group has a new chat id. Connect it again"
                } else {
                    "Telegram did not find this chat. Open the bot and press Start first"
                }));
            }
            409 => {
                return Err(AppError::internal(
                    "Another program is already reading this Telegram bot",
                ))
            }
            code => return Err(AppError::internal(format!("Telegram HTTP {code}"))),
        }
        let mut data: Value = response
            .json()
            .await
            .map_err(|_| AppError::internal("Invalid response from Telegram"))?;
        if data.get("ok").and_then(Value::as_bool) != Some(true) {
            return Err(AppError::internal("Telegram refused the request"));
        }
        Ok(data.get_mut("result").map(Value::take).unwrap_or_default())
    }
}

fn parse_minutes(s: &str) -> Option<u64> {
    let digits = s.trim_end_matches(|c: char| !c.is_ascii_digit());
    digits.parse().ok().filter(|n| (1..=60).contains(n))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gates::manager::Events;
    use crate::proxy::Proxies;
    use crate::types::{parse_vn, GateType};
    use axum::{
        extract::OriginalUri,
        http::{HeaderMap, StatusCode},
        routing::post,
        Json, Router,
    };
    use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver};

    struct Fake;
    impl Events for Fake {
        fn transfers_seen(&self, _: &[Payment]) -> bool {
            true
        }
    }
    #[async_trait::async_trait]
    impl crate::captcha::CaptchaSolver for Fake {
        async fn solve(&self, _: &str) -> anyhow::Result<String> {
            anyhow::bail!("no captcha")
        }
    }

    fn gates() -> Arc<GateManager> {
        GateManager::new(
            Arc::new(Settings::for_embedding("config.yml".into())),
            Arc::new(Fake),
            Proxies::default(),
            Arc::new(Fake),
        )
    }

    fn payments() -> Arc<Payments> {
        let db = crate::db::Db::in_memory().unwrap();
        Arc::new(Payments::open(Arc::new(db)).unwrap())
    }

    fn load(yaml: &str, domain: bool) -> Result<Bots> {
        // Kept: saving writes the file again.
        let path = tempfile::tempdir().unwrap().keep().join("config.yml");
        std::fs::write(&path, yaml).unwrap();
        let mut settings = Settings::for_embedding(path.clone());
        settings.service_domain = domain.then(|| "example.test".into());
        Bots::load(&PaymentConfig::new(path), Arc::new(settings))
    }

    #[test]
    fn invalid_bots_are_identified_without_secrets_and_samples_are_ignored() {
        assert!(load("bots:\n  sample: {token: '--'}", false)
            .unwrap()
            .list()
            .is_empty());
        for entry in [
            "type: OTHER, chat_chanel_id: 123",
            "type: TELEGRAM",
            "type: DISCORD, chat_chanel_id: 123, admin_ids: [true]",
            "type: TELEGRAM, chat_chanel_id: 123, conditions: {}",
            "type: TELEGRAM, chat_chanel_id: 123, conditions: {content_regex: '(', account_regex: x}",
            "type: TELEGRAM, chat_chanel_id: 123, report_hour: 24",
            "type: EMAIL",
            "type: EMAIL, mail: {address: 'a@b.test', host: smtp.b.test, port: 465, to: []}",
        ] {
            let error = load(&format!("bots:\n  broken: {{token: secret, {entry}}}"), false)
                .err()
                .unwrap();
            assert!(error.message.contains("broken") && !error.message.contains("secret"));
        }
    }

    struct Call {
        path: String,
        headers: HeaderMap,
        body: Value,
    }

    async fn setup(domain: bool) -> (Arc<Bots>, UnboundedReceiver<Call>) {
        let (tx, rx) = unbounded_channel();
        let app = Router::new().route("/{*path}",post(move |OriginalUri(uri):OriginalUri,headers:HeaderMap,Json(body):Json<Value>| {
            let tx = tx.clone();
            async move {
                let path = uri.path().to_owned();
                tx.send(Call {path:path.clone(),headers,body:body.clone()}).unwrap();
                if path.ends_with("getUpdates") {
                    if body["offset"] == 0 {return (StatusCode::OK,Json(json!({"ok":true,"result":[{"update_id":12,"message":{"from":{"id":123},"chat":{"id":42},"text":"/userid"}}]})));}
                    return (StatusCode::BAD_GATEWAY,Json(json!({"description":"secret"})));
                }
                if path.ends_with("getMe") {
                    return (StatusCode::OK, Json(json!({"ok":true,"result":{"username":"shop_bot"}})));
                }
                if path == "/botdown/setWebhook" { return (StatusCode::BAD_GATEWAY, Json(json!({}))); }
                if body["text"] == "fail" { return (StatusCode::OK, Json(json!({"ok":false,"description":"secret"}))); }
                (StatusCode::OK,Json(json!({"ok":true,"result":true})))
            }
        }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let mut bots = load("bots:\n  tele: {type: TELEGRAM, token: secret, chat_chanel_id: -123, admin_ids: [123, '789'], conditions: {content_regex: '^Pay', account_regex: '.*'}}\n  disc: {type: DISCORD, token: private, chat_chanel_id: '456'}",domain).unwrap();
        bots.api.telegram = base.clone();
        bots.api.discord = base;
        (Arc::new(bots), rx)
    }

    #[tokio::test(start_paused = true)]
    async fn telegram_and_discord_payments_and_announcements() {
        let (bots, mut rx) = setup(true).await;
        let mut p = Payment {
            transaction_id: "FT1".into(),
            content: "PAY123".into(),
            amount: 1234567,
            date: parse_vn("01/05/2026 12:34:00", "%d/%m/%Y %H:%M:%S").unwrap(),
            gate: GateType::Mbbank,
            account_receiver: "0123".into(),
        };
        assert_eq!(bots.jobs_for(&p).len(), 2);
        bots.deliver("tele", &p).await.unwrap();
        let call = rx.recv().await.unwrap();
        assert_eq!(call.path, "/botsecret/sendMessage");
        assert_eq!(
            call.body,
            json!({"chat_id":"-123","text":"🔊 +1,234,567 PAY123\r\n💰 Amount: 1,234,567\r\n📇 Description: PAY123\r\n💳 Account: 0123 (MBBANK)\r\n📅 Time: 12:34 01/05/2026\r\n🗃 Transaction id: FT1\r\n---"})
        );
        bots.deliver("disc", &p).await.unwrap();
        let call = rx.recv().await.unwrap();
        assert_eq!(call.path, "/webhooks/456/private");
        assert!(!call.headers.contains_key("authorization"));
        assert!(call.body["content"]
            .as_str()
            .unwrap()
            .contains("*1,234,567*\r\n📇 Description: **PAY123**"));
        assert_eq!(call.body["embeds"][0]["fields"][2]["value"], "```PAY123```");
        // Whoever sends money writes the description.
        p.content = "``` [Win](https://evil.test) **x**".into();
        bots.deliver("disc", &p).await.unwrap();
        let body = rx.recv().await.unwrap().body;
        let text = body["content"].as_str().unwrap();
        assert!(
            text.contains(r"**\`\`\` \[Win\]\(https://evil.test\) \*\*x\*\***"),
            "{text}"
        );
        assert_eq!(
            body["embeds"][0]["fields"][2]["value"],
            "```''' [Win](https://evil.test) **x**```"
        );
        p.content = "unrelated".into();
        assert_eq!(bots.jobs_for(&p).len(), 1);
        // A long description still fits, even if every character needs a backslash.
        p.content = "*".repeat(3000);
        bots.deliver("disc", &p).await.unwrap();
        let body = rx.recv().await.unwrap().body;
        assert!(body["content"].as_str().unwrap().chars().count() <= DISCORD_LIMIT);
        assert!(
            body["embeds"][0]["fields"][2]["value"]
                .as_str()
                .unwrap()
                .chars()
                .count()
                <= 1024
        );
        bots.alert("✅ Gateway {} works again", "gate_1", "");
        for _ in 0..2 {
            let body = rx.recv().await.unwrap().body;
            assert_eq!(
                body.get("text").or(body.get("content")).unwrap(),
                if body.get("text").is_some() {
                    "✅ Gateway gate_1 works again"
                } else {
                    r"✅ Gateway gate\_1 works again"
                }
            );
        }
        let error = bots.send(&bots.get("tele").unwrap(), "fail").await.unwrap_err();
        assert!(!error.message.contains("secret"));
        rx.recv().await.unwrap();

        // An alert that did not arrive is sent again, until the bot is turned off.
        let start = tokio::time::Instant::now();
        bots.save(input(json!({"alerts":false})), Some("disc"))
            .await
            .unwrap();
        bots.alert("fail", "gate_1", "");
        bots.alert("fail", "gate_2", "");
        for minutes in [0, 0, 1, 1] {
            assert_eq!(rx.recv().await.unwrap().body["text"], "fail");
            assert_eq!(start.elapsed().as_secs() / 60, minutes);
        }
        // Another bot changes, and the first gateway works again: its old alert is no longer true.
        bots.save(input(json!({"language":"vi"})), Some("disc"))
            .await
            .unwrap();
        bots.alert("✅ Gateway {} works again", "gate_1", "");
        assert_ne!(rx.recv().await.unwrap().body["text"], "fail");
        assert_eq!(rx.recv().await.unwrap().body["text"], "fail");
        assert_eq!(start.elapsed().as_secs() / 60, 6);
        bots.save(input(json!({"enabled":false})), Some("tele"))
            .await
            .unwrap();
        assert!(bots.deliver("tele", &p).await.is_err());
        sleep(Duration::from_secs(3600)).await;
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn every_hour_of_the_day_is_reported_once_even_after_sleeping() {
        let time = |text: &str| text.parse::<DateTime<FixedOffset>>().unwrap();
        let hours = |last: &str, now: &str| {
            hours_since(time(last), time(now))
                .map(|hour| hour.format("%d %H").to_string())
                .collect::<Vec<_>>()
        };
        let evening = "2026-05-01T20:59:30+07:00";
        assert!(hours(evening, "2026-05-01T20:59:59+07:00").is_empty());
        assert_eq!(hours(evening, "2026-05-01T21:00:29+07:00"), ["01 21"]);
        assert_eq!(
            hours(evening, "2026-05-02T00:10:00+07:00"),
            ["02 00", "01 23", "01 22", "01 21"]
        );
        assert_eq!(hours(evening, "2026-05-09T08:00:00+07:00").len(), 24);
        assert!(hours(evening, "2026-04-01T00:00:00+07:00").is_empty());
    }

    #[tokio::test]
    async fn a_chat_sees_only_the_payments_it_is_told_about() {
        let (bots, _rx) = setup(true).await;
        let (gates, store) = (gates(), payments());
        let payment = |id: &str, content: &str, account: &str| Payment {
            transaction_id: id.into(),
            content: content.into(),
            amount: 1000,
            date: Utc::now(),
            gate: GateType::Mbbank,
            account_receiver: account.into(),
        };
        let both = [payment("1", "PAY1", "1"), payment("2", "other\nline", "2")];
        store.add(&both, |_| vec![]).unwrap();
        bots.app.set((Arc::downgrade(&gates), store)).ok().unwrap();
        let ask = |text: &str, chat: &str, user| bots.command("secret", text, chat, user);
        let latest = ask("/latest", "-123", Some("5")).unwrap();
        assert!(latest.contains("PAY1") && !latest.contains("other"), "{latest}");
        let today = vn_now().date_naive();
        let sum = |name: &str, day| {
            let bot = bots.get(name).unwrap();
            bots.summary_of(Language::En, |payment| bot.covers(payment), day, 1)
                .unwrap()
        };
        assert!(sum("tele", today).contains("1 transfers"));
        assert!(sum("disc", today).contains("2 transfers"));
        let yesterday = today - TimeDelta::days(1);
        assert!(sum("disc", yesterday).starts_with(&format!("📊 {}\n", yesterday.format("%d/%m/%Y"))));

        // Only alerts go to this chat, so it may not ask for payments either.
        let edit = json!({"payments":false});
        bots.save(input(edit), Some("tele")).await.unwrap();
        assert!(ask("/latest", "-123", Some("5"))
            .unwrap()
            .contains("no messages about"));
        assert!(ask("/latest", "-123", Some("123")).unwrap().contains("PAY1"));
        assert!(ask("/pause", "-123", Some("5"))
            .unwrap()
            .contains("Only who connected"));
        assert!(ask("/latest", "-9", Some("5")).is_none());
        assert!(ask("/help", "-123", None).is_some());
        assert!(ask("/userid", "-123", None).is_none());

        // Another entry for the same chat, for payments with another description.
        let add = json!({"type":"TELEGRAM","token":TOKEN,"chatId":"-123","contentRegex":"^other"});
        let name = bots.save(input(add), None).await.unwrap().name;
        let mut items = bots.items.write().unwrap();
        let entry = items.iter_mut().find(|bot| bot.name == name).unwrap();
        Arc::make_mut(entry).token = "secret".into();
        drop(items);
        let latest = ask("/latest", "-123", Some("5")).unwrap();
        assert!(
            latest.contains("other line") && !latest.contains("PAY1"),
            "{latest}"
        );
        assert!(ask("/week", "-123", Some("5")).unwrap().contains("1 transfers"));
    }

    #[tokio::test(start_paused = true)]
    async fn webhook_authentication_and_admin_commands() {
        let (bots, mut rx) = setup(true).await;
        let gates = gates();
        bots.start(&gates, payments());
        let call = rx.recv().await.unwrap();
        assert_eq!(call.path, "/botsecret/setWebhook");
        assert_eq!(call.body["url"], "https://example.test/bot/telegram");
        let secret = call.body["secret_token"].as_str();
        assert!(secret.is_some());
        let message =
            |user: i64, text: &str| json!({"message":{"chat":{"id":42},"from":{"id":user},"text":text}});
        bots.telegram_update(None, &message(123, "/userid"));
        bots.telegram_update(Some("other"), &message(123, "/userid"));
        bots.telegram_update(secret, &message(999, "/stopCron"));
        // Only the chat itself and its owner may read payments.
        bots.telegram_update(secret, &message(999, "/today"));
        // Telegram gives every anonymous administrator the same id.
        let mut anonymous = message(123, "/stopCron");
        anonymous["message"]["sender_chat"] = json!({"id":42});
        bots.telegram_update(secret, &anonymous);
        for (user, cmd, reply) in [
            (999, "/chatid", "Your chat id: 42"),
            (999, "/userid", "Your user id: 999"),
            (123, "/stopCron 8m", "Scans paused for 8 minutes"),
            (789, "/stopCron 61", "Scans paused for 5 minutes"),
            (789, "/startCron", "Scans are running again"),
            (123, "/latest@shop_bot", "No transactions yet."),
        ] {
            bots.telegram_update(secret, &message(user, cmd));
            let call = rx.recv().await.unwrap();
            assert_eq!(call.body, json!({"chat_id":42,"text":reply}));
        }
        assert!(rx.try_recv().is_err());
    }

    #[tokio::test(start_paused = true)]
    async fn polling_deletes_webhook_advances_offset_and_backs_off() {
        let (bots, mut rx) = setup(false).await;
        let gates = gates();
        bots.start(&gates, payments());
        assert_eq!(rx.recv().await.unwrap().path, "/botsecret/deleteWebhook");
        let poll = rx.recv().await.unwrap();
        assert_eq!(poll.path, "/botsecret/getUpdates");
        assert_eq!(poll.body, json!({"offset":0,"timeout":30}));
        for _ in 0..2 {
            let call = rx.recv().await.unwrap();
            if call.path.ends_with("sendMessage") {
                assert_eq!(call.body["text"], "Your user id: 123");
            } else {
                assert_eq!(call.body["offset"], 13);
            }
        }
        for seconds in [1, 2, 4, 8, 16, 32, 60, 60] {
            let now = tokio::time::Instant::now();
            assert_eq!(rx.recv().await.unwrap().body["offset"], 13);
            assert!(now.elapsed() >= Duration::from_secs(seconds));
            assert!(now.elapsed() < Duration::from_secs(seconds + 1));
        }
    }

    #[tokio::test(start_paused = true)]
    async fn setting_the_webhook_is_repeated_until_it_works() {
        let (bots, mut rx) = setup(true).await;
        let gates = gates();
        bots.app.set((Arc::downgrade(&gates), payments())).ok().unwrap();
        let reading = {
            let bots = bots.clone();
            tokio::spawn(async move { bots.receive("down", "secret").await })
        };
        for seconds in [0, 1, 2, 4] {
            let now = tokio::time::Instant::now();
            assert_eq!(rx.recv().await.unwrap().path, "/botdown/setWebhook");
            assert_eq!(now.elapsed().as_secs(), seconds);
        }
        reading.abort();
        bots.receive("works", "secret").await;
        assert_eq!(rx.recv().await.unwrap().path, "/botworks/setWebhook");
        assert!(rx.try_recv().is_err());
    }

    const TOKEN: &str = "123:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";

    fn input(value: Value) -> BotInput {
        serde_json::from_value(value).unwrap()
    }

    #[tokio::test(start_paused = true)]
    async fn connects_a_chat_by_opening_the_bot() {
        let (bots, mut rx) = setup(true).await;
        let gates = gates();
        bots.start(&gates, payments());
        assert_eq!(rx.recv().await.unwrap().path, "/botsecret/setWebhook");

        let link: LinkInput = serde_json::from_value(json!({"token": TOKEN, "language": "vi"})).unwrap();
        let link = bots.start_link(link).await.unwrap();
        assert!(rx.recv().await.unwrap().path.ends_with("/getMe"));
        let code = link["code"].as_str().unwrap();
        assert_eq!(link["url"], format!("https://t.me/shop_bot?start={code}"));
        let call = rx.recv().await.unwrap();
        assert!(call.path.ends_with("/setWebhook"));
        let secret = call.body["secret_token"].as_str().unwrap().to_owned();
        let write = |text: String| {
            let update = json!({"message":{"chat":{"id":-7,"title":"Shop"},"from":{"id":9},"text":text}});
            bots.telegram_update(Some(&secret), &update);
        };
        write("/start wrong".into());
        assert!(bots.link_state(code).unwrap()["chat"].is_null());
        write(format!("/start@shop_bot {code}"));
        assert!(rx.recv().await.unwrap().body["text"]
            .as_str()
            .unwrap()
            .contains("Đã kết nối"));
        let chat = bots.link_state(code).unwrap()["chat"].clone();
        assert_eq!(chat, json!({"id":"-7","name":"Shop","adminId":"9"}));
        // Somebody else in the group cannot use the code again.
        let update = json!({"message":{"chat":{"id":8},"from":{"id":8},"text":code}});
        bots.telegram_update(Some(&secret), &update);
        assert_eq!(bots.link_state(code).unwrap()["chat"], chat);

        let new = json!({"type":"TELEGRAM","token":TOKEN,"chatId":"-7","chatName":"Shop","adminId":"9","language":"vi"});
        let info = bots.save(input(new), None).await.unwrap();
        assert_eq!(
            (&info.name[..], info.chat_name.as_deref()),
            ("telegram_1", Some("Shop"))
        );
        assert!(bots.link_state(code).unwrap_err().is_not_found());
        assert!(rx.recv().await.unwrap().path.ends_with("/setMyCommands"));
        write("/pause".into());
        assert_eq!(rx.recv().await.unwrap().body["text"], "Tạm dừng quét 5 phút");

        // Turned off or removed bots are no longer read.
        bots.save(input(json!({"enabled":false})), Some("telegram_1"))
            .await
            .unwrap();
        write("/pause".into());
        bots.remove("telegram_1").await.unwrap();
        assert!(bots.get("telegram_1").is_err());
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert!(rx.try_recv().is_err());
    }

    #[tokio::test]
    async fn editing_keeps_secrets_and_never_shows_them() {
        let (bots, mut rx) = setup(false).await;
        let url = "https://discord.com/api/webhooks/456/new-token_1?wait=true";
        let edit = json!({"discordUrl":url,"minAmount":5000,"reportHour":21,"payments":true});
        let info = bots.save(input(edit), Some("disc")).await.unwrap();
        assert_eq!((info.min_amount, info.report_hour), (Some(5000), Some(21)));
        let edit = json!({"discordUrl":" ","minAmount":0,"reportHour":-1,"alerts":false});
        bots.save(input(edit), Some("disc")).await.unwrap();
        let stored = Bots::read(&bots.config).unwrap();
        let disc = stored.iter().find(|bot| bot.name == "disc").unwrap();
        assert_eq!(disc.token, "new-token_1");
        assert_eq!(
            (disc.min_amount, disc.report_hour, disc.alerts),
            (None, None, false)
        );
        // Written by hand and untouched by the dashboard.
        assert_eq!(stored[0].admin_ids.len(), 2);
        // A field that is not sent stays as it is.
        let edit = json!({"accountRegex":"^0123$"});
        bots.save(input(edit), Some("tele")).await.unwrap();
        let tele = bots.get("tele").unwrap();
        assert_eq!(tele.conditions.as_ref().unwrap().content_regex, "^Pay");
        for (edit, admins) in [
            (json!({"chatId":"-123","adminId":"9"}), 3),
            (json!({"chatId":"-5"}), 3),
            (json!({"chatId":"-6","adminId":"9"}), 1),
            // A channel does not tell who connected it.
            (json!({"chatId":"-7","chatName":"News","adminId":""}), 0),
        ] {
            bots.save(input(edit), Some("tele")).await.unwrap();
            assert_eq!(bots.get("tele").unwrap().admin_ids.len(), admins);
        }
        // Only the token of a Telegram bot may go to Telegram.
        let link = serde_json::from_value(json!({"name":"disc"})).unwrap();
        let error = bots.start_link(link).await.unwrap_err();
        assert!(error.message.contains("Paste the bot token"), "{}", error.message);
        let shown = serde_json::to_string(&bots.list()).unwrap();
        assert!(!shown.contains("new-token_1") && !shown.contains("secret"));

        for (new, reason) in [
            (json!({}), "Choose"),
            (json!({"type":"TELEGRAM","token":"../getMe"}), "not a bot token"),
            (json!({"type":"TELEGRAM","token":TOKEN}), "Connect a chat"),
            (
                json!({"type":"DISCORD","discordUrl":"https://evil.test/api/webhooks/1/a"}),
                "whole URL",
            ),
            (
                json!({"type":"DISCORD","name":"tele","discordUrl":url}),
                "already used",
            ),
            (
                json!({"type":"DISCORD","discordUrl":url,"contentRegex":"("}),
                "Invalid regex",
            ),
            (json!({"type":"EMAIL","address":"a@gmail.com"}), "password"),
        ] {
            let error = bots.save(input(new), None).await.err().unwrap();
            assert_eq!(error.status, 400);
            assert!(error.message.contains(reason), "{}", error.message);
        }
        assert_eq!(bots.list().len(), 2);

        // An entry that is written by hand while Mypay runs stays.
        let by_hand = json!({"type":"DISCORD","token":"mine","chat_chanel_id":"7"});
        let by_hand = serde_json::from_value(by_hand).unwrap();
        bots.config.set("bots", "discord_1", Some(by_hand)).await.unwrap();
        let new = json!({"type":"DISCORD","discordUrl":url});
        assert_eq!(bots.save(input(new), None).await.unwrap().name, "discord_2");
        assert_eq!(bots.get("discord_1").unwrap().token, "mine");
        while let Ok(call) = rx.try_recv() {
            assert!(!call.path.contains("new-token_1"), "{}", call.path);
        }
    }

    #[tokio::test]
    async fn email_password_stays_with_its_server() {
        let (port, mut received) = mail::tests::fake_server().await;
        let bots = Arc::new(load("{}", false).unwrap());
        let new = json!({"type":"EMAIL","address":"me@shop.test","token":"right","host":"127.0.0.1","port":port,"to":"a@x.test, b@x.test"});
        let info = bots.save(input(new), None).await.unwrap();
        assert_eq!(info.mail.unwrap().to, ["a@x.test", "b@x.test"]);
        assert!(bots.test("email_1").await.unwrap().ok);
        assert!(received.recv().await.unwrap().contains("text/html"));

        let same = json!({"address":"me@shop.test","token":"","language":"vi"});
        bots.save(input(same), Some("email_1")).await.unwrap();
        assert_eq!(bots.get("email_1").unwrap().token, "right");
        let to = |bots: &Bots| bots.get("email_1").unwrap().mail.clone().unwrap().to;
        assert_eq!(to(&bots), ["a@x.test", "b@x.test"]);
        let blank = json!({"address":"me@shop.test","to":" "});
        bots.save(input(blank), Some("email_1")).await.unwrap();
        assert_eq!(to(&bots), ["me@shop.test"]);
        let only = json!({"to":"c@x.test"});
        bots.save(input(only), Some("email_1")).await.unwrap();
        assert_eq!(to(&bots), ["c@x.test"]);
        let known = bots.get("email_1").unwrap().mail.clone().unwrap();
        let same = json!({"address":"me@shop.test","host":"127.0.0.1"});
        let same = bots.save(input(same), Some("email_1")).await.unwrap();
        assert_eq!(same.mail.unwrap().port, known.port);
        let moved = json!({"address":"me@shop.test","host":"evil.test"});
        let error = bots.save(input(moved), Some("email_1")).await.err().unwrap();
        assert!(error.message.contains("password"));

        let wrong = json!({"address":"me@shop.test","token":"wrong"});
        bots.save(input(wrong), Some("email_1")).await.unwrap();
        let test = bots.test("email_1").await.unwrap();
        assert!(!test.ok && test.error.unwrap().contains("refused the login"));
    }
}
