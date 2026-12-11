//! Running tunnels: one supervised `ssh -N` process per connected profile.

use std::collections::HashMap;
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use tokio::sync::watch;

use crate::model::Profile;
use crate::sshcmd;

/// Options the app adds to every tunnel so it can supervise it.
const SUPERVISE_ARGS: &[&str] = &[
    "-T",
    "-o",
    "ExitOnForwardFailure=yes",
    "-o",
    "ServerAliveInterval=15",
    "-o",
    "ServerAliveCountMax=3",
    "-o",
    "ConnectTimeout=15",
    // VERBOSE reports "Authenticated to ..." which marks the tunnel as up.
    "-o",
    "LogLevel=VERBOSE",
];

const MAX_BACKOFF: u64 = 30;

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub id: String,
    /// connecting | connected | reconnecting | failed | stopped
    pub state: &'static str,
    pub message: String,
    /// Unix ms when the current state began.
    pub since: u64,
    pub pid: Option<u32>,
    pub attempt: u32,
}

struct Running {
    generation: u64,
    stop: watch::Sender<bool>,
    status: Status,
}

#[derive(Default)]
pub struct Tunnels {
    next_gen: AtomicU64,
    running: Mutex<HashMap<String, Running>>,
}

#[derive(Serialize, Clone)]
pub struct LogLine {
    pub kind: &'static str,
    pub profile: String,
    pub text: String,
}

pub fn log(app: &AppHandle, kind: &'static str, profile: &str, text: impl Into<String>) {
    let _ = app.emit("log", LogLine { kind, profile: profile.to_string(), text: text.into() });
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

impl Tunnels {
    pub fn snapshot(&self) -> Vec<Status> {
        self.running.lock().unwrap().values().map(|r| r.status.clone()).collect()
    }

    pub fn stop(&self, id: &str) -> bool {
        match self.running.lock().unwrap().get(id) {
            Some(r) => {
                let _ = r.stop.send(true);
                true
            }
            None => false,
        }
    }

    pub fn stop_all(&self) {
        for r in self.running.lock().unwrap().values() {
            let _ = r.stop.send(true);
        }
    }

    pub fn running_count(&self) -> usize {
        self.running.lock().unwrap().len()
    }

    /// Record and broadcast a state change, unless a newer run replaced this one.
    fn set(&self, app: &AppHandle, generation: u64, id: &str, state: &'static str, message: impl Into<String>, pid: Option<u32>, attempt: u32) {
        let status = Status { id: id.to_string(), state, message: message.into(), since: now_ms(), pid, attempt };
        {
            let mut map = self.running.lock().unwrap();
            match map.get_mut(id) {
                Some(r) if r.generation == generation => r.status = status.clone(),
                _ => return,
            }
            if matches!(state, "stopped" | "failed") {
                map.remove(id);
            }
        }
        let _ = app.emit("tunnel", status);
    }

    /// Start (or restart) the tunnel of a profile.
    pub fn start(&self, app: &AppHandle, profile: Profile) -> Result<()> {
        let mut args: Vec<String> = SUPERVISE_ARGS.iter().map(|s| s.to_string()).collect();
        args.extend(sshcmd::profile_args(&profile)?);
        let preview = sshcmd::preview(&profile)?;

        let generation = self.next_gen.fetch_add(1, Ordering::Relaxed) + 1;
        let (stop_tx, stop_rx) = watch::channel(false);
        let status = Status {
            id: profile.id.clone(),
            state: "connecting",
            message: String::new(),
            since: now_ms(),
            pid: None,
            attempt: 0,
        };
        {
            let mut map = self.running.lock().unwrap();
            if let Some(old) = map.insert(profile.id.clone(), Running { generation, stop: stop_tx, status: status.clone() }) {
                let _ = old.stop.send(true);
            }
        }
        let _ = app.emit("tunnel", status);
        log(app, "command", &profile.name, preview);

        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            supervise(app, generation, profile, args, stop_rx).await;
        });
        Ok(())
    }
}

/// Lines from ssh that mean retrying cannot help.
fn fatal(line: &str) -> bool {
    const PATTERNS: &[&str] = &[
        "Permission denied",
        "Host key verification failed",
        "Address already in use",
        "cannot listen to port",
        "Could not request local forwarding",
        "remote port forwarding failed",
        "Bad local forwarding specification",
        "Bad remote forwarding specification",
        "Bad dynamic forwarding specification",
        "Too many authentication failures",
        "no such identity",
        "Bad configuration option",
        "command-line line",
        "usage: ssh",
    ];
    PATTERNS.iter().any(|p| line.contains(p))
}

fn interesting(line: &str) -> bool {
    // "bind [::1]:PORT: Cannot assign requested address": no IPv6 loopback on
    // this machine; the IPv4 listener is up, so it is noise.
    let ipv6_noise = line.starts_with("bind [::1]:") && line.ends_with("Cannot assign requested address");
    !line.starts_with("debug") && !line.trim().is_empty() && !ipv6_noise
}

