//! Which ssh program the tunnels run: chosen in Settings, or found automatically.
//!
//! Linux and macOS: `ssh` from PATH, or a custom path.
//!
//! Windows can have two OpenSSH clients:
//! - Git for Windows (`<Git>\usr\bin\ssh.exe`): a recent OpenSSH, usually not
//!   on PATH. It cannot use the Windows ssh-agent service.
//! - Windows OpenSSH (`%SystemRoot%\System32\OpenSSH\ssh.exe`): the optional
//!   feature "OpenSSH Client"; Windows 10 ships 8.1. It uses the Windows
//!   ssh-agent (also the pipe of 1Password, Bitwarden, ...).
//!
//! Auto prefers Git's ssh, except when the Windows ssh-agent is running: keys
//! loaded there would be invisible to Git's ssh.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Choice {
    #[default]
    Auto,
    /// Git for Windows' ssh.
    Git,
    /// Windows OpenSSH.
    Windows,
    Custom,
}

/// App settings, stored in `settings.json`.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub ssh_program: Choice,
    /// Used with [`Choice::Custom`].
    pub ssh_path: String,
}

/// The outcome of a [`Choice`].
#[derive(Serialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Resolved {
    /// The program to start; empty when none was found (see `error`).
    pub path: String,
    /// Why this one, for the Settings dialog.
    pub reason: String,
    pub error: String,
}

/// One program the user can pick in Settings.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Candidate {
    pub choice: Choice,
    pub label: &'static str,
    /// Where it was found; empty when it was not.
    pub path: String,
}

/// The resolved program, shared by everything that starts ssh.
#[derive(Default)]
pub struct SshProgram(Mutex<Resolved>);

impl SshProgram {
    pub fn set(&self, r: Resolved) {
        *self.0.lock().unwrap() = r;
    }

    pub fn get(&self) -> Resolved {
        self.0.lock().unwrap().clone()
    }

    /// The program to start, or why there is none.
    pub fn program(&self) -> Result<PathBuf, String> {
        let r = self.get();
        if r.path.is_empty() {
            Err(if r.error.is_empty() { "no ssh program found".into() } else { r.error })
        } else {
            Ok(PathBuf::from(r.path))
        }
    }
}

const EXE: &str = if cfg!(windows) { "ssh.exe" } else { "ssh" };

/// First `name` in a folder on PATH.
fn on_path(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).map(|d| d.join(name)).find(|p| p.is_file())
}

fn found(p: Option<PathBuf>) -> String {
    p.map(|p| p.to_string_lossy().into_owned()).unwrap_or_default()
}

/// The programs this system offers, in the order Settings lists them.
pub fn candidates() -> Vec<Candidate> {
    let mut v = vec![Candidate { choice: Choice::Auto, label: "Automatic", path: String::new() }];
    if cfg!(windows) {
        v.push(Candidate { choice: Choice::Git, label: "Git for Windows", path: found(git_ssh()) });
        v.push(Candidate { choice: Choice::Windows, label: "Windows OpenSSH", path: found(windows_ssh()) });
    }
    v.push(Candidate { choice: Choice::Custom, label: "Custom", path: String::new() });
    v
}

pub fn resolve(s: &Settings) -> Resolved {
    let ok = |p: PathBuf, reason: &str| Resolved { path: p.to_string_lossy().into_owned(), reason: reason.into(), error: String::new() };
    let fail = |error: String| Resolved { error, ..Default::default() };
    match s.ssh_program {
        Choice::Custom => {
            let p = crate::sshconfig::expand_home(s.ssh_path.trim());
            if s.ssh_path.trim().is_empty() {
                fail("Choose the ssh program in Settings.".into())
            } else if !p.is_file() {
                fail(format!("The ssh program {} does not exist.", p.display()))
            } else {
                ok(p, "Chosen in Settings.")
            }
        }
        Choice::Git => match git_ssh() {
            Some(p) => ok(p, "Chosen in Settings."),
            None => fail("Git for Windows was not found. Install it, or choose another ssh program in Settings.".into()),
        },
        Choice::Windows => match windows_ssh() {
            Some(p) => ok(p, "Chosen in Settings."),
            None => fail(
                "Windows OpenSSH is not installed. Add \"OpenSSH Client\" under Settings > System > Optional features, \
                 or choose another ssh program."
                    .into(),
            ),
        },
        Choice::Auto => auto(),
    }
}

