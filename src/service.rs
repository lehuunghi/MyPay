//! `mypay install`: starts Mypay with the computer and again if it stops, through
//! systemd, launchd or the Task Scheduler. No administrator rights needed.
use anyhow::{bail, ensure, Context, Result};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddrV4, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

const PROGRAM: &str = if cfg!(windows) { "mypay.exe" } else { "mypay" };
const LOG: &str = "mypay.log";
/// A log larger than this is set aside at the next start.
const LOG_LIMIT: u64 = 10 * 1024 * 1024;

/// `prepare` creates the settings in the current folder and returns the address of the server.
pub fn install(prepare: impl FnOnce() -> Result<SocketAddrV4>) -> Result<()> {
    os::check()?;
    let folder = folder()?;
    #[cfg(target_os = "linux")]
    os::check_owner(&folder)?;
    let program = folder.join(PROGRAM);
    if let Some(other) = os::installed().filter(|other| other.exists() && !is_same(other, &program)) {
        // Only one can start with this computer, and that one may have the banks.
        bail!(
            "Mypay is already installed in {}. To update it, set MYPAY_DIR to that folder. To have it in {} instead, turn it off first: \"{}\" uninstall",
            other.parent().unwrap_or(&other).display(),
            folder.display(),
            other.display()
        );
    }
    fs::create_dir_all(&folder)?;
    std::env::set_current_dir(&folder)?;
    let address = prepare()?;

    if answers(address).is_ok() {
        // This version works, so nobody needs the one before it any more.
        let _ = fs::remove_file(program.with_extension("old"));
    }
    let staged = stage(&std::env::current_exe()?, &program)?;
    let port = address.port();
    let stopped = os::stop(&folder).and_then(|()| {
        retry(10, || Ok(TcpListener::bind(address).map(drop)?)).with_context(|| {
            format!(
                "Port {port} is used by another program. Close it, or add the line PORT={} to {}, then try again",
                port.checked_add(1).unwrap_or(3001),
                folder.join(".env").display()
            )
        })
    });
    if let Err(error) = stopped {
        let _ = fs::remove_file(program.with_extension("new"));
        if program.exists() {
            // The installed version comes back, by itself once the port is free.
            let _ = os::start(&program);
        }
        return Err(error);
    }

    let start = || {
        os::start(&program)?;
        if retry(30, || answers(address)).is_err() {
            let log = fs::read_to_string(LOG).unwrap_or_default();
            let lines: Vec<_> = log.lines().collect();
            let end = lines[lines.len().saturating_sub(10)..].join("\n");
            bail!(
                "The server does not answer. End of {}:\n{end}",
                folder.join(LOG).display()
            );
        }
        Ok(())
    };
    replace(&program, staged, start, || os::stop(&folder))?;
    let awake = if cfg!(any(windows, target_os = "macos")) {
        ". It will not go to sleep by itself, but closing a laptop still does it"
    } else {
        " and not asleep"
    };
    println!(
        "Mypay is running: http://localhost:{port}
It starts with this computer and again if it stops.
Transfers are only seen while this computer is on{awake}.

  Data and password  {}
  Log                {}
  Turn it off        \"{}\" uninstall",
        folder.join("config").display(),
        folder.join(LOG).display(),
        program.display()
    );
    Ok(())
}

/// Stops Mypay and no longer starts it with the computer. The data stays.
pub fn uninstall() -> Result<()> {
    os::check()?;
    let installed = os::installed().and_then(|program| Some(program.parent()?.to_path_buf()));
    let folder = installed.map_or_else(folder, Ok)?;
    os::remove(&folder)?;
    println!(
        "Mypay is off and no longer starts with this computer. Your data is still in {}",
        folder.display()
    );
    Ok(())
}

