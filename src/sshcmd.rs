//! Translating profiles to ssh arguments, and ssh command lines back to profiles.

use anyhow::{anyhow, bail, Context, Result};

use crate::model::{Forward, ForwardKind, Profile};

/// `[addr]` for IPv6 literals, as ssh's forward syntax requires.
fn host_part(h: &str) -> String {
    if h.contains(':') && !h.starts_with('[') {
        format!("[{h}]")
    } else {
        h.to_string()
    }
}

/// The argument of -L / -R / -D for one forward rule.
pub fn forward_spec(f: &Forward) -> Result<String> {
    if f.listen_port == 0 {
        bail!("forward has no listen port");
    }
    let listen = if f.listen_address.trim().is_empty() {
        f.listen_port.to_string()
    } else {
        format!("{}:{}", host_part(f.listen_address.trim()), f.listen_port)
    };
    Ok(match f.kind {
        ForwardKind::Dynamic => listen,
        ForwardKind::Local | ForwardKind::Remote => {
            let host = f.target_host.trim();
            if host.is_empty() {
                bail!("forward {listen} has no target host");
            }
            if f.target_port == 0 {
                bail!("forward {listen} has no target port");
            }
            format!("{listen}:{}:{}", host_part(host), f.target_port)
        }
    })
}

pub fn flag_of(kind: ForwardKind) -> &'static str {
    match kind {
        ForwardKind::Local => "-L",
        ForwardKind::Remote => "-R",
        ForwardKind::Dynamic => "-D",
    }
}

/// ssh arguments that describe the profile (what a user would type), without
/// the program name and without the options the app adds to supervise it.
pub fn profile_args(p: &Profile) -> Result<Vec<String>> {
    let host = p.host.trim();
    if host.is_empty() {
        bail!("profile \"{}\" has no host", p.name);
    }
    let mut args = vec!["-N".to_string()];
    if let Some(port) = p.port.filter(|&p| p != 0 && p != 22) {
        args.extend(["-p".into(), port.to_string()]);
    }
    if !p.identity_file.trim().is_empty() {
        args.extend(["-i".into(), p.identity_file.trim().to_string()]);
    }
    if !p.jump_host.trim().is_empty() {
        args.extend(["-J".into(), p.jump_host.trim().to_string()]);
    }
    let extra = shell_words::split(&p.extra_args).context("extra ssh arguments")?;
    args.extend(extra);
    let mut any = false;
    for f in p.forwards.iter().filter(|f| f.enabled) {
        args.extend([flag_of(f.kind).to_string(), forward_spec(f)?]);
        any = true;
    }
    if !any {
        bail!("profile \"{}\" has no enabled forwards", p.name);
    }
    args.push(destination(p));
    Ok(args)
}

pub fn destination(p: &Profile) -> String {
    let host = p.host.trim();
    if p.user.trim().is_empty() {
        host.to_string()
    } else {
        format!("{}@{host}", p.user.trim())
    }
}

/// Shell-quote a word only when needed, so previews stay readable
/// (`-o ServerAliveInterval=30`, not `-o 'ServerAliveInterval=30'`).
/// Brackets are quoted: zsh would treat `[::1]:80` as a glob.
pub fn quote(word: &str) -> String {
    let safe = |c: char| c.is_ascii_alphanumeric() || "_-./=:@,+%^~".contains(c);
    if !word.is_empty() && word.chars().all(safe) {
        word.to_string()
    } else {
        format!("'{}'", word.replace('\'', r"'\''"))
    }
}

pub fn join(words: &[String]) -> String {
    words.iter().map(|w| quote(w)).collect::<Vec<_>>().join(" ")
}

/// Copy-pasteable command line for the profile.
pub fn preview(p: &Profile) -> Result<String> {
    let mut all = vec!["ssh".to_string()];
    all.extend(profile_args(p)?);
    Ok(join(&all))
}

// ---------------------------------------------------------------------------
// Parsing an existing ssh command line
// ---------------------------------------------------------------------------

