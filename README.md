# JumpProxy

A desktop app for SSH port forwarding. Set up your tunnels once, save them, and let the app remember the flags.

## Your problem

```sh
ssh -N -L 3306:db.internal:3306 -L 6379:127.0.0.1:6379 -L 8080:10.0.0.7:80 -D 1080 -J bastion deploy@app1
```

You learn it. You use it. You forget it. Next week you're digging through shell history, wondering which port went where.

## The solution

Turn that one long line into a setup you can read at a glance:

| What you want    | Local port | Goes to                   |
| ---------------- | ---------- | ------------------------- |
| MySQL            | 3306       | `db.internal:3306`        |
| Redis            | 6379       | `127.0.0.1:6379` on `app1` |
| Internal web app | 8080       | `10.0.0.7:80`             |
| SOCKS proxy      | 1080       | Anywhere `app1` can reach |

**Server:** `deploy@app1`, via `bastion` or any VMs

Name it, save it, and connect when you need it.

With jump proxy, you keep **profiles**: one SSH server with a list of forward rules that you can
enable, disable, add and connect with a click.

## Screenshots

Profiles on the left, the selected profile's forward rules on the right, with
the equivalent ssh command above them:

![Main window](docs/screenshots/main.png)

Editing a profile:

![Edit profile dialog](docs/screenshots/edit-profile.png)

## Features

- Profiles per SSH server: host (or `~/.ssh/config` alias), port, user,
  identity file, jump host (`-J`), extra ssh arguments.
- Forward rules: `-L` local, `-R` remote, `-D` SOCKS, each with an enable box
  and a note. The quick-add row accepts `3306`, `3306:db:3306` or
  `127.0.0.1:3306:db:3306`; an empty target means `localhost` and the same port.
- **Import ssh command**: paste the commands you use today (one per line); their
  forwards and options become profiles, or are added to the selected one.
- One supervised `ssh -N` process per connected profile, with live state,
  "listening" status per local port, and a warning when a port is already taken.
- Auto-reconnect with backoff (2 s … 30 s). Errors that retrying cannot fix
  (bad credentials, port in use) stop the tunnel instead.
- Password, key passphrase and unknown-host-key questions come up as dialogs
  (via `SSH_ASKPASS`), so keys with passphrases and first connections work.
- System tray: closing the window while tunnels run keeps them running in the
  tray; the tray menu shows every profile as a checkbox to connect/disconnect,
  plus Show, Disconnect all and Quit. Without a tray (no AppIndicator support)
  closing asks before quitting instead.
- Connect at startup, connect/disconnect all, copy the equivalent ssh command,
  message log, light/dark theme.

## How it works

The app runs your own OpenSSH client (`ssh` on `PATH`), so `~/.ssh/config`,
`ssh-agent`, `ProxyJump`, `known_hosts` and your keys behave exactly as on the
command line. Every tunnel also gets
`-T -o ExitOnForwardFailure=yes -o ServerAliveInterval=15 -o ServerAliveCountMax=3 -o ConnectTimeout=15 -o LogLevel=VERBOSE`.

The ssh processes run in their own session (no controlling terminal) and are
killed when the app exits (Linux: `PR_SET_PDEATHSIG`). When ssh needs an
answer it starts the app binary again as its askpass helper, which asks the
running app over a private Unix socket in `$XDG_RUNTIME_DIR`.

Profiles are stored in `~/.config/app.jump-proxy.client/profiles.json`.
On first start, profiles saved under the app's earlier name
(`~/.config/app.ssh-forwarder.client/`) are copied over; the old file is kept.

## Build and run

Requirements (Debian/Ubuntu): Rust, `libwebkit2gtk-4.1-dev`, `libgtk-3-dev`,
`librsvg2-dev`, `libssl-dev`, `build-essential`, and OpenSSH ≥ 8.4. The tray
icon loads `libayatana-appindicator3` (or `libappindicator3`) at runtime; on
GNOME it needs the AppIndicator extension (enabled by default on Ubuntu).

```sh
cargo run                                 # debug build
cargo build --release --features custom-protocol
cargo test                                # command-line parser/builder tests
```

`.cargo/config.toml` (not committed) can move the target dir off a full
partition, e.g. `target-dir = "/var/tmp/jump-proxy-target"`.

Debug builds accept `JUMP_PROXY_SELFTEST=<file.js>`, which runs a UI test
script inside the real window; it reports through the `selftest_report` command.

## Release (.deb)

`.github/workflows/release.yml` builds a Debian package on Ubuntu 22.04 (so it
installs on 22.04 and newer):

- **Publishing a GitHub Release** (tag `v1.2.3`) builds the `.deb` with version
  `1.2.3`, embeds that version in Help > About, and attaches the package to the
  release.
- **Run workflow** (manual) builds it with the `Cargo.toml` version and keeps it
  as a workflow artifact only.

The same steps locally (needs `cargo install cargo-deb cargo-about`):

```sh
cargo build --release --locked --features custom-protocol
cargo about generate -c packaging/about.toml packaging/about.hbs -o target/release/THIRD-PARTY-LICENSES.html
cargo deb --no-build
sudo apt install ./target/debian/jump-proxy_*.deb
```

With the local `.cargo/config.toml`, `target/` is the configured target dir
(e.g. `/var/tmp/jump-proxy-target`).

## Layout

```
src/main.rs       Tauri commands, profile storage, window/close handling
src/tunnel.rs     ssh process supervisor (states, reconnect, log)
src/sshcmd.rs     profile -> ssh arguments, ssh command line -> profile
src/askpass.rs    SSH_ASKPASS helper and its Unix-socket server
src/sshconfig.rs  Host aliases from ~/.ssh/config (with Include)
src/tray.rs       Tray icon and menu
packaging/        .desktop entry, cargo-about license notice config
.github/          release workflow (.deb)
docs/screenshots/ README screenshots
ui/               index.html, style.css, app.js
```