/// What the system starts: works in the folder of the program and returns the log file.
pub fn enter() -> Result<File> {
    let program = std::env::current_exe()?;
    std::env::set_current_dir(program.parent().context("no folder")?)?;
    if fs::metadata(LOG).is_ok_and(|log| log.len() > LOG_LIMIT) {
        let _ = fs::rename(LOG, "mypay.old.log");
    }
    #[cfg(windows)]
    {
        // Open until this process ends, so nobody can delete the file before.
        let mut file =
            std::os::windows::fs::OpenOptionsExt::share_mode(&mut File::options(), FILE_SHARE_READ)
                .create(true)
                .write(true)
                .truncate(true)
                .open(PID)?;
        write!(file, "{}", std::process::id())?;
        std::mem::forget(file);
    }
    let mut options = File::options();
    options.create(true).append(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    Ok(options.open(LOG)?)
}
#[cfg(windows)]
const PID: &str = "mypay.pid";
#[cfg(windows)]
const FILE_SHARE_READ: u32 = 1;

/// Keeps this computer from going to sleep by itself while Mypay runs. The screen still turns off.
pub fn keep_awake() {
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        extern "system" {
            fn SetThreadExecutionState(flags: u32) -> u32;
        }
        const ES_CONTINUOUS: u32 = 0x8000_0000;
        const ES_SYSTEM_REQUIRED: u32 = 1;
        // Lasts as long as the calling thread, so call it from the main one.
        // SAFETY: takes a number and returns a number.
        if unsafe { SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED) } == 0 {
            tracing::warn!("Windows may put this computer to sleep, and Mypay with it");
        }
    }
    // Ends together with this process.
    #[cfg(target_os = "macos")]
    if let Err(error) = Command::new("/usr/bin/caffeinate")
        .args(["-i", "-w", &std::process::id().to_string()])
        .spawn()
    {
        tracing::warn!("This Mac may go to sleep, and Mypay with it: {error}");
    }
    // Linux servers do not sleep, and a service may not stop a desktop from doing so.
}

/// Whether Mypay answers on this address.
pub fn answers(address: SocketAddrV4) -> Result<()> {
    probe(address, false)
}

pub fn ready(address: SocketAddrV4) -> Result<()> {
    probe(address, true)
}

fn probe(address: SocketAddrV4, check_db: bool) -> Result<()> {
    let ip = match *address.ip() {
        Ipv4Addr::UNSPECIFIED => Ipv4Addr::LOCALHOST,
        ip => ip,
    };
    let mut stream = TcpStream::connect((ip, address.port()))?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    let path = if check_db { "/readyz" } else { "/login" };
    write!(stream, "GET {path} HTTP/1.0\r\nHost: localhost\r\n\r\n")?;
    let mut status = [0; 12];
    stream.read_exact(&mut status)?;
    // /login answers 200, or redirects to / when Cloudflare Access is used.
    ensure!(
        &status[9..12] == b"200" || (!check_db && &status[9..10] == b"3"),
        "The server gave a wrong answer"
    );
    Ok(())
}

/// MYPAY_DIR, a folder that already has settings, or the one the install scripts use.
fn folder() -> Result<PathBuf> {
    if let Some(folder) = std::env::var_os("MYPAY_DIR").filter(|folder| !folder.is_empty()) {
        return Ok(std::path::absolute(folder)?);
    }
    let program = std::env::current_exe()?;
    let candidates = [
        program.parent().map(Path::to_path_buf),
        std::env::current_dir().ok(),
    ];
    let has_settings = |folder: &PathBuf| {
        folder.join("config/config.yml").exists()
            // The settings are somewhere else.
            || fs::read_to_string(folder.join(".env"))
                .is_ok_and(|env| env.contains("PAYMENT_CONFIG_PATH"))
    };
    if let Some(folder) = candidates.into_iter().flatten().find(has_settings) {
        return Ok(folder);
    }
    let home = std::env::home_dir().context("Could not find your home folder, set MYPAY_DIR")?;
    Ok(home.join("mypay"))
}

fn is_same(a: &Path, b: &Path) -> bool {
    matches!((fs::canonicalize(a), fs::canonicalize(b)), (Ok(a), Ok(b)) if a == b)
}

