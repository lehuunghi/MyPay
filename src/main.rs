use anyhow::{bail, Context};
use mypay::{
    app::App, db::Db, embed, payment_config::PaymentConfig, payments::Payments, secrets::KeyPlace, settings,
    settings::Settings, types::Payment, web,
};
use std::process::ExitCode;
use std::sync::Arc;
use tracing_subscriber::{filter::filter_fn, layer::SubscriberExt, util::SubscriberInitExt, EnvFilter};

mod service;

const HELP: &str = "Mypay - confirms VietQR transfers to your own bank account

  mypay                  run the server (settings are in config/)
  mypay install          keep it running: start with the computer and after a crash
  mypay uninstall        stop it and undo install, the data stays
  mypay import-payments  load the old version's JSON transactions from stdin,
                         so webhooks do not report them twice
  mypay decrypt-config   write the passwords in config.yml as plain text again,
                         to move to another computer or an earlier version
  mypay reset-admin-password --confirm   offline: restore ADMIN_PASSWORD and invalidate dashboard sessions
  mypay backup-now NEW_FILE   create an extra snapshot of the active SQLite database
  mypay backup-check FILE     check a SQLite snapshot without changing it
  mypay restore-backup SOURCE NEW_FILE   validate and restore to a new file
  mypay healthcheck      exit 0 if the server is running
  mypay embed            used by the npm package";

fn main() -> ExitCode {
    let command = std::env::args().nth(1);
    let result = match command.as_deref() {
        None => {
            log_to(std::io::stderr, true);
            serve(false)
        }
        Some("install") => install(),
        Some("uninstall") => service::uninstall(),
        Some("background") => background(),
        Some("import-payments") => import_payments(),
        Some("decrypt-config") => decrypt_config(),
        Some("reset-admin-password") if std::env::args().skip(2).eq(["--confirm"]) => reset_admin_password(),
        Some("backup-now") => backup_now(),
        Some("backup-check" | "restore-backup") => {
            let files = std::env::args_os()
                .skip(2)
                .map(std::path::PathBuf::from)
                .collect::<Vec<_>>();
            match (command.as_deref(),files.as_slice()){
                (Some("backup-check"),[source])=>mypay::backup::verify(source).map(|_|println!("Snapshot verified")),
                (Some("restore-backup"),[source,dest])=>mypay::backup::restore(source,dest).map(|_|println!("Restored to {}. Check pending deliveries and reissue merchant login codes before resuming.",dest.display())),
                _=>Err(anyhow::anyhow!("{HELP}")),
            }
        }
        Some("healthcheck") => healthcheck(),
        Some("embed") => {
            log_to(std::io::stderr, true);
            block_on(embed::run())
        }
        Some("--version" | "-V") => {
            println!("mypay {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        Some("--help" | "-h") => {
            println!("{HELP}");
            Ok(())
        }
        Some(other) => Err(anyhow::anyhow!("Unknown command \"{other}\"\n\n{HELP}")),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            let what = match command.as_deref() {
                Some("install") => "Mypay could not be installed",
                Some("uninstall") => "Mypay could not be turned off",
                Some("backup-check" | "restore-backup" | "backup-now") => "Snapshot operation failed",
                Some("decrypt-config") => "config.yml stays as it is",
                _ => "Mypay could not start",
            };
            eprintln!("\n{what}: {error:#}");
            ExitCode::FAILURE
        }
    }
}

/// vars() would panic on any variable that is not valid Unicode.
fn env_vars() -> std::collections::HashMap<String, String> {
    std::env::vars_os()
        .filter_map(|(key, value)| Some((key.into_string().ok()?, value.into_string().ok()?)))
        .collect()
}

fn load_settings() -> anyhow::Result<Settings> {
    let mut vars = env_vars();
    settings::prepare_env(&std::env::current_dir()?, &mut vars)?;
    let mut settings = Settings::from_vars(&vars)
        .context("Check the .env file (sample: .env.example) and config/mypay.env, then try again")?;
    settings.config_key = KeyPlace::find(&vars, &settings.config_path);
    Ok(settings)
}