/// Split on ':' outside of [brackets], dropping the brackets.
fn split_colons(spec: &str) -> Result<Vec<String>> {
    let mut parts = vec![String::new()];
    let mut depth = 0;
    for c in spec.chars() {
        match c {
            '[' => depth += 1,
            ']' => {
                if depth == 0 {
                    bail!("unbalanced ']' in \"{spec}\"");
                }
                depth -= 1;
            }
            ':' if depth == 0 => parts.push(String::new()),
            _ => parts.last_mut().unwrap().push(c),
        }
    }
    if depth != 0 {
        bail!("unbalanced '[' in \"{spec}\"");
    }
    Ok(parts)
}

fn port_of(s: &str, spec: &str) -> Result<u16> {
    s.parse::<u16>()
        .ok()
        .filter(|&p| p != 0)
        .ok_or_else(|| anyhow!("\"{s}\" is not a valid port in \"{spec}\" (Unix socket forwards are not supported)"))
}

pub fn parse_forward(kind: ForwardKind, spec: &str) -> Result<Forward> {
    let parts = split_colons(spec)?;
    let mut f = Forward { enabled: true, kind, ..Default::default() };
    match (kind, parts.as_slice()) {
        (ForwardKind::Dynamic, [port]) => f.listen_port = port_of(port, spec)?,
        (ForwardKind::Dynamic, [addr, port]) => {
            f.listen_address = addr.clone();
            f.listen_port = port_of(port, spec)?;
        }
        (_, [port, host, hport]) => {
            f.listen_port = port_of(port, spec)?;
            f.target_host = host.clone();
            f.target_port = port_of(hport, spec)?;
        }
        (_, [addr, port, host, hport]) => {
            f.listen_address = addr.clone();
            f.listen_port = port_of(port, spec)?;
            f.target_host = host.clone();
            f.target_port = port_of(hport, spec)?;
        }
        _ => bail!("cannot understand forward \"{spec}\""),
    }
    Ok(f)
}

/// ssh options that take an argument (from ssh(1)).
const WITH_ARG: &str = "BbcDEeFIiJLlmOoPpQRSWw";
/// Flags the app sets itself or that make no sense for a tunnel.
const DROPPED: &str = "NnfTtqvsGV";

