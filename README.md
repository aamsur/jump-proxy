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
enable, disable, add and connect with a click. Runs on Linux, Windows and macOS.

## Screenshots

Profiles on the left, the selected profile's forward rules on the right, with
the equivalent ssh command above them:

![Main window](docs/screenshots/main.png)

Editing a profile:

![Edit profile dialog](docs/screenshots/edit-profile.png)

## Install

Download the package for your system from the
[Releases](https://github.com/aamsur/jump-proxy/releases) page:

| System | File |
| --- | --- |
| Windows 10/11 (x64) | `jump-proxy_<version>_windows-x64-setup.exe` |
| Windows, offline PC | `jump-proxy_<version>_windows-x64-setup-full.exe` (includes the WebView2 runtime) |
| macOS (Intel and Apple Silicon) | `jump-proxy_<version>_macos-universal.dmg` |
| Debian, Ubuntu 22.04+ | `jump-proxy_<version>_amd64.deb` (`sudo apt install ./jump-proxy_*.deb`) |
| Fedora, RHEL, openSUSE | `jump-proxy-<version>-1.x86_64.rpm` |
| Other Linux | `jump-proxy_<version>_amd64.AppImage` |

The app needs an OpenSSH client. Linux and macOS have one. On Windows either
of these works, and the app finds them without changes to `PATH`:

- the ssh of [Git for Windows](https://git-scm.com/download/win), or
- the optional feature "OpenSSH Client" (Settings > System > Optional
  features), installed by default on current Windows versions.

The Windows and macOS packages are not signed with a paid certificate:

- **Windows**: if SmartScreen stops the installer, choose *More info* > *Run
  anyway*.
- **macOS**: the first time, open the app, then allow it under System Settings
  > Privacy & Security > *Open Anyway*. Or run
  `xattr -dr com.apple.quarantine /Applications/JumpProxy.app`.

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
- **Settings > SSH program**: which ssh to run (see below), with the path and
  version in use.
- Connect at startup, connect/disconnect all, copy the equivalent ssh command,
  message log, light/dark theme.

## How it works

The app runs your own OpenSSH client, so `~/.ssh/config`, `ssh-agent`,
`ProxyJump`, `known_hosts` and your keys behave exactly as on the command line.
Every tunnel also gets
`-T -o ExitOnForwardFailure=yes -o ServerAliveInterval=15 -o ServerAliveCountMax=3 -o ConnectTimeout=15 -o LogLevel=VERBOSE`.

Which ssh (File > Settings, `Ctrl+,`):

- **Automatic** (default):
  - Linux and macOS: `ssh` on `PATH`.
  - Windows:
    1. Git for Windows' ssh (`<Git>\usr\bin\ssh.exe`), which has the newer
       OpenSSH. The Git folder is found from the registry, from `git.exe` on
       `PATH`, or in the default install folders.
    2. Otherwise Windows OpenSSH (`System32\OpenSSH\ssh.exe`).

    Exception: while the Windows ssh-agent is running (the
    `openssh-ssh-agent` pipe, also served by 1Password and Bitwarden),
    Windows OpenSSH is used, because Git's ssh cannot reach that agent.
- **Git for Windows** or **Windows OpenSSH** (Windows only): always that one.
- **Custom**: any program, e.g. a Homebrew ssh on macOS.

The choice is stored in `settings.json` next to `profiles.json`, and applies to
tunnels started after saving.

The ssh processes run without a terminal or console window and are stopped
when the app exits; on Linux also when it crashes (`PR_SET_PDEATHSIG`).

When ssh needs an answer it starts the app binary again as its askpass helper,
which asks the running app over a private channel:

- Linux and macOS: a Unix socket (mode 600) in `$XDG_RUNTIME_DIR` or the temp
  folder.
- Windows: a TCP port on 127.0.0.1.

Each request must carry a random token that only the app's own ssh processes
receive.

Profiles are stored in `profiles.json` in the app's config folder:

- Linux: `~/.config/app.jump-proxy.client/`
- macOS: `~/Library/Application Support/app.jump-proxy.client/`
- Windows: `%APPDATA%\app.jump-proxy.client\`

On first start, profiles saved under the app's earlier name
(`app.ssh-forwarder.client`) are copied over; the old file is kept.

## Build and run

Requirements:

- **Debian/Ubuntu**: Rust, `libwebkit2gtk-4.1-dev`, `libgtk-3-dev`,
  `librsvg2-dev`, `libssl-dev`, `build-essential`, and OpenSSH ≥ 8.4. The tray
  icon loads `libayatana-appindicator3` (or `libappindicator3`) at runtime; on
  GNOME it needs the AppIndicator extension (enabled by default on Ubuntu).
- **Windows**: Rust with the MSVC toolchain (Visual Studio Build Tools) and the
  WebView2 runtime (part of Windows 11).
- **macOS**: Rust and the Xcode command line tools.

```sh
cargo run                                 # debug build
cargo build --release --features custom-protocol
cargo test                                # command-line parser/builder tests
```

`.cargo/config.toml` (not committed) can move the target dir off a full
partition, e.g. `target-dir = "/var/tmp/jump-proxy-target"`.

Debug builds accept `JUMP_PROXY_SELFTEST=<file.js>`, which runs a UI test
script inside the real window; it reports through the `selftest_report` command.

## Release

`.github/workflows/release.yml` builds the installers on GitHub Actions, one
job per system:

- **Windows** (`windows-latest`): the NSIS `setup.exe`, plus `setup-full.exe`
  with the WebView2 runtime inside.
- **macOS** (`macos-latest`): one universal `.dmg` for Intel and Apple Silicon,
  ad-hoc signed.
- **Linux** (`ubuntu-22.04`, so the packages run on 22.04 and newer):
  `.rpm` and `.AppImage` from the Tauri bundler, and the `.deb` from
  `cargo deb` with the third-party license notices.

It runs when:

- **A GitHub Release is published** (tag `v1.2.3`): everything is built with
  version `1.2.3`, which also shows in Help > About, and attached to the
  release.
- **Run workflow** (manual): built with the `Cargo.toml` version and kept as
  workflow artifacts only.

The installers locally, on each system (needs `cargo install tauri-cli`):

```sh
cargo tauri build --features custom-protocol --bundles nsis --config '{"bundle":{"active":true}}'   # Windows
cargo tauri build --features custom-protocol --bundles dmg --config '{"bundle":{"active":true}}'    # macOS
```

The `.deb` locally (needs `cargo install cargo-deb cargo-about`):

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
src/askpass.rs    SSH_ASKPASS helper and its local socket server
src/sshbin.rs     Which ssh program to run (Settings, Windows detection)
src/sshconfig.rs  Host aliases from ~/.ssh/config (with Include)
src/tray.rs       Tray icon and menu
icons/            app icon (PNG, .ico for Windows, .icns for macOS)
packaging/        .desktop entry, cargo-about license notice config
.github/          release workflow (Windows, macOS and Linux installers)
docs/screenshots/ README screenshots
ui/               index.html, style.css, app.js
```