/// Mypay types the bank passwords into Chrome, so no RUST_LOG may log what it sends there.
fn may_log(event: &tracing::Metadata) -> bool {
    !event.target().starts_with("chromiumoxide") && !event.target().starts_with("tungstenite")
}

fn logger<W>(filter: EnvFilter, writer: W, colors: bool) -> impl tracing::Subscriber + Send + Sync
where
    W: for<'a> tracing_subscriber::fmt::MakeWriter<'a> + Send + Sync + 'static,
{
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(writer)
        .with_ansi(colors)
        .finish()
        .with(filter_fn(may_log))
}

fn log_to<W>(writer: W, colors: bool)
where
    W: for<'a> tracing_subscriber::fmt::MakeWriter<'a> + Send + Sync + 'static,
{
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| "info,tract=warn".into());
    logger(filter, writer, colors).init();
}

fn block_on(future: impl std::future::Future<Output = anyhow::Result<()>>) -> anyhow::Result<()> {
    let runtime = tokio::runtime::Runtime::new()?;
    let result = runtime.block_on(future);
    // A blocking read of stdin would otherwise keep the process alive.
    runtime.shutdown_timeout(std::time::Duration::from_secs(5));
    result
}

fn serve(in_background: bool) -> anyhow::Result<()> {
    let settings = load_settings()?;
    if in_background && settings.keep_awake {
        service::keep_awake();
    }
    block_on(async {
        let port = settings.port;
        let listener = tokio::net::TcpListener::bind(settings.address())
            .await
            .with_context(|| format!("Could not open port {port}, another program may be using it"))?;
        let app = App::start(settings)?;
        // Only after a good start: an update that fails leaves a file the old version can read.
        if let Err(error) = app.config.protect().await {
            tracing::warn!("The passwords in config.yml are not encrypted. {error}");
        }
        if app.gates.is_simulator_on() {
            tracing::warn!(
                "The simulator is on: anyone who can open the dashboard can create fake transactions. Turn it off before selling for real."
            );
        }
        if app.settings.admin_auth_disabled {
            tracing::warn!(
                "The dashboard has no login (ADMIN_AUTH_DISABLED=true): anyone who can open it controls your banks. Never let other people reach it."
            );
        }
        let access = &app.settings;
        if access.cf_access_team_domain.is_some() != access.cf_access_aud.is_some() {
            tracing::warn!("Cloudflare Access is off: it needs both CF_ACCESS_TEAM_DOMAIN and CF_ACCESS_AUD");
        }
        tracing::info!("Mypay is running: http://localhost:{port}");
        axum::serve(listener, web::router(app.clone()))
            .with_graceful_shutdown(async move {
                stop_signal().await;
                app.gates.close();
                app.devices.close(&app.devices.state().id);
            })
            .await?;
        Ok(())
    })
}

async fn stop_signal() {
    #[cfg(unix)]
    let terminate = async {
        use tokio::signal::unix::{signal, SignalKind};
        match signal(SignalKind::terminate()) {
            Ok(mut signal) => drop(signal.recv().await),
            Err(_) => std::future::pending().await,
        }
    };
    // Closing the terminal window.
    #[cfg(windows)]
    let terminate = async {
        match tokio::signal::windows::ctrl_close() {
            Ok(mut signal) => drop(signal.recv().await),
            Err(_) => std::future::pending().await,
        }
    };
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        () = terminate => {}
    }
}