#[cfg(not(windows))]
fn auto() -> Resolved {
    match on_path(EXE) {
        Some(p) => Resolved { path: p.to_string_lossy().into_owned(), reason: "ssh found on PATH.".into(), error: String::new() },
        None => Resolved { error: "ssh was not found on PATH. Install the OpenSSH client.".into(), ..Default::default() },
    }
}

#[cfg(windows)]
fn auto() -> Resolved {
    let ok = |p: PathBuf, reason: &str| Resolved { path: p.to_string_lossy().into_owned(), reason: reason.into(), error: String::new() };
    let git = git_ssh();
    let win = windows_ssh();
    if windows_agent_running() {
        if let Some(p) = win {
            return ok(p, "Windows OpenSSH, because the Windows ssh-agent is running and Git's ssh cannot use it.");
        }
    }
    if let Some(p) = git {
        return ok(p, "Git for Windows has the newer OpenSSH.");
    }
    if let Some(p) = win {
        return ok(p, "Windows OpenSSH (Git for Windows is not installed).");
    }
    match on_path(EXE) {
        Some(p) => ok(p, "ssh found on PATH."),
        None => Resolved {
            error: "No ssh program found. Install Git for Windows, or add \"OpenSSH Client\" under Settings > System > \
                    Optional features."
                .into(),
            ..Default::default()
        },
    }
}

#[cfg(not(windows))]
fn git_ssh() -> Option<PathBuf> {
    None
}

#[cfg(not(windows))]
fn windows_ssh() -> Option<PathBuf> {
    None
}

/// `<Git>\usr\bin\ssh.exe`, looking for the Git folder in the registry (as
/// the installer records it), next to `git.exe` on PATH, and in the default
/// install folders.
#[cfg(windows)]
fn git_ssh() -> Option<PathBuf> {
    let mut roots = registry_git_roots();
    if let Some(git) = on_path("git.exe") {
        // <Git>\cmd\git.exe, <Git>\bin\git.exe or <Git>\mingw64\bin\git.exe
        roots.extend(git.ancestors().skip(2).take(3).map(Path::to_path_buf));
    }
    for (var, sub) in [("ProgramW6432", "Git"), ("ProgramFiles", "Git"), ("LOCALAPPDATA", r"Programs\Git")] {
        if let Some(base) = std::env::var_os(var) {
            roots.push(PathBuf::from(base).join(sub));
        }
    }
    roots.into_iter().map(|r| r.join(r"usr\bin\ssh.exe")).find(|p| p.is_file())
}

#[cfg(windows)]
fn registry_git_roots() -> Vec<PathBuf> {
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ};
    let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
    let key = wide(r"SOFTWARE\GitForWindows");
    let value = wide("InstallPath");
    let mut out = Vec::new();
    for root in [HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER] {
        let mut buf = vec![0u16; 2048];
        let mut bytes = (buf.len() * 2) as u32;
        // SAFETY: key and value are NUL-terminated; buf holds `bytes` bytes.
        let rc = unsafe {
            RegGetValueW(root, key.as_ptr(), value.as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), buf.as_mut_ptr().cast(), &mut bytes)
        };
        if rc == 0 {
            let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
            out.push(PathBuf::from(String::from_utf16_lossy(&buf[..len])));
        }
    }
    out
}

#[cfg(windows)]
fn windows_ssh() -> Option<PathBuf> {
    let root = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    Some(root.join(r"System32\OpenSSH\ssh.exe")).filter(|p| p.is_file())
}

/// Whether the Windows ssh-agent pipe exists (the agent service, or an agent
/// such as 1Password or Bitwarden that serves the same pipe). Listing the pipe
/// folder does not connect to the agent.
#[cfg(windows)]
fn windows_agent_running() -> bool {
    std::fs::read_dir(r"\\.\pipe\")
        .map(|d| d.flatten().any(|e| e.file_name().eq_ignore_ascii_case("openssh-ssh-agent")))
        .unwrap_or(false)
}

/// `ssh -V` of a program ("" when it does not run).
pub async fn version(program: &Path) -> String {
    match crate::tunnel::ssh_command(program).arg("-V").output().await {
        // `ssh -V` prints to stderr.
        Ok(o) => String::from_utf8_lossy(&o.stderr).trim().to_string(),
        Err(_) => String::new(),
    }
}
