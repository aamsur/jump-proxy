"use strict";

const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

// ---------------------------------------------------------------------------
// Utilities
// ---------------------------------------------------------------------------

const $ = (sel, root = document) => root.querySelector(sel);
const $$ = (sel, root = document) => [...root.querySelectorAll(sel)];

function el(tag, attrs = {}, ...children) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) {
    if (v == null || v === false) continue;
    if (k === "class") e.className = v;
    else if (k === "html") e.innerHTML = v;
    else if (k.startsWith("on")) e.addEventListener(k.slice(2), v);
    else if (k === "dataset") Object.assign(e.dataset, v);
    else if (k === "value") e.value = v;
    else if (k === "checked") e.checked = !!v;
    else e.setAttribute(k, v === true ? "" : v);
  }
  for (const c of children.flat()) {
    if (c == null || c === false) continue;
    e.append(c instanceof Node ? c : document.createTextNode(String(c)));
  }
  return e;
}

function store(key, value) {
  try {
    if (value === undefined) return JSON.parse(localStorage.getItem(key));
    localStorage.setItem(key, JSON.stringify(value));
  } catch {
    return undefined;
  }
}

function errText(e) {
  if (e == null) return "Unknown error";
  if (typeof e === "string") return e;
  return e.message || JSON.stringify(e);
}

function uid() {
  return crypto.randomUUID ? crypto.randomUUID() : Date.now().toString(36) + Math.random().toString(36).slice(2);
}

function debounce(fn, ms) {
  let t;
  return (...a) => {
    clearTimeout(t);
    t = setTimeout(() => fn(...a), ms);
  };
}

function fmtDuration(ms) {
  const s = Math.max(0, Math.floor(ms / 1000));
  if (s < 60) return `${s}s`;
  const m = Math.floor(s / 60);
  if (m < 60) return `${m}m`;
  const h = Math.floor(m / 60);
  if (h < 24) return `${h}h ${m % 60}m`;
  return `${Math.floor(h / 24)}d ${h % 24}h`;
}

function copyText(text) {
  navigator.clipboard?.writeText(text).then(
    () => log("status", `Copied: ${text}`),
    () => log("error", "Could not copy to the clipboard"),
  );
}

const ICON = {
  copy: '<svg viewBox="0 0 24 24"><rect x="8" y="8" width="12" height="12" rx="1.5"/><path d="M16 8V5.5A1.5 1.5 0 0 0 14.5 4h-9A1.5 1.5 0 0 0 4 5.5v9A1.5 1.5 0 0 0 5.5 16H8"/></svg>',
};

// ---------------------------------------------------------------------------
// Message log
// ---------------------------------------------------------------------------

const LOG_LABEL = { status: "Status:", command: "Command:", response: "Response:", error: "Error:" };

function log(kind, text, profile = "") {
  const box = $("#log");
  const atBottom = box.scrollHeight - box.scrollTop - box.clientHeight < 30;
  const t = new Date().toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", second: "2-digit", hour12: false });
  box.append(
    el(
      "div",
      { class: `line ${kind}` },
      el("span", { class: "t" }, t),
      el("span", { class: "k" }, LOG_LABEL[kind] || kind),
      el("span", {}, profile ? el("span", { class: "p" }, `[${profile}]`) : null, text),
    ),
  );
  while (box.childElementCount > 3000) box.firstElementChild.remove();
  if (atBottom) box.scrollTop = box.scrollHeight;
}

// ---------------------------------------------------------------------------
// Popups (menus, context menus) and dialogs
// ---------------------------------------------------------------------------

function closePopups() {
  $("#popup-root").replaceChildren();
  $$(".menu.open").forEach((m) => m.classList.remove("open"));
}

/** items: {label, key?, sub?, action?, disabled?, checked?} | "-" */
function popup(x, y, items) {
  closePopups();
  const box = el("div", { class: "popup" });
  for (const it of items) {
    if (it === "-") {
      box.append(el("div", { class: "sep" }));
      continue;
    }
    const label = it.checked === undefined ? it.label : `${it.checked ? "✓" : "  "} ${it.label}`;
    box.append(
      el(
        "div",
        {
          class: `item${it.disabled ? " disabled" : ""}`,
          onclick: (e) => {
            e.stopPropagation();
            if (it.disabled) return;
            closePopups();
            it.action?.();
          },
        },
        el("span", {}, label),
        it.sub ? el("span", { class: "sub" }, it.sub) : null,
        it.key ? el("span", { class: "key" }, it.key) : null,
      ),
    );
  }
  $("#popup-root").append(box);
  const r = box.getBoundingClientRect();
  box.style.left = `${Math.max(2, Math.min(x, innerWidth - r.width - 4))}px`;
  box.style.top = `${Math.max(2, Math.min(y, innerHeight - r.height - 4))}px`;
  return box;
}

document.addEventListener("mousedown", (e) => {
  if (!e.target.closest(".popup") && !e.target.closest(".menu")) closePopups();
});

/** Returned by a button's value function to keep the dialog open (validation failed). */
const KEEP = Symbol("keep-open");

/**
 * Generic modal; resolves with the clicked button's value (null on Esc).
 * buttons: {label, value, primary?, left?, id?}. `opts.tag` marks the overlay so
 * it can be closed from outside with closeDialog(tag).
 */
function dialog(title, body, buttons, opts = {}) {
  return new Promise((resolve) => {
    const prevFocus = document.activeElement;
    const overlay = el("div", { class: "overlay", dataset: opts.tag ? { tag: opts.tag } : {} });
    const finish = (v) => {
      if (v === KEEP) return;
      overlay.remove();
      document.removeEventListener("keydown", onKey, true);
      prevFocus?.focus?.();
      resolve(v);
    };
    overlay._finish = finish;
    const run = (b) => finish(typeof b.value === "function" ? b.value() : b.value);
    const onKey = (e) => {
      // Stacked dialogs: only the top one reacts.
      if (overlay !== [...document.querySelectorAll(".overlay")].pop()) return;
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        finish(null);
      } else if (e.key === "Enter" && !e.target.matches("textarea, select, button")) {
        const primary = buttons.find((b) => b.primary);
        if (primary) {
          e.preventDefault();
          e.stopPropagation();
          run(primary);
        }
      }
    };
    document.addEventListener("keydown", onKey, true);
    const actions = el(
      "div",
      { class: "actions" },
      buttons.map((b) =>
        el(
          "button",
          { type: "button", class: [b.primary ? "primary" : "", b.left ? "left" : ""].join(" ").trim(), onclick: () => run(b) },
          b.label,
        ),
      ),
    );
    overlay.append(el("div", { class: "dialog", role: "dialog" }, el("h2", {}, title), el("div", { class: "body" }, body), actions));
    ([...document.querySelectorAll(".overlay")].pop() || $("#popup-root")).after(overlay);
    (overlay.querySelector("[autofocus]") || overlay.querySelector("input:not([type=checkbox]):not([type=radio]), select, textarea") || overlay.querySelector("button.primary"))?.focus();
  });
}

function closeDialog(tag, value = null) {
  $(`.overlay[data-tag="${CSS.escape(tag)}"]`)?._finish?.(value);
}

const alertDlg = (title, text) => dialog(title, el("p", {}, text), [{ label: "OK", value: true, primary: true }]);

const confirmDlg = (title, text, ok = "OK") =>
  dialog(title, el("p", {}, text), [
    { label: "Cancel", value: false },
    { label: ok, value: true, primary: true },
  ]).then((v) => v === true);

// ---------------------------------------------------------------------------
// State
// ---------------------------------------------------------------------------

const S = {
  profiles: [],
  /** profile id -> tunnel status from the backend */
  states: {},
  /** profile id -> signature of the config the running tunnel was started with */
  applied: {},
  /** forward id -> "up" | "busy" | "free" */
  ports: {},
  selected: null,
  selectedFwd: null,
  filter: "",
  hosts: [],
};

const profileById = (id) => S.profiles.find((p) => p.id === id);
const selectedProfile = () => profileById(S.selected);
const stateOf = (id) => S.states[id]?.state || "stopped";
const isRunning = (id) => ["connecting", "connected", "reconnecting"].includes(stateOf(id));

function newForward(over = {}) {
  return { id: uid(), enabled: true, kind: "local", listenAddress: "", listenPort: 0, targetHost: "", targetPort: 0, note: "", ...over };
}

function newProfile(over = {}) {
  return {
    id: uid(),
    name: "",
    host: "",
    port: null,
    user: "",
    identityFile: "",
    jumpHost: "",
    extraArgs: "",
    autoReconnect: true,
    autoStart: false,
    forwards: [],
    ...over,
  };
}