/// A command for the ssh program. On Windows it gets no console window: the
/// app is a GUI program, so Windows would otherwise open one for every ssh.
pub fn ssh_command(program: &std::path::Path) -> Command {
    #[allow(unused_mut)]
    let mut cmd = Command::new(program);
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

fn spawn_ssh(app: &AppHandle, profile: &Profile, args: &[String]) -> Result<tokio::process::Child> {
    let program = app.state::<crate::sshbin::SshProgram>().program().map_err(anyhow::Error::msg)?;
    let mut cmd = ssh_command(&program);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    for (k, v) in crate::askpass::ssh_env(app) {
        cmd.env(k, v);
    }
    cmd.env(crate::askpass::PROFILE_ENV, &profile.id);
    #[cfg(unix)]
    unsafe {
        // New session without a controlling terminal, so ssh never prompts on
        // the terminal the app was started from; die together with the app.
        cmd.pre_exec(|| {
            libc::setsid();
            #[cfg(target_os = "linux")]
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
            Ok(())
        });
    }
    cmd.spawn().with_context(|| format!("cannot start {}", program.display()))
}

async fn supervise(app: AppHandle, generation: u64, profile: Profile, args: Vec<String>, mut stop: watch::Receiver<bool>) {
    let tunnels = app.state::<Tunnels>();
    let id = profile.id.clone();
    let name = profile.name.clone();
    let mut attempt: u32 = 0;

    loop {
        if *stop.borrow() {
            break;
        }
        let state = if attempt == 0 { "connecting" } else { "reconnecting" };
        let mut child = match spawn_ssh(&app, &profile, &args) {
            Ok(c) => c,
            Err(e) => {
                log(&app, "error", &name, format!("{e:#}"));
                tunnels.set(&app, generation, &id, "failed", format!("{e:#}"), None, attempt);
                return;
            }
        };
        let pid = child.id();
        tunnels.set(&app, generation, &id, state, "", pid, attempt);
        log(&app, "status", &name, format!("ssh started (pid {})", pid.unwrap_or(0)));

        let stderr = child.stderr.take().expect("stderr is piped");
        let mut lines = BufReader::new(stderr).lines();
        let mut connected = false;
        let mut is_fatal = false;
        let mut last_error = String::new();
        let mut stderr_open = true;

        let exit = loop {
            tokio::select! {
                line = lines.next_line(), if stderr_open => match line {
                    Ok(Some(line)) => {
                        if !interesting(&line) {
                            continue;
                        }
                        if line.starts_with("Authenticated to") || line.starts_with("Authentication succeeded") {
                            connected = true;
                            attempt = 0;
                            tunnels.set(&app, generation, &id, "connected", line.clone(), pid, 0);
                            log(&app, "response", &name, line);
                        } else if fatal(&line) || line.contains("rror") || line.contains("failed") || line.contains("refused") {
                            is_fatal |= fatal(&line);
                            last_error = line.clone();
                            log(&app, "error", &name, line);
                        } else {
                            log(&app, "response", &name, line);
                        }
                    }
                    _ => stderr_open = false,
                },
                status = child.wait() => break Some(status),
                _ = stop.changed() => break None,
            }
        };

        let Some(status) = exit else {
            let _ = child.start_kill();
            let _ = child.wait().await;
            log(&app, "status", &name, "Tunnel stopped");
            tunnels.set(&app, generation, &id, "stopped", "", None, 0);
            return;
        };
        // Drain what ssh printed right before exiting.
        while let Ok(Some(line)) = lines.next_line().await {
            if interesting(&line) {
                is_fatal |= fatal(&line);
                if fatal(&line) || line.contains("rror") || line.contains("failed") {
                    last_error = line.clone();
                }
                log(&app, "error", &name, line);
            }
        }
        let code = match status {
            Ok(s) => s.code().map(|c| format!("exit code {c}")).unwrap_or_else(|| "killed by a signal".into()),
            Err(e) => e.to_string(),
        };
        let why = if last_error.is_empty() { format!("ssh ended ({code})") } else { last_error.clone() };

        // Give up when retrying cannot help (bad credentials, port in use, ...).
        // Network errors are retried, so a tunnel started before the network
        // is up still comes up once it is.
        let retry = profile.auto_reconnect && !is_fatal;
        if !retry {
            log(&app, "error", &name, format!("Tunnel closed: {why}"));
            tunnels.set(&app, generation, &id, "failed", why, None, attempt);
            return;
        }
        attempt += 1;
        let delay = (1u64 << attempt.min(5)).min(MAX_BACKOFF);
        let what = if connected { "Connection lost" } else { "Could not connect" };
        log(&app, "status", &name, format!("{what} ({why}); reconnecting in {delay}s"));
        tunnels.set(&app, generation, &id, "reconnecting", format!("{why} — retry in {delay}s"), None, attempt);
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_secs(delay)) => {}
            _ = stop.changed() => {
                log(&app, "status", &name, "Tunnel stopped");
                tunnels.set(&app, generation, &id, "stopped", "", None, 0);
                return;
            }
        }
    }
    tunnels.set(&app, generation, &id, "stopped", "", None, 0);
}
