//! Password / passphrase / host-key prompts from ssh, answered in the GUI.
//!
//! ssh runs with `SSH_ASKPASS=<this executable>` and `SSH_ASKPASS_REQUIRE=force`.
//! When it needs an answer it starts this binary with the prompt as its only
//! argument; [`client_main`] forwards the prompt over a Unix socket to the
//! running app ([`serve`]), which shows a dialog and sends the answer back.

pub const SOCK_ENV: &str = "SSH_FORWARDER_ASKPASS_SOCK";
pub const PROFILE_ENV: &str = "SSH_FORWARDER_PROFILE";

#[cfg(unix)]
pub use imp::*;

#[cfg(unix)]
mod imp {
    use std::collections::HashMap;
    use std::io::{BufRead, BufReader, Write};
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::Mutex;

    use serde::{Deserialize, Serialize};
    use tauri::{AppHandle, Emitter, Manager};
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader as TokioBufReader};
    use tokio::net::UnixListener;
    use tokio::sync::oneshot;

    use super::{PROFILE_ENV, SOCK_ENV};

    #[derive(Serialize, Deserialize)]
    struct Request {
        profile: String,
        prompt: String,
    }

    #[derive(Serialize, Deserialize)]
    struct Reply {
        answer: Option<String>,
    }

    /// Entry point when ssh runs us as its askpass helper. Returns the exit code.
    pub fn client_main(sock: &str) -> i32 {
        // Die with ssh: a killed tunnel must not leave this process waiting.
        #[cfg(target_os = "linux")]
        unsafe {
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
        }
        let prompt = std::env::args().nth(1).unwrap_or_default();
        let profile = std::env::var(PROFILE_ENV).unwrap_or_default();
        let run = || -> std::io::Result<Option<String>> {
            let mut s = std::os::unix::net::UnixStream::connect(sock)?;
            let mut line = serde_json::to_string(&Request { profile, prompt })?;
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
                eprintln!("ssh-forwarder askpass: {e}");
                1
            }
        }
    }

    #[derive(Default)]
    pub struct Prompts {
        next: AtomicU64,
        waiting: Mutex<HashMap<u64, oneshot::Sender<Option<String>>>>,
        pub sock_path: Mutex<Option<PathBuf>>,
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

    fn socket_path() -> PathBuf {
        let dir = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
        dir.join(format!("ssh-forwarder-{}.sock", std::process::id()))
    }

    /// Listen for askpass requests for the lifetime of the app.
    pub async fn serve(app: AppHandle) -> std::io::Result<()> {
        use std::os::unix::fs::PermissionsExt;
        let path = socket_path();
        let _ = std::fs::remove_file(&path);
        let listener = UnixListener::bind(&path)?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
        *app.state::<Prompts>().sock_path.lock().unwrap() = Some(path);
        loop {
            let (stream, _) = listener.accept().await?;
            let app = app.clone();
            tauri::async_runtime::spawn(async move {
                let (rd, mut wr) = stream.into_split();
                let mut rd = TokioBufReader::new(rd);
                let mut line = String::new();
                if rd.read_line(&mut line).await.is_err() {
                    return;
                }
                let Ok(req) = serde_json::from_str::<Request>(&line) else { return };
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
        let sock = app.state::<Prompts>().sock_path.lock().unwrap().clone();
        let exe = std::env::current_exe().ok();
        match (sock, exe) {
            (Some(sock), Some(exe)) => vec![
                ("SSH_ASKPASS".into(), exe.to_string_lossy().into_owned()),
                ("SSH_ASKPASS_REQUIRE".into(), "force".into()),
                (SOCK_ENV.into(), sock.to_string_lossy().into_owned()),
            ],
            _ => vec![],
        }
    }
}