/** What a running tunnel depends on; a difference means "restart to apply". */
function signature(p) {
  return JSON.stringify([
    p.host,
    p.port,
    p.user,
    p.identityFile,
    p.jumpHost,
    p.extraArgs,
    p.autoReconnect,
    p.forwards.filter((f) => f.enabled).map((f) => [f.kind, f.listenAddress, f.listenPort, f.targetHost, f.targetPort]),
  ]);
}

let saveChain = Promise.resolve();
function save() {
  if (S.saveBlocked) return saveChain;
  const profiles = structuredClone(S.profiles);
  saveChain = saveChain
    .then(() => invoke("profiles_save", { profiles }))
    .catch((e) => log("error", `Could not save profiles: ${errText(e)}`));
  return saveChain;
}

// ---------------------------------------------------------------------------
// Display helpers
// ---------------------------------------------------------------------------

const KIND = {
  local: { flag: "L", name: "Local", title: "Local forward (-L): a port on this computer reaches a host via the SSH server" },
  remote: { flag: "R", name: "Remote", title: "Remote forward (-R): a port on the SSH server reaches a host via this computer" },
  dynamic: { flag: "D", name: "SOCKS", title: "Dynamic forward (-D): SOCKS5 proxy on this computer, exits at the SSH server" },
};

const hostPart = (h) => (h.includes(":") && !h.startsWith("[") ? `[${h}]` : h);

function listenText(f) {
  return `${hostPart(f.listenAddress?.trim() || "localhost")}:${f.listenPort}`;
}

function targetText(f) {
  return f.kind === "dynamic" ? "any host (SOCKS5)" : `${hostPart(f.targetHost)}:${f.targetPort}`;
}

function destText(p) {
  let s = p.user ? `${p.user}@${p.host}` : p.host || "(no host)";
  if (p.port && p.port !== 22) s += `:${p.port}`;
  if (p.jumpHost) s += ` via ${p.jumpHost}`;
  return s;
}

function stateText(st) {
  if (!st) return "Not connected";
  const age = st.since ? fmtDuration(Date.now() - st.since) : "";
  switch (st.state) {
    case "connected":
      return `Connected for ${age}${st.pid ? ` · pid ${st.pid}` : ""}`;
    case "connecting":
      return "Connecting…";
    case "reconnecting":
      return st.message ? `Reconnecting (attempt ${st.attempt}): ${st.message}` : `Reconnecting (attempt ${st.attempt})…`;
    case "failed":
      return `Failed: ${st.message || "ssh exited"}`;
    default:
      return "Not connected";
  }
}

// ---------------------------------------------------------------------------
// Profile list
// ---------------------------------------------------------------------------

function visibleProfiles() {
  const q = S.filter.trim().toLowerCase();
  if (!q) return S.profiles;
  return S.profiles.filter((p) =>
    [p.name, p.host, p.user, p.jumpHost, ...p.forwards.flatMap((f) => [String(f.listenPort), f.targetHost, f.note])]
      .join(" ")
      .toLowerCase()
      .includes(q),
  );
}

function renderList() {
  const box = $("#profile-list");
  const list = visibleProfiles();
  if (!S.profiles.length) {
    box.replaceChildren(el("div", { class: "placeholder" }, "No profiles yet."));
  } else if (!list.length) {
    box.replaceChildren(el("div", { class: "placeholder" }, "No profile matches the filter."));
  } else {
    box.replaceChildren(
      ...list.map((p) => {
        const on = p.forwards.filter((f) => f.enabled).length;
        return el(
          "div",
          {
            class: `prow${p.id === S.selected ? " sel" : ""}`,
            dataset: { id: p.id },
            title: stateText(S.states[p.id]),
            onmousedown: () => select(p.id),
            ondblclick: () => toggleConnect(p),
            oncontextmenu: (e) => {
              e.preventDefault();
              select(p.id);
              popup(e.clientX, e.clientY, profileMenu(p));
            },
          },
          el("span", { class: `dot ${stateOf(p.id)}` }),
          el("div", { class: "pmain" }, el("div", { class: "pname" }, p.name || p.host || "(unnamed)"), el("div", { class: "psub" }, destText(p))),
          el("span", { class: "count", title: `${on} of ${p.forwards.length} forwards enabled` }, on),
        );
      }),
    );
  }
  const running = S.profiles.filter((p) => isRunning(p.id)).length;
  $("#profiles-status").textContent = `${S.profiles.length} profile${S.profiles.length === 1 ? "" : "s"}${running ? ` · ${running} running` : ""}`;
  updateTray();
}

/** Mirror profiles and their tunnel states in the tray menu. */
const updateTray = debounce(() => {
  const profiles = S.profiles.map((p) => ({ id: p.id, name: p.name || p.host || "(unnamed)", state: stateOf(p.id) }));
  invoke("tray_update", { profiles }).catch((e) => log("error", `Tray: ${errText(e)}`));
}, 150);

function select(id, { fwd = null } = {}) {
  if (S.selected !== id) {
    S.selected = id;
    S.selectedFwd = fwd;
    store("jumpproxy.selected", id);
    renderList();
    renderDetail();
    pollPorts();
  } else if (fwd) {
    S.selectedFwd = fwd;
    renderTable();
  }
  updateToolbar();
}

// ---------------------------------------------------------------------------
// Profile details
// ---------------------------------------------------------------------------

/** The quick-add form lives across re-renders, so typing is never lost. */
let quickAdd;

function renderDetail() {
  const box = $("#detail");
  const p = selectedProfile();
  if (!p) {
    box.replaceChildren(
      el(
        "div",
        { class: "placeholder" },
        S.profiles.length ? "Select a profile on the left." : "Create a profile for an SSH server, then add the ports to forward through it.",
        el(
          "div",
          { class: "btns" },
          el("button", { class: "primary", onclick: () => COMMANDS["new-profile"]() }, "New profile…"),
          el("button", { onclick: () => COMMANDS["import-command"]() }, "Import ssh command…"),
        ),
      ),
    );
    return;
  }
  box.replaceChildren(
    el("div", { class: "dhead", id: "dhead" }),
    el("div", { class: "cmdbar" }, el("code", { id: "cmd" }), el("button", { class: "icon-btn", title: "Copy command", html: ICON.copy, onclick: () => copyText($("#cmd").textContent) })),
    el("div", { class: "block", id: "forwards", tabindex: "0" }),
    quickAdd,
  );
  renderHead();
  renderCmd();
  renderTable();
}

function renderHead() {
  const head = $("#dhead");
  const p = selectedProfile();
  if (!head || !p) return;
  const st = S.states[p.id];
  const state = stateOf(p.id);
  const running = isRunning(p.id);
  const stale = running && S.applied[p.id] && S.applied[p.id] !== signature(p);
  head.replaceChildren(
    el(
      "div",
      { class: "info" },
      el("h1", {}, el("span", { class: `dot ${state}` }), p.name || p.host || "(unnamed)"),
      el("div", { class: "sub" }, destText(p), p.autoStart ? " · connects at startup" : "", p.autoReconnect ? " · auto-reconnect" : ""),
      el("div", { class: `state ${state}` }, stateText(st)),
      stale ? el("div", { class: "state", style: "color: var(--warn)" }, "Settings changed since the tunnel started — restart to apply.") : null,
    ),
    el(
      "div",
      { class: "actions" },
      stale ? el("button", { onclick: () => restart(p) }, "Restart") : null,
      running
        ? el("button", { class: "danger-btn", onclick: () => disconnect(p) }, "Disconnect")
        : el("button", { class: "primary", onclick: () => connect(p) }, "Connect"),
      el("button", { onclick: () => editProfile(p) }, "Edit…"),
    ),
  );
}

let cmdSeq = 0;
async function renderCmd() {
  const p = selectedProfile();
  const code = $("#cmd");
  if (!p || !code) return;
  const seq = ++cmdSeq;
  try {
    const text = await invoke("command_preview", { profile: p });
    if (seq !== cmdSeq) return;
    code.textContent = text;
    code.title = text;
    code.classList.remove("error");
  } catch (e) {
    if (seq !== cmdSeq) return;
    code.textContent = errText(e);
    code.title = "";
    code.classList.add("error");
  }
}

function portCell(p, f) {
  if (!f.enabled) return el("span", { class: "pstate down" }, "disabled");
  if (f.kind === "remote") {
    return stateOf(p.id) === "connected" ? el("span", { class: "pstate up" }, "● on server") : el("span", { class: "pstate down" }, "—");
  }
  const s = S.ports[f.id];
  if (isRunning(p.id)) {
    if (s === "up") return el("span", { class: "pstate up" }, "● listening");
    return el("span", { class: "pstate down" }, "not listening");
  }
  if (s === "up") return el("span", { class: "pstate busy", title: "Another program already listens on this port" }, "⚠ port in use");
  return el("span", { class: "pstate down" }, "—");
}