/// Puts the `new` program next to the installed one, and a copy of that one too, while it still
/// runs. Nothing to do when the new one is the installed one.
fn stage(new: &Path, program: &Path) -> Result<bool> {
    if is_same(new, program) {
        return Ok(false);
    }
    let old = program.with_extension("old");
    // One that is still there comes from an update that a power cut ended: that version worked.
    if program.exists() && !old.exists() {
        copy(program, &old)?;
    }
    copy(new, &program.with_extension("new"))?;
    Ok(true)
}

/// Starts the program that `stage` prepared. An update that does not start gives way to the
/// version before it.
fn replace(
    program: &Path,
    staged: bool,
    start: impl Fn() -> Result<()>,
    stop: impl Fn() -> Result<()>,
) -> Result<()> {
    let (new, old) = (program.with_extension("new"), program.with_extension("old"));
    let is_update = staged && program.exists();
    let moved = if staged { move_to(&new, program) } else { Ok(()) };
    let updated = moved.and_then(|()| start());
    if is_update {
        if let Err(error) = updated {
            // Not to stderr: there PowerShell may take it for the end of the installation.
            println!("{error:#}\n\nThe update failed. Going back to the version from before...");
            // Goes on after an error here: whatever program is there, it has to run.
            let restored = stop().and_then(|()| move_to(&old, program));
            let _ = fs::remove_file(new);
            start().context("The version from before does not start either")?;
            restored?;
            bail!("Mypay was not updated. The version from before runs again");
        }
        let _ = fs::remove_file(old);
    }
    updated
}

/// Copies through a rename, so a power cut or a full disk never leaves half a program.
fn copy(from: &Path, to: &Path) -> Result<()> {
    let new = to.with_extension("new");
    let copied = (|| {
        let _ = fs::remove_file(&new);
        let (mut from, mut file) = (File::open(from)?, File::create(&new)?);
        std::io::copy(&mut from, &mut file)?;
        #[cfg(unix)]
        file.set_permissions(from.metadata()?.permissions())?;
        // To the disk, or a power cut could leave an empty program.
        file.sync_all()?;
        fs::rename(&new, to)
    })();
    if copied.is_err() {
        let _ = fs::remove_file(&new);
    }
    copied.with_context(|| format!("Could not write {}", to.display()))
}

fn move_to(from: &Path, to: &Path) -> Result<()> {
    // Windows keeps the old program locked for a moment after it stops.
    retry(15, || Ok(fs::rename(from, to)?)).with_context(|| format!("Could not replace {}", to.display()))
}

fn retry(seconds: u32, mut attempt: impl FnMut() -> Result<()>) -> Result<()> {
    for _ in 1..seconds {
        if attempt().is_ok() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_secs(1));
    }
    attempt()
}

