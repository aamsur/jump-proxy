//! Saved tunnel profiles: one SSH server with any number of forward rules.

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ForwardKind {
    /// `-L`: listen on this machine, connect from the SSH server.
    #[default]
    Local,
    /// `-R`: listen on the SSH server, connect from this machine.
    Remote,
    /// `-D`: SOCKS proxy on this machine, connections go out from the SSH server.
    Dynamic,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase")]
pub struct Forward {
    pub id: String,
    pub enabled: bool,
    pub kind: ForwardKind,
    /// Address the listening side binds to; empty = ssh's default (loopback).
    pub listen_address: String,
    pub listen_port: u16,
    /// Destination host/port (unused for dynamic forwards).
    pub target_host: String,
    pub target_port: u16,
    pub note: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase")]
pub struct Profile {
    pub id: String,
    pub name: String,
    /// Host name, IP, or a `Host` alias from ~/.ssh/config.
    pub host: String,
    pub port: Option<u16>,
    pub user: String,
    pub identity_file: String,
    /// `-J` jump host(s), comma separated.
    pub jump_host: String,
    /// Extra ssh arguments, shell syntax (e.g. `-o Compression=yes -C`).
    pub extra_args: String,
    pub auto_reconnect: bool,
    /// Connect automatically when the app starts.
    pub auto_start: bool,
    pub forwards: Vec<Forward>,
}

#[derive(Serialize, Deserialize, Debug, Default)]
#[serde(default)]
pub struct Store {
    pub version: u32,
    pub profiles: Vec<Profile>,
}