function renderTable() {
  const box = $("#forwards");
  const p = selectedProfile();
  if (!box || !p) return;
  if (!p.forwards.length) {
    box.replaceChildren(el("div", { class: "placeholder" }, "No forwards yet. Add one below, or import an existing ssh command (Ctrl+I)."));
    return;
  }
  const head = el(
    "tr",
    {},
    el("th", { style: "width:34px", title: "Enabled" }, "On"),
    el("th", { style: "width:56px" }, "Type"),
    el("th", { style: "width:24%" }, "Listen"),
    el("th", { style: "width:26px" }, ""),
    el("th", { style: "width:30%" }, "Target"),
    el("th", {}, "Note"),
    el("th", { style: "width:112px" }, "Status"),
  );
  const rows = p.forwards.map((f) =>
    el(
      "tr",
      {
        class: `${f.id === S.selectedFwd ? "sel" : ""}${f.enabled ? "" : " off"}`,
        dataset: { id: f.id },
        onmousedown: (e) => {
          if (e.target.matches("input")) return;
          S.selectedFwd = f.id;
          $$("#forwards tr.sel").forEach((r) => r.classList.remove("sel"));
          e.currentTarget.classList.add("sel");
        },
        ondblclick: (e) => {
          if (!e.target.matches("input")) editForward(p, f);
        },
        oncontextmenu: (e) => {
          e.preventDefault();
          S.selectedFwd = f.id;
          renderTable();
          popup(e.clientX, e.clientY, forwardMenu(p, f));
        },
      },
      el(
        "td",
        { class: "c" },
        el("input", {
          type: "checkbox",
          checked: f.enabled,
          title: f.enabled ? "Disable this forward" : "Enable this forward",
          onchange: (e) => {
            f.enabled = e.target.checked;
            changed(p);
          },
        }),
      ),
      el("td", {}, el("span", { class: `kind ${f.kind}`, title: KIND[f.kind].title }, `-${KIND[f.kind].flag}`)),
      el("td", { class: "mono", title: f.kind === "remote" ? "Port opened on the SSH server" : "Port opened on this computer" }, listenText(f), f.kind === "remote" ? el("span", { class: "muted" }, " (server)") : null),
      el("td", { class: "arrow" }, "→"),
      el(
        "td",
        { class: "mono", title: f.kind === "local" ? "Reached from the SSH server" : f.kind === "remote" ? "Reached from this computer" : "" },
        targetText(f),
        f.kind === "remote" ? el("span", { class: "muted" }, " (here)") : null,
      ),
      el("td", { title: f.note }, f.note),
      el("td", {}, portCell(p, f)),
    ),
  );
  box.replaceChildren(el("table", { class: "grid" }, el("thead", {}, head), el("tbody", {}, rows)));
}

/** A profile was edited: persist and refresh everything that shows it. */
function changed(p) {
  save();
  renderList();
  if (p.id === S.selected) {
    renderHead();
    renderCmd();
    renderTable();
    pollPorts();
  }
  updateToolbar();
}

function profileMenu(p) {
  const running = isRunning(p.id);
  return [
    running ? { label: "Disconnect", key: "Ctrl+D", action: () => disconnect(p) } : { label: "Connect", key: "Ctrl+Enter", action: () => connect(p) },
    { label: "Restart", key: "Ctrl+R", disabled: !running, action: () => restart(p) },
    "-",
    { label: "Edit…", key: "Ctrl+E", action: () => editProfile(p) },
    { label: "Add forward…", action: () => editForward(p, null) },
    { label: "Duplicate", action: () => duplicateProfile(p) },
    { label: "Copy ssh command", action: async () => copyText(await invoke("command_preview", { profile: p }).catch(errText)) },
    "-",
    { label: "Delete", action: () => deleteProfile(p) },
  ];
}

function forwardMenu(p, f) {
  const addr = f.kind === "remote" ? null : `${f.listenAddress && f.listenAddress !== "0.0.0.0" && f.listenAddress !== "*" ? hostPart(f.listenAddress) : "localhost"}:${f.listenPort}`;
  return [
    { label: "Edit…", action: () => editForward(p, f) },
    { label: f.enabled ? "Disable" : "Enable", action: () => ((f.enabled = !f.enabled), changed(p)) },
    { label: "Duplicate", action: () => editForward(p, { ...structuredClone(f), id: uid(), listenPort: 0 }, { isNew: true }) },
    addr ? { label: `Copy ${addr}`, action: () => copyText(addr) } : null,
    f.kind === "local" && addr ? { label: `Copy http://${addr}/`, action: () => copyText(`http://${addr}/`) } : null,
    "-",
    { label: "Delete", key: "Del", action: () => deleteForward(p, f) },
  ].filter(Boolean);
}

// ---------------------------------------------------------------------------
// Forwards
// ---------------------------------------------------------------------------

/** Is this listen port taken by another forward (same profile = error, other profile = warning)? */
function listenClash(p, f) {
  const side = (k) => (k === "remote" ? "server" : "local");
  const addr = (x) => x.listenAddress?.trim() || "localhost";
  const same = (g) => g.id !== f.id && g.enabled && side(g.kind) === side(f.kind) && g.listenPort === f.listenPort && addr(g) === addr(f);
  if (p.forwards.some(same)) return { error: `Port ${f.listenPort} is already forwarded in this profile.` };
  if (side(f.kind) === "local") {
    const other = S.profiles.find((q) => q.id !== p.id && q.forwards.some(same));
    if (other) return { warn: `Port ${f.listenPort} is also used by profile "${other.name || other.host}"; only one of them can run at a time.` };
  }
  return {};
}

function validPort(v) {
  const n = Number(v);
  return Number.isInteger(n) && n >= 1 && n <= 65535 ? n : null;
}

/**
 * Parse "3306", "3306:db:3306" or "127.0.0.1:3306:db:3306" typed into the
 * quick-add port field. Returns partial forward fields or null.
 */
function parseSpec(text, kind) {
  const parts = [];
  let cur = "";
  let depth = 0;
  for (const c of text.trim()) {
    if (c === "[") depth++;
    else if (c === "]") depth--;
    else if (c === ":" && depth === 0) {
      parts.push(cur);
      cur = "";
    } else cur += c;
  }
  parts.push(cur);
  if (kind === "dynamic") {
    if (parts.length === 1) return { listenPort: validPort(parts[0]) };
    if (parts.length === 2) return { listenAddress: parts[0], listenPort: validPort(parts[1]) };
    return null;
  }
  if (parts.length === 1) return { listenPort: validPort(parts[0]) };
  if (parts.length === 3) return { listenPort: validPort(parts[0]), targetHost: parts[1], targetPort: validPort(parts[2]) };
  if (parts.length === 4) return { listenAddress: parts[0], listenPort: validPort(parts[1]), targetHost: parts[2], targetPort: validPort(parts[3]) };
  return null;
}

function knownTargets() {
  const set = new Set(["localhost"]);
  for (const p of S.profiles) for (const f of p.forwards) if (f.targetHost) set.add(f.targetHost);
  return [...set];
}

function targetDatalist() {
  let dl = $("#target-hosts");
  if (!dl) {
    dl = el("datalist", { id: "target-hosts" });
    document.body.append(dl);
  }
  dl.replaceChildren(...knownTargets().map((h) => el("option", { value: h })));
}

/** Help texts shared by the quick-add row and the forward dialog. */
const FIELD_HELP = {
  local: {
    listen: 'Port on this computer, or a full spec such as "8888:172.1.1.2:8080"',
    target: "Host as seen from the SSH server (empty = localhost, the server itself)",
  },
  remote: {
    listen: 'Port to open on the SSH server, or a full spec such as "9000:localhost:3000"',
    target: "Host as seen from this computer (empty = localhost)",
  },
  dynamic: {
    listen: "SOCKS5 port on this computer",
    target: "",
  },
};
const TARGET_PORT_HELP = "Target port (empty = same as the listen port)";

/** -L / -R / -D picker, the same control in the quick-add row and the dialog. */
function kindPicker(value, onChange) {
  const name = `kind-${uid()}`;
  const box = el(
    "div",
    { class: "kinds", role: "radiogroup" },
    Object.entries(KIND).map(([k, d]) =>
      el("label", { title: d.title }, el("input", { type: "radio", name, value: k, checked: value === k, onchange: () => onChange?.(k) }), `-${d.flag} ${d.name}`),
    ),
  );
  box.get = () => box.querySelector("input:checked").value;
  return box;
}