fn import_payments() -> anyhow::Result<()> {
    let settings = load_settings()?;
    let text = std::io::read_to_string(std::io::stdin().lock())?;
    // redis-cli prints an empty line for a missing key; no output at all means it failed.
    let rows: Vec<serde_json::Value> = match text.trim_start_matches('\u{feff}').trim() {
        "" if !text.is_empty() => vec![],
        "" => bail!("received no data, the export from Redis failed"),
        json => serde_json::from_str(json)
            .context("stdin must be the JSON list of transactions from the payments key in Redis")?,
    };
    let total = rows.len();
    let payments: Vec<Payment> = rows
        .into_iter()
        .filter_map(|row| serde_json::from_value(row).ok())
        .collect();
    if payments.is_empty() && total > 0 {
        bail!("none of the {total} rows could be read");
    }
    if payments.len() < total {
        eprintln!("Skipped {} incomplete transactions", total - payments.len());
    }
    let path = settings.database_path();
    let is_new = !path.exists();
    let result = Db::open(&path)
        .and_then(|db| Payments::open(Arc::new(db)))
        .and_then(|store| store.add(&payments, |_| vec![]));
    if is_new && result.is_err() {
        // The installers import only while this file is missing, so let them try again.
        let _ = std::fs::remove_file(&path);
    }
    let added = result?.len();
    println!(
        "Imported {added} transactions, skipped {} already stored",
        payments.len() - added
    );
    Ok(())
}

fn decrypt_config() -> anyhow::Result<()> {
    let settings = load_settings()?;
    let config = PaymentConfig::new(&settings.config_path).with_key(settings.config_key);
    block_on(async move { Ok(config.unprotect().await?) })?;
    println!("The passwords in config.yml are plain text now. The next start of Mypay encrypts them again.");
    Ok(())
}

fn reset_admin_password() -> anyhow::Result<()> {
    let mut vars = env_vars();
    let source = settings::read_env(&std::env::current_dir()?, &mut vars)?.with_file_name("mypay.db");
    let mut conn =
        rusqlite::Connection::open_with_flags(source, rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    let tx = conn.transaction()?;
    tx.execute("DELETE FROM dashboard_password", [])?;
    tx.execute(
        "INSERT OR REPLACE INTO recovery(singleton,generation) VALUES(1,?)",
        [settings::random_hex(24)],
    )?;
    tx.commit()?;
    println!("Dashboard password reset. Restart Mypay and use ADMIN_PASSWORD.");
    Ok(())
}

fn backup_now() -> anyhow::Result<()> {
    let mut files = std::env::args_os().skip(2);
    let Some(dest) = files.next() else { bail!("{HELP}") };
    if files.next().is_some() {
        bail!("{HELP}")
    }
    let mut vars = env_vars();
    let source = settings::read_env(&std::env::current_dir()?, &mut vars)?.with_file_name("mypay.db");
    let dest = std::path::PathBuf::from(dest);
    mypay::backup::create(&source, &dest)?;
    println!("Snapshot verified: {}", dest.display());
    Ok(())
}

/// For Docker, whose image has no curl. It runs this as root, so it must not create files:
/// Mypay itself is a normal user there and could not read them.
fn healthcheck() -> anyhow::Result<()> {
    let mut vars = env_vars();
    settings::read_env(&std::env::current_dir()?, &mut vars)?;
    service::ready(settings::address(&vars)?)
}

fn install() -> anyhow::Result<()> {
    service::install(|| {
        // Only from the files: the installed program does not see the variables of this terminal.
        let mut vars = std::collections::HashMap::new();
        settings::prepare_env(&std::env::current_dir()?, &mut vars)?;
        Ok(Settings::from_vars(&vars)?.address())
    })
}

/// Started by the system, see service.rs. Nobody sees the terminal, so errors go to the log.
fn background() -> anyhow::Result<()> {
    log_to(std::sync::Mutex::new(service::enter()?), false);
    let result = serve(true);
    if let Err(error) = &result {
        tracing::error!("Mypay could not start: {error:#}");
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn never_logs_what_chrome_is_told() {
        let file = tempfile::NamedTempFile::new().unwrap();
        let writer = std::sync::Mutex::new(file.reopen().unwrap());
        tracing::subscriber::with_default(
            logger("trace,chromiumoxide::conn=trace".into(), writer, false),
            || {
                tracing::error!(target: "chromiumoxide::conn", "secret");
                tracing::trace!(target: "tungstenite::protocol", "secret");
                tracing::trace!("shown");
            },
        );
        let log = std::fs::read_to_string(file.path()).unwrap();
        assert!(log.contains("shown") && !log.contains("secret"), "{log}");
    }
}
