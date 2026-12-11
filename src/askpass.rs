//! Password / passphrase / host-key prompts from ssh, answered in the GUI.
//!
//! ssh runs with `SSH_ASKPASS=<this executable>` and `SSH_ASKPASS_REQUIRE=force`.
//! When it needs an answer it starts this binary with the prompt as its only
//! argument; [`client_main`] forwards the prompt to the running app
//! ([`serve`]), which shows a dialog and sends the answer back.
//!
//! The channel is a Unix socket (mode 600) on Linux and macOS, and a TCP
//! listener on 127.0.0.1 on Windows. Either way every request must carry a
//! random token that only the ssh processes started by the app receive.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader as TokioBufReader};
use tokio::sync::oneshot;

/// Where the app listens: a socket path, or `127.0.0.1:<port>`.
pub const SOCK_ENV: &str = "JUMP_PROXY_ASKPASS_SOCK";
pub const TOKEN_ENV: &str = "JUMP_PROXY_ASKPASS_TOKEN";
pub const PROFILE_ENV: &str = "JUMP_PROXY_PROFILE";

#[derive(Serialize, Deserialize)]
struct Request {
    token: String,
    profile: String,
    prompt: String,
}

#[derive(Serialize, Deserialize)]
struct Reply {
    answer: Option<String>,
}

trait Stream: std::io::Read + std::io::Write {}
impl<T: std::io::Read + std::io::Write> Stream for T {}

fn connect(addr: &str) -> std::io::Result<Box<dyn Stream>> {
    if let Ok(sa) = addr.parse::<std::net::SocketAddr>() {
        return Ok(Box::new(std::net::TcpStream::connect(sa)?));
    }
    #[cfg(unix)]
    return Ok(Box::new(std::os::unix::net::UnixStream::connect(addr)?));
    #[cfg(not(unix))]
    Err(std::io::Error::other(format!("bad askpass address {addr:?}")))
}

/// Entry point when ssh runs us as its askpass helper. Returns the exit code.
pub fn client_main(addr: &str) -> i32 {
    // Die with ssh: a killed tunnel must not leave this process waiting.
    #[cfg(target_os = "linux")]
    unsafe {
        libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
    }
    let prompt = std::env::args().nth(1).unwrap_or_default();
    let profile = std::env::var(PROFILE_ENV).unwrap_or_default();
    let token = std::env::var(TOKEN_ENV).unwrap_or_default();
    let run = || -> std::io::Result<Option<String>> {
        let mut s = connect(addr)?;
        let mut line = serde_json::to_string(&Request { token, profile, prompt })?;
        line.push('\n');
        s.write_all(line.as_bytes())?;
        let mut reply = String::new();
        BufReader::new(s).read_line(&mut reply)?;
        let r: Reply = serde_json::from_str(&reply)?;
        Ok(r.answer)
    };
    match run() {
        Ok(Some(answer)) => {
            println!("{answer}");
            0
        }
        Ok(None) => 1,
        Err(e) => {
            eprintln!("jump-proxy askpass: {e}");
            1
        }
    }
}

#[derive(Default)]
pub struct Prompts {
    next: AtomicU64,
    waiting: Mutex<HashMap<u64, oneshot::Sender<Option<String>>>>,
    /// Environment for ssh, set once the listener is up.
    env: Mutex<Vec<(String, String)>>,
    /// Socket file to remove on exit (Unix only).
    sock_path: Mutex<Option<PathBuf>>,
}

impl Prompts {
    pub fn answer(&self, id: u64, answer: Option<String>) {
        if let Some(tx) = self.waiting.lock().unwrap().remove(&id) {
            let _ = tx.send(answer);
        }
    }
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct PromptEvent {
    id: u64,
    profile: String,
    prompt: String,
    /// "confirm" (yes/no host key question), "secret" or "text".
    kind: &'static str,
}

fn kind_of(prompt: &str) -> &'static str {
    let p = prompt.to_ascii_lowercase();
    if p.contains("(yes/no") {
        "confirm"
    } else if p.contains("password") || p.contains("passphrase") || p.contains("pin") || p.contains("verification code") {
        "secret"
    } else {
        "text"
    }
}

fn new_token() -> std::io::Result<String> {
    let mut buf = [0u8; 32];
    getrandom::fill(&mut buf).map_err(|e| std::io::Error::other(e.to_string()))?;
    Ok(buf.iter().map(|b| format!("{b:02x}")).collect())
}