/**
 * The one set of rules for turning typed values into a forward, used by both
 * the quick-add row and the forward dialog:
 * - the listen port field also takes a full spec: "8888:host:8080",
 *   "addr:8888:host:8080" (for -D: "1080" or "addr:1080");
 * - an empty target host means localhost;
 * - an empty target port means the same port as the listen port.
 * Returns { fwd, warn? } or { error, field }.
 */
function forwardFromInput(base, input, p) {
  const kind = input.kind;
  const spec = parseSpec(input.listenPort, kind);
  if (!spec || !spec.listenPort) {
    return {
      error: kind === "dynamic" ? "Enter a port between 1 and 65535, e.g. 1080." : "Enter a port between 1 and 65535, or a spec such as 8888:172.1.1.2:8080.",
      field: "listenPort",
    };
  }
  const f = {
    ...base,
    kind,
    listenAddress: (spec.listenAddress ?? input.listenAddress ?? "").trim(),
    listenPort: spec.listenPort,
    targetHost: "",
    targetPort: 0,
    note: (input.note ?? "").trim(),
    enabled: input.enabled ?? true,
  };
  if (kind !== "dynamic") {
    if (spec.targetHost !== undefined) {
      // The spec named the target; it wins over the separate fields.
      f.targetHost = spec.targetHost.trim() || "localhost";
      f.targetPort = spec.targetPort;
      if (!f.targetPort) return { error: "The target port in the spec must be between 1 and 65535.", field: "listenPort" };
    } else {
      f.targetHost = (input.targetHost ?? "").trim() || "localhost";
      const tp = String(input.targetPort ?? "").trim();
      f.targetPort = tp ? validPort(tp) : f.listenPort;
      if (!f.targetPort) return { error: "The target port must be between 1 and 65535 (empty = same as the listen port).", field: "targetPort" };
    }
  }
  const clash = listenClash(p, f);
  if (clash.error) return { error: clash.error, field: "listenPort" };
  return { fwd: f, warn: clash.warn };
}

function buildQuickAdd() {
  const v = {};
  const input = (name, attrs) => (v[name] = el("input", { name, spellcheck: "false", autocomplete: "off", ...attrs }));
  const msg = el("div", { class: "qa-msg" });
  const apply = (k) => {
    form.classList.toggle("dynamic", k === "dynamic");
    v.listenPort.title = FIELD_HELP[k].listen;
    v.targetHost.title = FIELD_HELP[k].target;
  };
  const kinds = kindPicker("local", apply);
  const form = el(
    "form",
    { class: "quickadd", autocomplete: "off" },
    el("span", { class: "lbl" }, "Add:"),
    kinds,
    input("listenPort", { placeholder: "port", inputmode: "numeric" }),
    el("span", { class: "lbl target" }, "→"),
    input("targetHost", { class: "target", placeholder: "localhost", list: "target-hosts" }),
    el("span", { class: "lbl target" }, ":"),
    input("targetPort", { class: "target", placeholder: "same", inputmode: "numeric", title: TARGET_PORT_HELP }),
    input("note", { placeholder: "note (optional)" }),
    el("button", { type: "submit", class: "primary" }, "Add"),
    msg,
  );
  apply("local");
  form.addEventListener("input", () => {
    msg.textContent = "";
    for (const x of Object.values(v)) x.classList.remove("invalid");
  });
  form.addEventListener("submit", (e) => {
    e.preventDefault();
    const p = selectedProfile();
    if (!p) return;
    const res = forwardFromInput(
      newForward(),
      { kind: kinds.get(), listenPort: v.listenPort.value, targetHost: v.targetHost.value, targetPort: v.targetPort.value, note: v.note.value },
      p,
    );
    if (res.error) {
      msg.textContent = res.error;
      v[res.field].classList.add("invalid");
      v[res.field].focus();
      return;
    }
    if (res.warn) log("status", res.warn, p.name);
    p.forwards.push(res.fwd);
    S.selectedFwd = res.fwd.id;
    for (const n of ["listenPort", "targetHost", "targetPort", "note"]) v[n].value = "";
    targetDatalist();
    changed(p);
    v.listenPort.focus();
  });
  return form;
}

async function editForward(p, f, { isNew = !f } = {}) {
  const draft = structuredClone(f || newForward());
  targetDatalist();
  const fields = {};
  const input = (name, attrs = {}) => (fields[name] = el("input", { name, spellcheck: "false", autocomplete: "off", ...attrs }));
  const explain = el("div", { class: "explain" });
  const listenLbl = el("label", {});
  const targetLbl = el("label", { class: "target-row" });
  const listenHint = el("div", { class: "hint" });
  const msg = el("div", { class: "hint", style: "color: var(--log-error)" });
  const kinds = kindPicker(draft.kind, () => refresh());
  input("listenAddress", { value: draft.listenAddress, placeholder: "localhost" });
  input("listenPort", { class: "port", value: draft.listenPort || "", placeholder: "port", inputmode: "numeric" });
  input("targetHost", { value: draft.targetHost, placeholder: "localhost", list: "target-hosts" });
  input("targetPort", { class: "port", value: draft.targetPort || "", placeholder: "same", inputmode: "numeric", title: TARGET_PORT_HELP });
  input("note", { value: draft.note, placeholder: "e.g. staging MySQL" });
  const enabled = el("input", { type: "checkbox", checked: draft.enabled });

  const form = el(
    "form",
    { class: "settings", autocomplete: "off", onsubmit: (e) => e.preventDefault() },
    el("label", {}, "Type:"),
    kinds,
    explain,
    listenLbl,
    el("div", { class: "row" }, fields.listenAddress, ":", fields.listenPort),
    listenHint,
    targetLbl,
    el("div", { class: "row target-row" }, fields.targetHost, ":", fields.targetPort),
    el("label", {}, "Note:"),
    fields.note,
    el("label", { class: "check" }, enabled, "Enabled"),
    msg,
  );

  // A spec typed into the port field ("8888:172.1.1.2:8080") is split into
  // the fields when leaving it, so what gets saved is visible first.
  fields.listenPort.addEventListener("change", () => {
    const spec = parseSpec(fields.listenPort.value, kinds.get());
    if (!spec?.listenPort || !fields.listenPort.value.includes(":")) return;
    if (spec.listenAddress !== undefined) fields.listenAddress.value = spec.listenAddress;
    fields.listenPort.value = spec.listenPort;
    if (spec.targetHost !== undefined) fields.targetHost.value = spec.targetHost;
    if (spec.targetPort) fields.targetPort.value = spec.targetPort;
    refresh();
  });

  const server = p.host || "the SSH server";
  const refresh = () => {
    const kind = kinds.get();
    const lp = validPort(fields.listenPort.value) || "PORT";
    const th = fields.targetHost.value.trim() || "localhost";
    const tp = fields.targetPort.value.trim() || lp;
    const la = fields.listenAddress.value.trim() || "localhost";
    fields.listenPort.title = FIELD_HELP[kind].listen;
    fields.targetHost.title = FIELD_HELP[kind].target;
    for (const x of form.querySelectorAll(".target-row")) x.style.display = kind === "dynamic" ? "none" : "";
    explain.replaceChildren();
    if (kind === "local") {
      listenLbl.textContent = "On this computer:";
      targetLbl.textContent = "Target (from server):";
      explain.append(
        el("b", {}, `${la}:${lp}`),
        " on this computer is carried through ",
        el("b", {}, server),
        " to ",
        el("b", {}, `${th}:${tp}`),
        ". The target is resolved by the SSH server: localhost is the server itself, or use any host the server can reach.",
      );
    } else if (kind === "remote") {
      listenLbl.textContent = "On the SSH server:";
      targetLbl.textContent = "Target (from here):";
      explain.append(
        "Port ",
        el("b", {}, lp),
        " on ",
        el("b", {}, server),
        " is carried back to this computer and connects to ",
        el("b", {}, `${th}:${tp}`),
        ". Listening on other than the server's loopback needs GatewayPorts on the server.",
      );
    } else {
      listenLbl.textContent = "SOCKS port here:";
      explain.append("A SOCKS5 proxy on ", el("b", {}, `${la}:${lp}`), ". Programs configured to use it reach any host ", el("b", {}, server), " can reach.");
    }
    const n = validPort(fields.listenPort.value);
    listenHint.textContent =
      kind !== "remote" && n && n < 1024
        ? "Ports below 1024 need root privileges on most systems."
        : "Address empty = localhost only; 0.0.0.0 opens the port to the network. The port field also takes a full spec.";
  };
  form.addEventListener("input", () => {
    msg.textContent = "";
    for (const x of Object.values(fields)) x.classList.remove("invalid");
    refresh();
  });
  refresh();

  const ok = () => {
    const res = forwardFromInput(
      draft,
      {
        kind: kinds.get(),
        listenAddress: fields.listenAddress.value,
        listenPort: fields.listenPort.value,
        targetHost: fields.targetHost.value,
        targetPort: fields.targetPort.value,
        note: fields.note.value,
        enabled: enabled.checked,
      },
      p,
    );
    if (res.error) {
      msg.textContent = res.error;
      fields[res.field].classList.add("invalid");
      fields[res.field].focus();
      return KEEP;
    }
    if (res.warn) log("status", res.warn, p.name);
    return res.fwd;
  };

  const res = await dialog(isNew ? `Add forward to ${p.name || p.host}` : "Edit forward", form, [
    { label: "Cancel", value: null },
    { label: isNew ? "Add" : "Save", primary: true, value: ok },
  ]);
  if (!res) return;
  const i = p.forwards.findIndex((x) => x.id === res.id);
  if (i >= 0) p.forwards[i] = res;
  else p.forwards.push(res);
  S.selectedFwd = res.id;
  changed(p);
}