fn run(program: &str, args: &[&str]) -> Result<String> {
    let output = Command::new(program)
        .args(args)
        .output()
        .with_context(|| format!("Could not run {program}"))?;
    if !output.status.success() {
        bail!(
            "{program} {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

/// The program in a text of `unit()`, `plist()` or `task()`.
fn program_between(text: &str, before: &str, after: &str) -> Option<String> {
    let (_, program) = text.split_once(before)?;
    Some(program.split_once(after)?.0.to_owned())
}

#[cfg(any(windows, target_os = "macos", test))]
fn not_xml(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

#[cfg(any(windows, target_os = "macos", test))]
fn xml(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn text(path: &Path) -> Result<&str> {
    path.to_str()
        .context("The folder name has characters that are not valid Unicode")
}

/// systemd does not expand $ in the path of the program.
#[cfg(any(target_os = "linux", test))]
fn unit(program: &str, wanted_by: &str) -> String {
    let program = program
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('%', "%%");
    format!(
        "[Unit]
Description=Mypay

[Service]
ExecStart=\"{program}\" background
Restart=always
RestartSec=10

[Install]
WantedBy={wanted_by}
"
    )
}

#[cfg(any(target_os = "linux", test))]
fn program_in_unit(unit: &str) -> Option<PathBuf> {
    let program = program_between(unit, "ExecStart=\"", "\" background\n")?;
    let program = program.replace("%%", "%").replace("\\\"", "\"");
    Some(program.replace("\\\\", "\\").into())
}

#[cfg(target_os = "linux")]
mod os {
    use super::*;

    fn is_root() -> Result<bool> {
        Ok(run("id", &["-u"])? == "0")
    }

    fn systemctl(args: &[&str]) -> Result<String> {
        if is_root()? {
            return run("systemctl", args);
        }
        run("systemctl", &[&["--user"], args].concat())
    }

    fn unit_path() -> Result<PathBuf> {
        if is_root()? {
            return Ok("/etc/systemd/system/mypay.service".into());
        }
        let home = std::env::home_dir().context("Could not find your home folder")?;
        Ok(home.join(".config/systemd/user/mypay.service"))
    }

    pub fn check() -> Result<()> {
        ensure!(
            Path::new("/run/systemd/system").exists(),
            "This system does not use systemd. Run mypay with its own service manager, or in tmux"
        );
        // Answers only when the systemd of this account can be reached.
        systemctl(&["show-environment"]).map(drop)
    }

    /// Whether no other account can put another program or settings in this folder.
    pub fn only_for_root(folder: &Path) -> bool {
        use std::os::unix::fs::MetadataExt;
        let mut parents = folder.ancestors().filter_map(|folder| folder.metadata().ok());
        // In /tmp anyone can add files, but not replace those of root.
        let is_root = |folder: &fs::Metadata, others: u32| folder.uid() == 0 && folder.mode() & others == 0;
        parents.next().is_none_or(|folder| is_root(&folder, 0o022))
            && parents.all(|folder| is_root(&folder, if folder.mode() & 0o1000 == 0 { 0o022 } else { 0 }))
    }

    pub fn check_owner(folder: &Path) -> Result<()> {
        ensure!(
            !is_root()? || only_for_root(folder),
            "Other accounts can change {}, and Mypay would run with all rights there. Run this command without sudo",
            folder.display()
        );
        Ok(())
    }

    pub fn installed() -> Option<PathBuf> {
        program_in_unit(&fs::read_to_string(unit_path().ok()?).ok()?)
    }

    /// Still starts with the computer, in case the installation ends too early.
    pub fn stop(_folder: &Path) -> Result<()> {
        if unit_path()?.exists() {
            systemctl(&["daemon-reload"])?;
            systemctl(&["stop", "mypay"])?;
        }
        Ok(())
    }

    pub fn remove(_folder: &Path) -> Result<()> {
        let path = unit_path()?;
        if path.exists() {
            systemctl(&["disable", "--now", "mypay"])?;
            fs::remove_file(path)?;
            systemctl(&["daemon-reload"])?;
        }
        Ok(())
    }

    pub fn start(program: &Path) -> Result<()> {
        let (path, is_root) = (unit_path()?, is_root()?);
        fs::create_dir_all(path.parent().context("no folder")?)?;
        let wanted_by = if is_root {
            "multi-user.target"
        } else {
            "default.target"
        };
        fs::write(&path, unit(text(program)?, wanted_by))?;
        systemctl(&["daemon-reload"])?;
        systemctl(&["enable", "--now", "mypay"])?;
        // Without it, Mypay would only run while this account is logged in.
        if !is_root && run("loginctl", &["enable-linger"]).is_err() {
            eprintln!(
                "Mypay stops when you log out. To keep it running: sudo loginctl enable-linger \"$USER\"\n"
            );
        }
        Ok(())
    }
}

#[cfg(any(target_os = "macos", test))]
const LABEL: &str = "io.github.namhuynh208.mypay";

#[cfg(any(target_os = "macos", test))]
fn plist(program: &str) -> String {
    let program = xml(program);
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>{LABEL}</string>
  <key>ProgramArguments</key><array><string>{program}</string><string>background</string></array>
  <key>RunAtLoad</key><true/>
  <key>KeepAlive</key><true/>
</dict>
</plist>
"#
    )
}

#[cfg(any(target_os = "macos", test))]
fn program_in_plist(plist: &str) -> Option<PathBuf> {
    let program = program_between(plist, "<array><string>", "</string>")?;
    Some(not_xml(&program).into())
}

#[cfg(target_os = "macos")]
mod os {
    use super::*;

    fn domain() -> Result<String> {
        Ok(format!("gui/{}", run("id", &["-u"])?))
    }

    fn plist_path() -> Result<PathBuf> {
        let home = std::env::home_dir().context("Could not find your home folder")?;
        Ok(home.join(format!("Library/LaunchAgents/{LABEL}.plist")))
    }

    pub fn check() -> Result<()> {
        ensure!(
            run("id", &["-u"])? != "0",
            "Run this command without sudo, Mypay starts when you log in"
        );
        Ok(())
    }

    pub fn installed() -> Option<PathBuf> {
        program_in_plist(&fs::read_to_string(plist_path().ok()?).ok()?)
    }

    /// Still starts with the computer, in case the installation ends too early.
    pub fn stop(_folder: &Path) -> Result<()> {
        if plist_path()?.exists() {
            // Fails when it is not running, which is fine.
            let _ = run("launchctl", &["bootout", &format!("{}/{LABEL}", domain()?)]);
        }
        Ok(())
    }

    pub fn remove(folder: &Path) -> Result<()> {
        stop(folder)?;
        let path = plist_path()?;
        if path.exists() {
            fs::remove_file(path)?;
        }
        Ok(())
    }

    pub fn start(program: &Path) -> Result<()> {
        let path = plist_path()?;
        fs::create_dir_all(path.parent().context("no folder")?)?;
        fs::write(&path, plist(text(program)?))?;
        let domain = domain()?;
        // launchd needs a moment to forget the version that was just stopped.
        retry(10, || {
            run("launchctl", &["bootstrap", &domain, text(&path)?]).map(drop)
        })
    }
}

/// conhost --headless keeps the console window of the program hidden. The second trigger
/// starts Mypay again after a crash; it does nothing while Mypay runs.
#[cfg(any(windows, test))]
fn task(program: &str, user: &str) -> String {
    let (program, user) = (xml(program), xml(user));
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <Triggers>
    <LogonTrigger><UserId>{user}</UserId></LogonTrigger>
    <TimeTrigger>
      <Repetition><Interval>PT1M</Interval></Repetition>
      <StartBoundary>2025-01-01T00:00:00</StartBoundary>
    </TimeTrigger>
  </Triggers>
  <Principals>
    <Principal id="Author">
      <UserId>{user}</UserId>
      <LogonType>InteractiveToken</LogonType>
      <RunLevel>LeastPrivilege</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>conhost.exe</Command>
      <Arguments>--headless "{program}" background</Arguments>
    </Exec>
  </Actions>
</Task>
"#
    )
}

#[cfg(any(windows, test))]
fn program_in_task(task: &str) -> Option<PathBuf> {
    let program = program_between(task, "--headless \"", "\" background<")?;
    Some(not_xml(&program).into())
}

#[cfg(windows)]
mod os {
    use super::*;

    const TASK: &str = "Mypay";

    pub fn check() -> Result<()> {
        Ok(())
    }

    const NOT_ALLOWED: &str =
        "Windows does not let this account change Mypay. If an administrator installed it, open the terminal with \"Run as administrator\" and try again";

    pub fn installed() -> Option<PathBuf> {
        // The output of schtasks /XML would lose letters such as đ in the name of a folder.
        let windows = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
        let task = fs::read(format!(r"{windows}\System32\Tasks\{TASK}")).ok()?;
        let utf16: Vec<_> = task
            .chunks_exact(2)
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .collect();
        program_in_task(&String::from_utf16_lossy(&utf16))
    }

    pub fn stop(folder: &Path) -> Result<()> {
        if run("schtasks", &["/Query", "/TN", TASK]).is_ok() {
            // First, or the task would start Mypay again.
            run("schtasks", &["/Delete", "/TN", TASK, "/F"]).context(NOT_ALLOWED)?;
        }
        // Ending a task leaves the program and its browser running. When the file can be deleted,
        // Mypay has already ended and another program may have its number.
        let pid = folder.join(PID);
        if let Ok(id) = fs::read_to_string(&pid) {
            if fs::remove_file(&pid).is_err() {
                // Also an error when a part of the browser ended by itself in that moment.
                let killed = run("taskkill", &["/F", "/T", "/PID", &id]);
                if let Err(error) = retry(10, || Ok(fs::remove_file(&pid)?)) {
                    killed.context(NOT_ALLOWED)?;
                    return Err(error);
                }
            }
        }
        Ok(())
    }

    pub fn remove(folder: &Path) -> Result<()> {
        stop(folder)
    }

    pub fn start(program: &Path) -> Result<()> {
        // Not from the output of whoami, whose encoding cannot be trusted with accents.
        let name = |key| std::env::var(key).with_context(|| format!("{key} is not set"));
        let user = format!("{}\\{}", name("USERDOMAIN")?, name("USERNAME")?);
        let path = program.with_file_name("mypay-task.xml");
        let utf16: Vec<u8> = "\u{feff}"
            .encode_utf16()
            .chain(task(text(program)?, &user).encode_utf16())
            .flat_map(u16::to_le_bytes)
            .collect();
        fs::write(&path, utf16)?;
        let created = run("schtasks", &["/Create", "/TN", TASK, "/XML", text(&path)?, "/F"]);
        fs::remove_file(path)?;
        created.context(NOT_ALLOWED)?;
        run("schtasks", &["/Run", "/TN", TASK]).map(drop)
    }
}

#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
mod os {
    use super::*;

    pub fn check() -> Result<()> {
        bail!("Only for Windows, macOS and Linux")
    }
    pub fn installed() -> Option<PathBuf> {
        None
    }
    pub fn stop(_: &Path) -> Result<()> {
        check()
    }
    pub fn remove(_: &Path) -> Result<()> {
        check()
    }
    pub fn start(_: &Path) -> Result<()> {
        check()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn special_characters_in_the_folder_name() {
        let unit = unit(r#"/home/a b/50% "x" $HOME/mypay"#, "default.target");
        assert!(
            unit.contains(r#"ExecStart="/home/a b/50%% \"x\" $HOME/mypay" background"#),
            "{unit}"
        );
        let task = task(r"C:\R&D <1>\mypay.exe", r"PC\Đỗ & An");
        assert!(task.contains(r#"--headless "C:\R&amp;D &lt;1&gt;\mypay.exe" background"#));
        assert_eq!(task.matches(r"<UserId>PC\Đỗ &amp; An</UserId>").count(), 2);
        // Read back to find where Mypay is installed.
        for name in [
            r"C:\R&D <1>\mypay.exe",
            r#"/home/a b/50% "x\" background $HOME\/đ/mypay"#,
        ] {
            let name = Path::new(name);
            let program = name.to_str().unwrap();
            assert_eq!(program_in_task(&super::task(program, "An")).unwrap(), name);
            assert_eq!(program_in_unit(&super::unit(program, "x")).unwrap(), name);
            assert_eq!(program_in_plist(&plist(program)).unwrap(), name);
        }
        assert_eq!(program_in_task("<Task/>"), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn root_does_not_run_programs_of_others() {
        assert!(os::only_for_root(Path::new("/usr/bin")));
        let folder = tempfile::tempdir().unwrap();
        // Only root can do this. For anyone else the folder is not root's already.
        let _ = std::os::unix::fs::chown(folder.path(), Some(1000), None);
        assert!(!os::only_for_root(&folder.path().join("mypay")));

        // The tests of CI do not run as root, whose folders these checks are about.
        let folder = tempfile::tempdir().unwrap();
        if std::os::unix::fs::chown(folder.path(), Some(0), Some(0)).is_ok() {
            for (mode, safe, safe_inside) in [
                (0o755, true, true),
                (0o775, false, false),
                (0o777, false, false),
                (0o1777, false, true),
            ] {
                let mode = std::os::unix::fs::PermissionsExt::from_mode(mode);
                fs::set_permissions(folder.path(), mode).unwrap();
                fs::create_dir_all(folder.path().join("mypay")).unwrap();
                assert_eq!(os::only_for_root(folder.path()), safe);
                assert_eq!(os::only_for_root(&folder.path().join("mypay")), safe_inside);
            }
        }
    }

    #[test]
    fn stages_the_program() {
        let folder = tempfile::tempdir().unwrap();
        let (new, program) = (folder.path().join("download"), folder.path().join(PROGRAM));
        let (next, old) = (program.with_extension("new"), program.with_extension("old"));
        let read = |path: &Path| fs::read_to_string(path).unwrap_or_default();
        fs::write(&new, "2").unwrap();
        // Package managers install programs that nobody may write to.
        let mut rights = fs::metadata(&new).unwrap().permissions();
        rights.set_readonly(true);
        fs::set_permissions(&new, rights.clone()).unwrap();
        assert!(stage(&new, &program).unwrap());
        assert!(stage(&new, &program).unwrap());
        assert_eq!(
            (read(&program), read(&next), read(&old)),
            ("".into(), "2".into(), "".into())
        );
        #[cfg(unix)]
        assert_eq!(fs::metadata(&next).unwrap().permissions(), rights);
        fs::write(&program, "1").unwrap();
        assert!(stage(&new, &program).unwrap());
        assert_eq!(
            (read(&program), read(&next), read(&old)),
            ("1".into(), "2".into(), "1".into())
        );
        // The installed one applies changed settings.
        assert!(!stage(&program, &program).unwrap());
        // A folder cannot be copied like a program. Nothing has been stopped yet.
        fs::remove_file(&next).unwrap();
        assert!(stage(folder.path(), &program).is_err());
        assert!(!next.exists() && read(&program) == "1");
    }

    #[test]
    fn a_version_that_does_not_start_gives_way_to_the_one_before() {
        let folder = tempfile::tempdir().unwrap();
        let (new, program) = (folder.path().join("download"), folder.path().join(PROGRAM));
        let log = std::cell::RefCell::new(String::new());
        let install = |version: &str| {
            fs::write(&new, version).unwrap();
            log.borrow_mut().clear();
            let start = || {
                let version = fs::read_to_string(&program)?;
                log.borrow_mut().push_str(&version);
                ensure!(!version.contains("broken"), "no answer");
                Ok(())
            };
            let stop = || {
                log.borrow_mut().push_str(" stop ");
                Ok(())
            };
            assert!(stage(&new, &program).unwrap());
            let result = replace(&program, true, start, stop).map_err(|error| error.to_string());
            // Only the download and the program stay.
            assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 2);
            (result, log.borrow().clone())
        };
        assert_eq!(install("broken 1"), (Err("no answer".into()), "broken 1".into()));
        // The first installation has nothing to go back to, and the next try replaces it.
        assert_eq!(install("2"), (Ok(()), "2".into()));
        let (result, steps) = install("broken 3");
        assert_eq!(
            result.unwrap_err(),
            "Mypay was not updated. The version from before runs again"
        );
        assert_eq!(steps, "broken 3 stop 2");
        assert_eq!(fs::read_to_string(&program).unwrap(), "2");
        assert_eq!(install("4"), (Ok(()), "4".into()));

        // A power cut during an update: the new version is there, but nobody knows if it works.
        fs::rename(&program, program.with_extension("old")).unwrap();
        fs::write(&program, "broken 5").unwrap();
        assert_eq!(install("broken 6").1, "broken 6 stop 4");
        assert_eq!(fs::read_to_string(&program).unwrap(), "4");
    }

    #[test]
    fn some_version_starts_again_whatever_goes_wrong() {
        let folder = tempfile::tempdir().unwrap();
        let program = folder.path().join(PROGRAM);
        fs::write(&program, "1").unwrap();
        fs::write(program.with_extension("new"), "2").unwrap();
        let started = std::cell::RefCell::new(vec![]);
        let start = || {
            started.borrow_mut().push(fs::read_to_string(&program)?);
            ensure!(started.borrow().len() > 1, "no answer the first time");
            Ok(())
        };
        assert!(replace(&program, true, start, || bail!("cannot stop")).is_err());
        assert_eq!(*started.borrow(), ["2", "2"]);
    }
}