/// Build a profile from a pasted command such as
/// `ssh -NfL 3306:db:3306 -L 8080:localhost:80 -J bastion deploy@app1`.
pub fn parse_command(cmd: &str) -> Result<Profile> {
    let words = shell_words::split(cmd.trim()).context("cannot split the command line")?;
    let mut it = words.into_iter().peekable();
    // Leading program name: ssh, /usr/bin/ssh, autossh (with its -M option).
    if let Some(first) = it.peek() {
        let base = first.rsplit('/').next().unwrap_or(first);
        if base == "ssh" || base == "autossh" {
            let autossh = base == "autossh";
            it.next();
            if autossh && it.peek().map(|w| w == "-M").unwrap_or(false) {
                it.next();
                it.next();
            }
        }
    }

    let mut p = Profile { auto_reconnect: true, ..Default::default() };
    let mut extra: Vec<String> = Vec::new();
    let mut destination: Option<String> = None;

    while let Some(w) = it.next() {
        if destination.is_some() {
            break; // the rest is a remote command; tunnels don't run one
        }
        if w == "--" {
            destination = it.next();
            continue;
        }
        if !w.starts_with('-') || w == "-" {
            destination = Some(w);
            continue;
        }
        let chars: Vec<char> = w[1..].chars().collect();
        let mut i = 0;
        while i < chars.len() {
            let c = chars[i];
            if WITH_ARG.contains(c) {
                let rest: String = chars[i + 1..].iter().collect();
                let arg = if rest.is_empty() {
                    it.next().ok_or_else(|| anyhow!("option -{c} needs an argument"))?
                } else {
                    rest
                };
                match c {
                    'L' => p.forwards.push(parse_forward(ForwardKind::Local, &arg)?),
                    'R' => p.forwards.push(parse_forward(ForwardKind::Remote, &arg)?),
                    'D' => p.forwards.push(parse_forward(ForwardKind::Dynamic, &arg)?),
                    'p' => p.port = Some(arg.parse().map_err(|_| anyhow!("invalid port \"{arg}\""))?),
                    'i' => p.identity_file = arg,
                    'J' => p.jump_host = arg,
                    'l' => p.user = arg,
                    _ => extra.extend([format!("-{c}"), arg]),
                }
                break;
            } else if !DROPPED.contains(c) {
                extra.push(format!("-{c}"));
            }
            i += 1;
        }
    }

    let dest = destination.ok_or_else(|| anyhow!("no destination host found in the command"))?;
    let is_url = dest.starts_with("ssh://");
    let dest = dest.strip_prefix("ssh://").map(str::to_string).unwrap_or(dest);
    let (user, hostport) = match dest.rsplit_once('@') {
        Some((u, h)) => (Some(u.to_string()), h.to_string()),
        None => (None, dest.clone()),
    };
    if let Some(u) = user {
        p.user = u;
    }
    // ssh://host:port form (plain `host:port` is not valid ssh syntax, but
    // `[v6]:port` is).
    let (host, port) = match hostport.rsplit_once(':') {
        Some((h, port)) if (is_url || h.starts_with('[')) && port.parse::<u16>().is_ok() => {
            (h.trim_matches(['[', ']']).to_string(), port.parse::<u16>().ok())
        }
        _ => (hostport.clone(), None),
    };
    p.host = host;
    if port.is_some() {
        p.port = port;
    }
    p.name = p.host.clone();
    p.extra_args = join(&extra);
    if p.forwards.is_empty() {
        bail!("the command has no -L, -R or -D forwards");
    }
    Ok(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_combined_flags_and_jump() {
        let p = parse_command(
            "ssh -NfL 3306:db.internal:3306 -L 127.0.0.1:8080:localhost:80 -D 1080 -J bastion -p 2222 -o ServerAliveInterval=30 deploy@app1",
        )
        .unwrap();
        assert_eq!(p.host, "app1");
        assert_eq!(p.user, "deploy");
        assert_eq!(p.port, Some(2222));
        assert_eq!(p.jump_host, "bastion");
        assert_eq!(p.extra_args, "-o ServerAliveInterval=30");
        assert_eq!(p.forwards.len(), 3);
        assert_eq!(p.forwards[0].target_host, "db.internal");
        assert_eq!(p.forwards[1].listen_address, "127.0.0.1");
        assert_eq!(p.forwards[1].listen_port, 8080);
        assert_eq!(p.forwards[2].kind, ForwardKind::Dynamic);
        assert_eq!(p.forwards[2].listen_port, 1080);
    }

    #[test]
    fn parses_ipv6_and_remote() {
        let p = parse_command("ssh -R [::1]:9000:[fe80::1]:22 -l root ssh://example.com:2200").unwrap();
        assert_eq!(p.user, "root");
        assert_eq!(p.host, "example.com");
        assert_eq!(p.port, Some(2200));
        let f = &p.forwards[0];
        assert_eq!(f.kind, ForwardKind::Remote);
        assert_eq!(f.listen_address, "::1");
        assert_eq!(f.target_host, "fe80::1");
        assert_eq!(forward_spec(f).unwrap(), "[::1]:9000:[fe80::1]:22");
    }

    #[test]
    fn roundtrip_preview() {
        let p = parse_command("autossh -M 0 -N -L 5432:10.0.0.5:5432 -i '~/.ssh/my key' me@bastion").unwrap();
        assert_eq!(p.identity_file, "~/.ssh/my key");
        assert_eq!(preview(&p).unwrap(), "ssh -N -i '~/.ssh/my key' -L 5432:10.0.0.5:5432 me@bastion");
    }

    #[test]
    fn rejects_without_forwards() {
        assert!(parse_command("ssh me@host").is_err());
        assert!(parse_command("ssh -L 3306:db:3306").is_err());
    }
}