async function deleteForward(p, f) {
  if (!(await confirmDlg("Delete forward", `Delete the forward ${listenText(f)} → ${targetText(f)}?`, "Delete"))) return;
  p.forwards = p.forwards.filter((x) => x.id !== f.id);
  if (S.selectedFwd === f.id) S.selectedFwd = null;
  changed(p);
}

// ---------------------------------------------------------------------------
// Profiles
// ---------------------------------------------------------------------------

function hostsDatalist() {
  let dl = $("#ssh-hosts");
  if (!dl) {
    dl = el("datalist", { id: "ssh-hosts" });
    document.body.append(dl);
  }
  dl.replaceChildren(
    ...S.hosts.map((h) => el("option", { value: h.alias, label: [h.user && `${h.user}@`, h.hostName || h.alias, h.port && `:${h.port}`].filter(Boolean).join("") })),
  );
}

async function editProfile(p, { isNew = false } = {}) {
  const draft = structuredClone(p);
  hostsDatalist();
  const input = (name, attrs = {}) => el("input", { name, spellcheck: "false", ...attrs });
  const name = input("name", { value: draft.name, placeholder: "e.g. Production DBs", autofocus: true });
  const host = input("host", { value: draft.host, placeholder: "host, IP or ~/.ssh/config alias", list: "ssh-hosts" });
  const port = input("port", { class: "port", value: draft.port || "", placeholder: "22", inputmode: "numeric" });
  const user = input("user", { value: draft.user, placeholder: "default from ssh config" });
  const identity = input("identityFile", { value: draft.identityFile, placeholder: "default keys / ssh-agent" });
  const browse = el("button", { type: "button" }, "Browse…");
  const jump = input("jumpHost", { value: draft.jumpHost, placeholder: "optional, e.g. user@bastion:22" });
  const extra = input("extraArgs", { value: draft.extraArgs, placeholder: "optional, e.g. -o Compression=yes" });
  const autoReconnect = el("input", { type: "checkbox", checked: draft.autoReconnect });
  const autoStart = el("input", { type: "checkbox", checked: draft.autoStart });
  const hostHint = el("div", { class: "hint" });
  const preview = el("code", { class: "preview" });
  const msg = el("div", { class: "hint", style: "color: var(--log-error)" });

  browse.addEventListener("click", async () => {
    const f = await invoke("pick_identity_file").catch((e) => (log("error", errText(e)), null));
    if (f) {
      identity.value = f;
      update();
    }
  });

  const form = el(
    "form",
    { class: "settings", autocomplete: "off", onsubmit: (e) => e.preventDefault() },
    el("label", {}, "Name:"),
    name,
    el("h3", {}, "SSH server"),
    el("label", {}, "Host:"),
    el("div", { class: "row" }, host, "Port:", port),
    hostHint,
    el("label", {}, "User:"),
    user,
    el("label", {}, "Identity file:"),
    el("div", { class: "row" }, identity, browse),
    el("label", {}, "Jump host (-J):"),
    jump,
    el("label", {}, "Extra arguments:"),
    extra,
    el("h3", {}, "Behaviour"),
    el("label", { class: "check" }, autoReconnect, "Reconnect automatically when the connection drops"),
    el("label", { class: "check" }, autoStart, "Connect when JumpProxy starts"),
    el("h3", {}, "Command"),
    el("div", { class: "wide" }, preview),
    msg,
  );

  const read = () => {
    draft.name = name.value.trim();
    draft.host = host.value.trim();
    draft.port = validPort(port.value) || null;
    draft.user = user.value.trim();
    draft.identityFile = identity.value.trim();
    draft.jumpHost = jump.value.trim();
    draft.extraArgs = extra.value.trim();
    draft.autoReconnect = autoReconnect.checked;
    draft.autoStart = autoStart.checked;
  };
  let seq = 0;
  const update = async () => {
    read();
    const alias = S.hosts.find((h) => h.alias === draft.host);
    hostHint.textContent = alias
      ? `From ~/.ssh/config: ${[alias.hostName && `HostName ${alias.hostName}`, alias.user && `User ${alias.user}`, alias.port && `Port ${alias.port}`].filter(Boolean).join(", ") || "alias"}`
      : "Aliases from ~/.ssh/config work here, with all their settings.";
    const mine = ++seq;
    const probe = draft.forwards.some((f) => f.enabled) ? draft : { ...draft, forwards: [newForward({ listenPort: 1, targetHost: "…", targetPort: 1 })] };
    try {
      const text = await invoke("command_preview", { profile: probe });
      if (mine !== seq) return;
      preview.textContent = draft.forwards.some((f) => f.enabled) ? text : text.replace(/-L '?1:…:1'?/, "-L …");
      preview.classList.remove("error");
    } catch (e) {
      if (mine !== seq) return;
      preview.textContent = errText(e);
      preview.classList.add("error");
    }
  };
  const debounced = debounce(update, 120);
  form.addEventListener("input", debounced);
  form.addEventListener("change", debounced);
  update();

  const ok = () => {
    read();
    msg.textContent = "";
    host.classList.remove("invalid");
    port.classList.remove("invalid");
    if (!draft.host) {
      host.classList.add("invalid");
      host.focus();
      msg.textContent = "Enter the SSH server's host name or alias.";
      return KEEP;
    }
    if (port.value.trim() && !validPort(port.value)) {
      port.classList.add("invalid");
      port.focus();
      msg.textContent = "The port must be between 1 and 65535.";
      return KEEP;
    }
    if (!draft.name) draft.name = draft.host;
    return draft;
  };

  const res = await dialog(isNew ? "New profile" : `Edit profile — ${p.name || p.host}`, form, [
    { label: "Cancel", value: null },
    { label: isNew ? "Create" : "Save", primary: true, value: ok },
  ]);
  if (!res) return null;
  const i = S.profiles.findIndex((x) => x.id === res.id);
  if (i >= 0) S.profiles[i] = res;
  else S.profiles.push(res);
  if (isNew) select(res.id);
  changed(res);
  if (isNew && !res.forwards.length) setTimeout(() => quickAdd.querySelector("[name=listenPort]").focus());
  return res;
}

function duplicateProfile(p) {
  const copy = structuredClone(p);
  copy.id = uid();
  copy.name = `${p.name || p.host} (copy)`;
  copy.autoStart = false;
  copy.forwards = copy.forwards.map((f) => ({ ...f, id: uid() }));
  S.profiles.splice(S.profiles.indexOf(p) + 1, 0, copy);
  select(copy.id);
  changed(copy);
}

async function deleteProfile(p) {
  if (!p) return;
  const extra = isRunning(p.id) ? "\nIts tunnel will be disconnected." : "";
  if (!(await confirmDlg("Delete profile", `Delete "${p.name || p.host}" and its ${p.forwards.length} forward(s)?${extra}`, "Delete"))) return;
  if (isRunning(p.id)) await invoke("tunnel_stop", { id: p.id });
  const i = S.profiles.indexOf(p);
  S.profiles.splice(i, 1);
  delete S.applied[p.id];
  const next = S.profiles[Math.min(i, S.profiles.length - 1)];
  S.selected = null;
  select(next?.id || null);
  save();
  renderList();
  renderDetail();
  updateToolbar();
}

// ---------------------------------------------------------------------------
// Import from ssh command lines
// ---------------------------------------------------------------------------