/// Comparison whose time does not depend on where the inputs differ.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

enum Listener {
    #[cfg(unix)]
    Unix(tokio::net::UnixListener),
    Tcp(tokio::net::TcpListener),
}

trait AsyncStream: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> AsyncStream for T {}

impl Listener {
    async fn accept(&self) -> std::io::Result<Box<dyn AsyncStream>> {
        Ok(match self {
            #[cfg(unix)]
            Listener::Unix(l) => Box::new(l.accept().await?.0),
            Listener::Tcp(l) => Box::new(l.accept().await?.0),
        })
    }
}

/// Debug builds can use TCP on Unix too, with `JUMP_PROXY_ASKPASS_TCP=1`, to
/// exercise the Windows path.
#[cfg(unix)]
fn use_tcp() -> bool {
    cfg!(debug_assertions) && std::env::var_os("JUMP_PROXY_ASKPASS_TCP").is_some()
}

async fn listen(app: &AppHandle) -> std::io::Result<(Listener, String)> {
    #[cfg(unix)]
    if !use_tcp() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
        let path = dir.join(format!("jump-proxy-{}.sock", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let l = tokio::net::UnixListener::bind(&path)?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
        *app.state::<Prompts>().sock_path.lock().unwrap() = Some(path.clone());
        return Ok((Listener::Unix(l), path.to_string_lossy().into_owned()));
    }
    let _ = app;
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let addr = l.local_addr()?.to_string();
    Ok((Listener::Tcp(l), addr))
}

/// Listen for askpass requests for the lifetime of the app.
pub async fn serve(app: AppHandle) -> std::io::Result<()> {
    let token = new_token()?;
    let (listener, addr) = listen(&app).await?;
    let exe = std::env::current_exe()?;
    let mut env = vec![
        ("SSH_ASKPASS".to_string(), exe.to_string_lossy().into_owned()),
        ("SSH_ASKPASS_REQUIRE".to_string(), "force".to_string()),
        (SOCK_ENV.to_string(), addr),
        (TOKEN_ENV.to_string(), token.clone()),
    ];
    // OpenSSH releases before 8.4 ignore SSH_ASKPASS_REQUIRE and use the
    // helper only when DISPLAY is set (Windows 10 ships 8.1).
    if cfg!(windows) && std::env::var_os("DISPLAY").is_none() {
        env.push(("DISPLAY".to_string(), "localhost:0".to_string()));
    }
    *app.state::<Prompts>().env.lock().unwrap() = env;

    loop {
        let stream = listener.accept().await?;
        let app = app.clone();
        let token = token.clone();
        tauri::async_runtime::spawn(async move {
            let (rd, mut wr) = tokio::io::split(stream);
            let mut rd = TokioBufReader::new(rd);
            let mut line = String::new();
            if rd.read_line(&mut line).await.is_err() {
                return;
            }
            let Ok(req) = serde_json::from_str::<Request>(&line) else { return };
            if !same(&req.token, &token) {
                return;
            }
            let prompts = app.state::<Prompts>();
            let id = prompts.next.fetch_add(1, Ordering::Relaxed) + 1;
            let (tx, rx) = oneshot::channel();
            prompts.waiting.lock().unwrap().insert(id, tx);
            let kind = kind_of(&req.prompt);
            let _ = app.emit("askpass", PromptEvent { id, profile: req.profile, prompt: req.prompt, kind });
            let mut probe = [0u8; 1];
            tokio::select! {
                answer = rx => {
                    let reply = Reply { answer: answer.ok().flatten() };
                    let mut out = serde_json::to_string(&reply).unwrap_or_default();
                    out.push('\n');
                    let _ = wr.write_all(out.as_bytes()).await;
                }
                // The helper went away (ssh was stopped or timed out).
                _ = rd.read(&mut probe) => {
                    app.state::<Prompts>().waiting.lock().unwrap().remove(&id);
                    let _ = app.emit("askpass-cancel", id);
                }
            }
        });
    }
}

pub fn cleanup(app: &AppHandle) {
    if let Some(p) = app.state::<Prompts>().sock_path.lock().unwrap().take() {
        let _ = std::fs::remove_file(p);
    }
}

pub fn ssh_env(app: &AppHandle) -> Vec<(String, String)> {
    app.state::<Prompts>().env.lock().unwrap().clone()
}
