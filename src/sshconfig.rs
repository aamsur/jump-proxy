//! Reads `Host` aliases from ~/.ssh/config so the profile editor can offer them.

use std::path::{Path, PathBuf};

use serde::Serialize;

#[derive(Serialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct HostAlias {
    pub alias: String,
    pub host_name: String,
    pub user: String,
    pub port: String,
}

/// The folder OpenSSH calls `~`: `HOME`, or `USERPROFILE` on Windows.
fn home() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| if cfg!(windows) { std::env::var_os("USERPROFILE") } else { None })
        .filter(|h| !h.is_empty())
        .map(PathBuf::from)
}

/// The reverse of [`expand_home`]: `~/rest` (always with `/`, which ssh also
/// accepts on Windows) for paths inside the home folder.
pub fn tilde_path(path: &Path) -> String {
    match home().and_then(|h| path.strip_prefix(h).ok().map(Path::to_path_buf)) {
        Some(rest) if !rest.as_os_str().is_empty() => {
            let parts: Vec<_> = rest.iter().map(|c| c.to_string_lossy().into_owned()).collect();
            format!("~/{}", parts.join("/"))
        }
        _ => path.to_string_lossy().into_owned(),
    }
}

/// Expand a leading `~/` like ssh does.
pub fn expand_home(path: &str) -> PathBuf {
    match (path.strip_prefix("~/"), home()) {
        (Some(rest), Some(h)) => h.join(rest),
        _ => PathBuf::from(path),
    }
}

fn glob_paths(pattern: &str, base: &Path) -> Vec<PathBuf> {
    let p = expand_home(pattern);
    let p = if p.is_relative() { base.join(p) } else { p };
    // Only `dir/*`-style wildcards in the last component, which covers the
    // usual `Include config.d/*`.
    let Some(name) = p.file_name().and_then(|n| n.to_str()) else { return vec![] };
    if !name.contains('*') {
        return vec![p];
    }
    let (pre, post) = name.split_once('*').unwrap_or((name, ""));
    let Some(dir) = p.parent() else { return vec![] };
    let mut out: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|f| {
            f.file_name()
                .and_then(|n| n.to_str())
                .map(|n| n.starts_with(pre) && n.ends_with(post) && n.len() >= pre.len() + post.len())
                .unwrap_or(false)
        })
        .collect();
    out.sort();
    out
}

fn parse_file(path: &Path, ssh_dir: &Path, out: &mut Vec<HostAlias>, depth: u32) {
    if depth > 8 {
        return;
    }
    let Ok(text) = std::fs::read_to_string(path) else { return };
    // Indices into `out` of the aliases of the current Host block.
    let mut current: Vec<usize> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (key, value) = match line.split_once(|c: char| c.is_whitespace() || c == '=') {
            Some((k, v)) => (k.to_ascii_lowercase(), v.trim_start_matches(|c: char| c.is_whitespace() || c == '=').trim()),
            None => continue,
        };
        let value = value.trim_matches('"');
        match key.as_str() {
            "host" => {
                current.clear();
                for a in value.split_whitespace() {
                    if a.contains(['*', '?', '!']) {
                        continue;
                    }
                    if out.iter().any(|h| h.alias == a) {
                        continue; // first definition wins, as in ssh
                    }
                    out.push(HostAlias { alias: a.to_string(), ..Default::default() });
                    current.push(out.len() - 1);
                }
            }
            "match" => current.clear(),
            "include" => {
                for pat in value.split_whitespace() {
                    for f in glob_paths(pat, ssh_dir) {
                        parse_file(&f, ssh_dir, out, depth + 1);
                    }
                }
            }
            "hostname" | "user" | "port" => {
                for &i in &current {
                    let h = &mut out[i];
                    let slot = match key.as_str() {
                        "hostname" => &mut h.host_name,
                        "user" => &mut h.user,
                        _ => &mut h.port,
                    };
                    if slot.is_empty() {
                        *slot = value.to_string();
                    }
                }
            }
            _ => {}
        }
    }
}

pub fn host_aliases() -> Vec<HostAlias> {
    let Some(h) = home() else { return vec![] };
    let dir = h.join(".ssh");
    let mut out = Vec::new();
    parse_file(&dir.join("config"), &dir, &mut out, 0);
    out
}