async function importCommand() {
  const area = el("textarea", {
    class: "full mono",
    rows: "6",
    spellcheck: "false",
    placeholder: "ssh -N -L 3306:db.internal:3306 -L 6379:cache:6379 deploy@bastion\nssh -D 1080 me@jumpbox\n\nOne command per line; lines ending in \\ continue on the next.",
  });
  const target = selectedProfile();
  const modeNew = el("input", { type: "radio", name: "mode", value: "new", checked: true });
  const modeAdd = el("input", { type: "radio", name: "mode", value: "add", disabled: !target });
  const out = el("div", { class: "import-preview" });
  let parsed = [];

  const parse = async () => {
    const text = area.value.replace(/\\\r?\n/g, " ");
    const lines = text.split(/\r?\n/).map((l) => l.trim()).filter((l) => l && !l.startsWith("#"));
    const results = await Promise.all(
      lines.map((line) => invoke("parse_ssh_command", { command: line }).then((p) => ({ line, p }), (e) => ({ line, error: errText(e) }))),
    );
    parsed = results.filter((r) => r.p).map((r) => r.p);
    if (!lines.length) {
      out.replaceChildren();
      return;
    }
    const rows = results.flatMap((r) =>
      r.error
        ? [el("tr", {}, el("td", { colspan: "4", class: "err", title: r.line }, `✗ ${r.error}`))]
        : r.p.forwards.map((f, i) =>
            el(
              "tr",
              {},
              el("td", { class: "mono" }, i === 0 ? destText(r.p) : ""),
              el("td", {}, el("span", { class: `kind ${f.kind}` }, `-${KIND[f.kind].flag}`)),
              el("td", { class: "mono" }, listenText(f)),
              el("td", { class: "mono" }, targetText(f)),
            ),
          ),
    );
    const n = parsed.reduce((a, p) => a + p.forwards.length, 0);
    out.replaceChildren(
      el("p", {}, `${parsed.length} command(s), ${n} forward(s) recognised.`),
      el(
        "table",
        { class: "grid" },
        el("thead", {}, el("tr", {}, el("th", { style: "width:34%" }, "Server"), el("th", { style: "width:56px" }, "Type"), el("th", {}, "Listen"), el("th", {}, "Target"))),
        el("tbody", {}, rows),
      ),
    );
  };
  area.addEventListener("input", debounce(parse, 200));

  const body = [
    el("p", {}, "Paste ssh commands that you use today. Their -L, -R and -D forwards, -p, -i, -J, -l and other options are taken over."),
    area,
    el(
      "div",
      { class: "radios" },
      el("label", { class: "check" }, modeNew, "Create a profile per command"),
      el("label", { class: "check", title: target ? "" : "Select a profile first" }, modeAdd, `Add the forwards to "${target?.name || "selected profile"}"`),
    ),
    out,
  ];
  const res = await dialog("Import ssh command", body, [
    { label: "Cancel", value: null },
    { label: "Import", primary: true, value: () => (parsed.length ? (modeAdd.checked ? "add" : "new") : KEEP) },
  ]);
  if (!res) return;
  await parse();
  if (res === "add" && target) {
    let added = 0;
    for (const p of parsed) {
      for (const f of p.forwards) {
        const fw = { ...f, id: uid() };
        if (target.forwards.some((g) => g.kind === fw.kind && g.listenPort === fw.listenPort && (g.listenAddress || "") === (fw.listenAddress || ""))) continue;
        target.forwards.push(fw);
        added++;
      }
    }
    log("status", `Imported ${added} forward(s)`, target.name);
    changed(target);
    return;
  }
  let last = null;
  for (const p of parsed) {
    const prof = newProfile({ ...p, id: uid(), forwards: p.forwards.map((f) => ({ ...f, id: uid() })) });
    S.profiles.push(prof);
    last = prof;
    log("status", `Imported profile with ${prof.forwards.length} forward(s)`, prof.name);
  }
  save();
  if (last) select(last.id);
  renderList();
  renderDetail();
}

// ---------------------------------------------------------------------------
// Tunnels
// ---------------------------------------------------------------------------

async function connect(p) {
  if (!p) return;
  try {
    S.applied[p.id] = signature(p);
    await invoke("tunnel_start", { profile: p });
  } catch (e) {
    delete S.applied[p.id];
    log("error", errText(e), p.name);
    alertDlg("Cannot connect", errText(e));
  }
}

async function disconnect(p) {
  if (p && isRunning(p.id)) await invoke("tunnel_stop", { id: p.id });
}

const restart = (p) => p && connect(p);

function toggleConnect(p) {
  return isRunning(p.id) ? disconnect(p) : connect(p);
}

async function connectAll() {
  for (const p of S.profiles) if (!isRunning(p.id) && p.forwards.some((f) => f.enabled)) await connect(p);
}

function onTunnel(st) {
  const prev = stateOf(st.id);
  if (st.state === "stopped" || st.state === "failed") {
    S.states[st.id] = st.state === "failed" ? st : undefined;
    if (st.state === "stopped") delete S.states[st.id];
    delete S.applied[st.id];
  } else {
    S.states[st.id] = st;
  }
  renderList();
  if (st.id === S.selected) {
    renderHead();
    renderTable();
  }
  updateToolbar();
  updateSummary();
  if (prev !== st.state && st.state === "connected") setTimeout(pollPorts, 300);
}

/** Who listens on the selected profile's local ports. */
let polling = false;
async function pollPorts() {
  const p = selectedProfile();
  if (!p || polling) return;
  polling = true;
  try {
    const checks = p.forwards
      .filter((f) => f.enabled && f.kind !== "remote" && f.listenPort)
      .map(async (f) => {
        const busy = await invoke("port_in_use", { address: f.listenAddress || "", port: f.listenPort }).catch(() => false);
        return [f.id, busy ? "up" : "free"];
      });
    const res = await Promise.all(checks);
    let diff = false;
    for (const [id, s] of res) {
      if (S.ports[id] !== s) diff = true;
      S.ports[id] = s;
    }
    if (diff && p.id === S.selected) renderTable();
  } finally {
    polling = false;
  }
}

// ---------------------------------------------------------------------------
// Password / passphrase / host key prompts from ssh
// ---------------------------------------------------------------------------

let askChain = Promise.resolve();
function onAskpass(req) {
  askChain = askChain.then(async () => {
    const p = profileById(req.profile);
    const who = p ? p.name || p.host : "ssh";
    let answer = null;
    if (req.kind === "confirm") {
      const v = await dialog(
        `${who}: confirm`,
        el("p", { class: "mono" }, req.prompt.trim()),
        [
          { label: "No", value: "no" },
          { label: "Yes", value: "yes", primary: true },
        ],
        { tag: `ask-${req.id}` },
      );
      answer = v;
    } else {
      const inp = el("input", { class: "full", type: req.kind === "secret" ? "password" : "text", spellcheck: "false", autofocus: true });
      answer = await dialog(
        req.kind === "secret" ? `${who}: authentication` : who,
        [el("p", {}, req.prompt.trim()), inp],
        [
          { label: "Cancel", value: null },
          { label: "OK", value: () => inp.value, primary: true },
        ],
        { tag: `ask-${req.id}` },
      );
    }
    await invoke("askpass_answer", { id: req.id, answer: answer ?? null }).catch(() => {});
  });
}

// ---------------------------------------------------------------------------
// Toolbar, status bar
// ---------------------------------------------------------------------------

function updateToolbar() {
  const p = selectedProfile();
  const running = p && isRunning(p.id);
  const set = (cmd, on) => {
    const b = $(`[data-cmd="${cmd}"]`);
    if (b) b.disabled = !on;
  };
  set("edit-profile", !!p);
  set("delete-profile", !!p);
  set("connect", p && !running);
  set("disconnect", running);
  set("restart", running);
  set("disconnect-all", S.profiles.some((x) => isRunning(x.id)));
}

function updateSummary() {
  const up = S.profiles.filter((p) => stateOf(p.id) === "connected");
  const busy = S.profiles.filter((p) => ["connecting", "reconnecting"].includes(stateOf(p.id))).length;
  const failed = S.profiles.filter((p) => stateOf(p.id) === "failed").length;
  const fwds = up.reduce((a, p) => a + p.forwards.filter((f) => f.enabled).length, 0);
  const parts = [];
  parts.push(up.length ? `${up.length} tunnel${up.length === 1 ? "" : "s"} up · ${fwds} forward${fwds === 1 ? "" : "s"} active` : "No tunnels running");
  if (busy) parts.push(`${busy} connecting`);
  if (failed) parts.push(`${failed} failed`);
  $("#tunnel-summary").textContent = parts.join(" · ");
}

// ---------------------------------------------------------------------------
// Layout, theme
// ---------------------------------------------------------------------------

function bindSplitters() {
  for (const sp of $$(".splitter")) {
    sp.addEventListener("pointerdown", (e) => {
      e.preventDefault();
      const vertical = sp.classList.contains("v");
      const invert = sp.dataset.invert === "1";
      const ref = invert ? sp.nextElementSibling : sp.previousElementSibling;
      const sizeOf = (x) => (vertical ? x.getBoundingClientRect().width : x.getBoundingClientRect().height);
      const host = vertical ? $("#main") : document.documentElement;
      const start = vertical ? e.clientX : e.clientY;
      const base = sizeOf(ref);
      sp.setPointerCapture(e.pointerId);
      sp.classList.add("drag");
      const move = (ev) => {
        const d = (vertical ? ev.clientX : ev.clientY) - start;
        host.style.setProperty(sp.dataset.var, `${Math.max(vertical ? 180 : 40, base + (invert ? -d : d))}px`);
      };
      const up = () => {
        sp.classList.remove("drag");
        sp.removeEventListener("pointermove", move);
        sp.removeEventListener("pointerup", up);
        saveLayout();
      };
      sp.addEventListener("pointermove", move);
      sp.addEventListener("pointerup", up);
    });
  }
}

const VIEW = { log: true };

function applyView() {
  $("#app").classList.toggle("no-log", !VIEW.log);
  $('[data-cmd="toggle-log"]').classList.toggle("on", VIEW.log);
  saveLayout();
}

function saveLayout() {
  store("jumpproxy.layout", {
    logH: document.documentElement.style.getPropertyValue("--log-h"),
    leftW: $("#main").style.getPropertyValue("--left-w"),
    view: VIEW,
    theme: document.documentElement.dataset.theme || "",
  });
}

function loadLayout() {
  const l = store("jumpproxy.layout");
  if (!l) return;
  if (l.logH) document.documentElement.style.setProperty("--log-h", l.logH);
  if (l.leftW) $("#main").style.setProperty("--left-w", l.leftW);
  Object.assign(VIEW, l.view || {});
  if (l.theme) document.documentElement.dataset.theme = l.theme;
}

function setTheme(t) {
  if (t) document.documentElement.dataset.theme = t;
  else delete document.documentElement.dataset.theme;
  saveLayout();
}

// ---------------------------------------------------------------------------
// Commands, menus, keyboard
// ---------------------------------------------------------------------------

async function quit() {
  const n = S.profiles.filter((p) => isRunning(p.id)).length;
  if (n && !(await confirmDlg("Quit JumpProxy", `${n} tunnel${n === 1 ? " is" : "s are"} still running. Quit and close ${n === 1 ? "it" : "them"}?`, "Quit"))) return;
  await invoke("quit");
}

/** File > Settings: which ssh program the tunnels run. */
async function showSettings() {
  let report;
  try {
    report = await invoke("settings_get");
  } catch (e) {
    log("error", errText(e));
    return;
  }
  const draft = structuredClone(report.settings);
  const windows = report.candidates.some((c) => c.choice === "git");
  const custom = el("input", {
    name: "sshPath",
    spellcheck: "false",
    value: draft.sshPath,
    placeholder: windows ? "C:\\path\\to\\ssh.exe" : "/usr/local/bin/ssh",
  });
  const browse = el("button", { type: "button" }, "Browse…");
  const detail = (c) => {
    if (c.choice === "auto") return windows ? "Git for Windows first; Windows OpenSSH when the Windows ssh-agent is running" : "ssh on PATH";
    if (c.choice === "custom") return "";
    return c.path || "not found";
  };
  const choices = el(
    "div",
    { class: "choices" },
    report.candidates.map((c) =>
      el(
        "label",
        { class: "check" },
        el("input", { type: "radio", name: "sshProgram", value: c.choice, checked: c.choice === draft.sshProgram }),
        c.label,
        detail(c) && el("span", { class: "path" }, detail(c)),
      ),
    ),
  );
  const inUse = el("code", { class: "preview" });
  const why = el("div", { class: "hint" });
  const msg = el("div", { class: "hint", style: "color: var(--log-error)" });
  const form = el(
    "form",
    { class: "settings", autocomplete: "off", onsubmit: (e) => e.preventDefault() },
    el("h3", {}, "SSH program"),
    el("label", {}, "Use:"),
    choices,
    el("label", {}, "Custom program:"),
    el("div", { class: "row" }, custom, browse),
    el("h3", {}, "In use"),
    el("div", { class: "wide" }, inUse),
    why,
    msg,
  );

  const read = () => {
    draft.sshProgram = form.querySelector("input[name=sshProgram]:checked")?.value || "auto";
    draft.sshPath = custom.value.trim();
    custom.disabled = browse.disabled = draft.sshProgram !== "custom";
  };
  let seq = 0;
  const update = async () => {
    read();
    msg.textContent = "";
    const mine = ++seq;
    const r = await invoke("settings_check", { settings: draft }).catch((e) => ({ resolved: { path: "", reason: "", error: errText(e) }, version: "" }));
    if (mine !== seq) return;
    report = r;
    const { path, reason, error } = r.resolved;
    inUse.textContent = error || [path, r.version || "(ssh -V gave no answer)"].join("\n");
    inUse.classList.toggle("error", !!error);
    why.textContent = error ? "" : reason;
  };
  browse.addEventListener("click", async () => {
    const f = await invoke("pick_program").catch((e) => (log("error", errText(e)), null));
    if (f) {
      custom.value = f;
      update();
    }
  });
  const debounced = debounce(update, 150);
  form.addEventListener("input", debounced);
  form.addEventListener("change", debounced);
  await update();

  const ok = () => {
    read();
    if (draft.sshProgram === "custom" && !draft.sshPath) {
      msg.textContent = "Choose the ssh program, or select another option.";
      custom.focus();
      return KEEP;
    }
    return draft;
  };
  const res = await dialog("Settings", form, [
    { label: "Cancel", value: null },
    { label: "Save", primary: true, value: ok },
  ]);
  if (!res) return;
  try {
    const saved = await invoke("settings_save", { settings: res });
    const { path, error } = saved.resolved;
    const running = S.profiles.some((p) => isRunning(p.id));
    log(error ? "error" : "status", error || `ssh program: ${path}${running ? " (used by tunnels started from now on)" : ""}`);
  } catch (e) {
    log("error", `Cannot save settings: ${errText(e)}`);
  }
}

async function showAbout() {
  const info = await invoke("app_info").catch(() => ({ version: "?", sshVersion: "", configPath: "" }));
  return dialog(
    "About JumpProxy",
    [
      el("p", { class: "about-version" }, `JumpProxy ${info.version}`),
      el("p", {}, "Manage SSH port forwards (-L, -R, -D) per server, and run them with your own OpenSSH client, ~/.ssh/config, keys and ssh-agent."),
      el("p", {}, `OpenSSH: ${info.sshVersion || "not found"}${info.sshPath ? `\n${info.sshPath}` : ""}`),
      el("p", {}, `Profiles are stored in:\n${info.configPath}`),
    ],
    [{ label: "OK", value: true, primary: true }],
  );
}

const COMMANDS = {
  "new-profile": () => editProfile(newProfile(), { isNew: true }),
  "import-command": importCommand,
  "edit-profile": () => selectedProfile() && editProfile(selectedProfile()),
  "delete-profile": () => deleteProfile(selectedProfile()),
  "duplicate-profile": () => selectedProfile() && duplicateProfile(selectedProfile()),
  "add-forward": () => selectedProfile() && editForward(selectedProfile(), null),
  connect: () => connect(selectedProfile()),
  disconnect: () => disconnect(selectedProfile()),
  restart: () => selectedProfile() && isRunning(S.selected) && restart(selectedProfile()),
  "connect-all": connectAll,
  "disconnect-all": () => invoke("tunnel_stop_all"),
  "toggle-log": () => {
    VIEW.log = !VIEW.log;
    applyView();
  },
  "clear-log": () => $("#log").replaceChildren(),
  about: showAbout,
  settings: showSettings,
  quit,
};

const MENUS = {
  file: () => [
    { label: "New profile…", key: "Ctrl+N", action: COMMANDS["new-profile"] },
    { label: "Import ssh command…", key: "Ctrl+I", action: COMMANDS["import-command"] },
    "-",
    { label: "Settings…", key: "Ctrl+,", action: COMMANDS.settings },
    "-",
    { label: "Quit", key: "Ctrl+Q", action: quit },
  ],
  tunnel: () => {
    const p = selectedProfile();
    const running = p && isRunning(p.id);
    return [
      { label: "Connect", key: "Ctrl+Enter", disabled: !p || running, action: COMMANDS.connect },
      { label: "Disconnect", key: "Ctrl+D", disabled: !running, action: COMMANDS.disconnect },
      { label: "Restart", key: "Ctrl+R", disabled: !running, action: COMMANDS.restart },
      "-",
      { label: "Connect all", action: COMMANDS["connect-all"] },
      { label: "Disconnect all", action: COMMANDS["disconnect-all"] },
      "-",
      { label: "Add forward…", key: "Ctrl+Shift+N", disabled: !p, action: COMMANDS["add-forward"] },
      { label: "Edit profile…", key: "Ctrl+E", disabled: !p, action: COMMANDS["edit-profile"] },
      { label: "Duplicate profile", disabled: !p, action: COMMANDS["duplicate-profile"] },
      { label: "Delete profile", disabled: !p, action: COMMANDS["delete-profile"] },
    ];
  },
  view: () => {
    const theme = document.documentElement.dataset.theme || "";
    return [
      { label: "Message log", checked: VIEW.log, action: COMMANDS["toggle-log"] },
      { label: "Clear message log", action: COMMANDS["clear-log"] },
      "-",
      { label: "System theme", checked: theme === "", action: () => setTheme("") },
      { label: "Light theme", checked: theme === "light", action: () => setTheme("light") },
      { label: "Dark theme", checked: theme === "dark", action: () => setTheme("dark") },
    ];
  },
  help: () => [{ label: "About JumpProxy", action: showAbout }],
};

function moveSelection(delta) {
  const list = visibleProfiles();
  if (!list.length) return;
  const i = list.findIndex((p) => p.id === S.selected);
  const next = list[Math.max(0, Math.min(list.length - 1, i < 0 ? 0 : i + delta))];
  select(next.id);
  $(`.prow[data-id="${CSS.escape(next.id)}"]`)?.scrollIntoView({ block: "nearest" });
}

function moveFwdSelection(delta) {
  const p = selectedProfile();
  if (!p?.forwards.length) return;
  const i = p.forwards.findIndex((f) => f.id === S.selectedFwd);
  const next = p.forwards[Math.max(0, Math.min(p.forwards.length - 1, i < 0 ? 0 : i + delta))];
  S.selectedFwd = next.id;
  renderTable();
  $(`#forwards tr[data-id="${CSS.escape(next.id)}"]`)?.scrollIntoView({ block: "nearest" });
}

function bindChrome() {
  $("#toolbar").addEventListener("click", (e) => {
    const b = e.target.closest("[data-cmd]");
    if (b && !b.disabled) COMMANDS[b.dataset.cmd]?.();
  });
  for (const m of $$(".menu")) {
    const open = () => {
      const r = m.getBoundingClientRect();
      popup(r.left, r.bottom, MENUS[m.dataset.menu]());
      m.classList.add("open");
    };
    m.addEventListener("mousedown", (e) => {
      e.preventDefault();
      m.classList.contains("open") ? closePopups() : open();
    });
    m.addEventListener("mouseenter", () => {
      if ($(".menu.open") && !m.classList.contains("open")) open();
    });
  }
  $("#filter").addEventListener("input", (e) => {
    S.filter = e.target.value;
    renderList();
  });
  $("#filter").addEventListener("keydown", (e) => {
    if (e.key === "Escape") {
      e.target.value = "";
      S.filter = "";
      renderList();
    } else if (e.key === "ArrowDown") {
      e.preventDefault();
      $("#profile-list").focus();
    }
  });
  $("#profile-list").addEventListener("keydown", (e) => {
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      moveSelection(e.key === "ArrowDown" ? 1 : -1);
    } else if (e.key === "Enter" && !e.ctrlKey) {
      e.preventDefault();
      const p = selectedProfile();
      if (p) toggleConnect(p);
    } else if (e.key === "Delete") {
      e.preventDefault();
      deleteProfile(selectedProfile());
    }
  });
  $("#detail").addEventListener("keydown", (e) => {
    if (!e.target.closest("#forwards")) return;
    const p = selectedProfile();
    const f = p?.forwards.find((x) => x.id === S.selectedFwd);
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      moveFwdSelection(e.key === "ArrowDown" ? 1 : -1);
    } else if (f && e.key === "Delete") {
      e.preventDefault();
      deleteForward(p, f);
    } else if (f && e.key === "Enter") {
      e.preventDefault();
      editForward(p, f);
    } else if (f && e.key === " ") {
      e.preventDefault();
      f.enabled = !f.enabled;
      changed(p);
    }
  });
  document.addEventListener("keydown", (e) => {
    if ($(".overlay")) return;
    const k = e.key.toLowerCase();
    const cmd = (name) => {
      e.preventDefault();
      COMMANDS[name]();
    };
    if (e.ctrlKey && e.shiftKey && k === "n") cmd("add-forward");
    else if (e.ctrlKey && k === "n") cmd("new-profile");
    else if (e.ctrlKey && k === "i") cmd("import-command");
    else if (e.ctrlKey && k === "e") cmd("edit-profile");
    else if (e.ctrlKey && k === "enter") cmd("connect");
    else if (e.ctrlKey && k === "d") cmd("disconnect");
    else if (e.ctrlKey && k === "r") cmd("restart");
    else if (e.ctrlKey && k === "q") cmd("quit");
    else if (e.ctrlKey && k === ",") cmd("settings");
    else if (e.ctrlKey && k === "f") {
      e.preventDefault();
      $("#filter").focus();
    } else if (e.key === "Escape") closePopups();
  });
  // Suppress the webview's own context menu outside text fields.
  document.addEventListener("contextmenu", (e) => {
    if (!e.target.closest("input, textarea")) e.preventDefault();
  });
}

// ---------------------------------------------------------------------------
// Startup
// ---------------------------------------------------------------------------

async function init() {
  loadLayout();
  bindSplitters();
  bindChrome();
  applyView();
  quickAdd = buildQuickAdd();

  await listen("log", (e) => {
    const p = profileById(e.payload.profile) || S.profiles.find((x) => x.name === e.payload.profile);
    log(e.payload.kind, e.payload.text, p ? p.name || p.host : e.payload.profile);
  });
  await listen("tunnel", (e) => onTunnel(e.payload));
  await listen("askpass", (e) => onAskpass(e.payload));
  await listen("askpass-cancel", (e) => closeDialog(`ask-${e.payload}`));
  await listen("quit-requested", () => quit());
  await listen("tray-toggle", (e) => {
    const p = profileById(e.payload);
    if (p) toggleConnect(p);
    else updateTray(); // stale menu: redraw it
  });
  let toldTray = false;
  await listen("hidden-to-tray", () => {
    if (!toldTray) log("status", "Window closed; tunnels keep running. Use the tray icon to show the window or quit.");
    toldTray = true;
  });

  try {
    S.profiles = await invoke("profiles_load");
  } catch (e) {
    log("error", `Could not load profiles: ${errText(e)}`);
    alertDlg("Could not load profiles", `${errText(e)}\n\nChanges will not be saved over the damaged file until you fix or remove it.`);
    // Keep the broken file intact: don't save anything this session.
    S.saveBlocked = true;
  }
  for (const st of await invoke("tunnel_states")) {
    S.states[st.id] = st;
    const p = profileById(st.id);
    if (p) S.applied[st.id] = signature(p);
  }
  S.hosts = await invoke("ssh_hosts").catch(() => []);
  targetDatalist();

  const last = store("jumpproxy.selected");
  S.selected = profileById(last) ? last : S.profiles[0]?.id || null;
  renderList();
  renderDetail();
  updateToolbar();
  updateSummary();
  pollPorts();

  invoke("app_info").then((i) => {
    $("#ssh-version").textContent = i.sshVersion;
    log("status", `JumpProxy ${i.version} · ${i.sshVersion}`);
  });

  // Live bits: "connected for …" and which local ports listen.
  setInterval(() => {
    if (isRunning(S.selected) && !$(".overlay")) renderHead();
  }, 15000);
  setInterval(pollPorts, 3000);

  for (const p of S.profiles) {
    if (p.autoStart && !isRunning(p.id) && p.forwards.some((f) => f.enabled)) connect(p);
  }
  $("#profile-list").focus();
}

window.jumpproxy = { S, invoke, showSettings, connect, disconnect, editProfile, editForward, importCommand, select, newProfile, changed };

init().catch((e) => log("error", `Startup failed: ${errText(e)}`));
