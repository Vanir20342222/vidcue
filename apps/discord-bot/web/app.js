// Vidcue dashboard. Renders from /api/*; live updates arrive as server-sent events.
// Server text is only ever placed with textContent (never innerHTML).

const ICONS = {
  play: "M8 5v14l11-7z",
  pause: "M6 19h4V5H6v14zm8-14v14h4V5h-4z",
  next: "M6 18l8.5-6L6 6v12zM16 6v12h2V6h-2z",
  prev: "M6 6h2v12H6zm3.5 6l8.5 6V6z",
  stop: "M6 6h12v12H6z",
  shuffle: "M10.59 9.17L5.41 4 4 5.41l5.17 5.17 1.42-1.41zM14.5 4l2.04 2.04L4 18.59 5.41 20 17.96 7.46 20 9.5V4h-5.5zm.33 9.41l-1.41 1.41 3.13 3.13L14.5 20H20v-5.5l-2.04 2.04-3.13-3.13z",
  repeat: "M7 7h10v3l4-4-4-4v3H5v6h2V7zm10 10H7v-3l-4 4 4 4v-3h12v-6h-2v4z",
  repeatOne: "M7 7h10v3l4-4-4-4v3H5v6h2V7zm10 10H7v-3l-4 4 4 4v-3h12v-6h-2v4zm-4-2V9h-1l-2 1v1h1.5v4H13z",
  infinity: "M18.6 6.62c-1.44 0-2.8.56-3.77 1.53L12 10.66 10.48 12h.01L7.8 14.39c-.64.64-1.49.99-2.4.99-1.87 0-3.39-1.51-3.39-3.38S3.53 8.62 5.4 8.62c.91 0 1.76.35 2.44 1.03l1.13 1 1.51-1.34L9.22 8.2C8.2 7.18 6.84 6.62 5.4 6.62 2.42 6.62 0 9.04 0 12s2.42 5.38 5.4 5.38c1.44 0 2.8-.56 3.77-1.53l2.83-2.5.01.01L13.52 12h-.01l2.69-2.39c.64-.64 1.49-.99 2.4-.99 1.87 0 3.39 1.51 3.39 3.38s-1.52 3.38-3.39 3.38c-.9 0-1.76-.35-2.44-1.03l-1.14-1.01-1.51 1.34 1.27 1.12c1.02 1.01 2.37 1.57 3.82 1.57 2.98 0 5.4-2.41 5.4-5.38s-2.42-5.37-5.4-5.37z",
  volume: "M3 9v6h4l5 5V4L7 9H3zm13.5 3c0-1.77-1.02-3.29-2.5-4.03v8.05c1.48-.73 2.5-2.25 2.5-4.02zM14 3.23v2.06c2.89.86 5 3.54 5 6.71s-2.11 5.85-5 6.71v2.06c4.01-.91 7-4.49 7-8.77s-2.99-7.86-7-8.77z",
  note: "M12 3v10.55c-.59-.34-1.27-.55-2-.55-2.21 0-4 1.79-4 4s1.79 4 4 4 4-1.79 4-4V7h4V3h-6z",
  search: "M15.5 14h-.79l-.28-.27A6.47 6.47 0 0016 9.5 6.5 6.5 0 109.5 16c1.61 0 3.09-.59 4.23-1.57l.27.28v.79l5 4.99L20.49 19l-4.99-5zm-6 0C7.01 14 5 11.99 5 9.5S7.01 5 9.5 5 14 7.01 14 9.5 11.99 14 9.5 14z",
  library: "M20 2H8c-1.1 0-2 .9-2 2v12c0 1.1.9 2 2 2h12c1.1 0 2-.9 2-2V4c0-1.1-.9-2-2-2zm-2 5h-3v5.5a2.5 2.5 0 01-5 0 2.5 2.5 0 012.5-2.5c.57 0 1.08.19 1.5.51V5h4v2zM4 6H2v14c0 1.1.9 2 2 2h14v-2H4V6z",
  settings: "M19.14 12.94c.04-.3.06-.61.06-.94 0-.32-.02-.64-.07-.94l2.03-1.58a.49.49 0 00.12-.61l-1.92-3.32a.49.49 0 00-.59-.22l-2.39.96c-.5-.38-1.03-.7-1.62-.94l-.36-2.54a.48.48 0 00-.48-.41h-3.84c-.24 0-.43.17-.47.41l-.36 2.54c-.59.24-1.13.57-1.62.94l-2.39-.96a.49.49 0 00-.59.22L2.74 8.87c-.12.21-.08.47.12.61l2.03 1.58c-.05.3-.09.63-.09.94s.02.64.07.94l-2.03 1.58a.49.49 0 00-.12.61l1.92 3.32c.12.22.37.29.59.22l2.39-.96c.5.38 1.03.7 1.62.94l.36 2.54c.05.24.24.41.48.41h3.84c.24 0 .44-.17.47-.41l.36-2.54c.59-.24 1.13-.56 1.62-.94l2.39.96c.22.08.47 0 .59-.22l1.92-3.32c.12-.22.07-.47-.12-.61l-2.01-1.58zM12 15.6a3.6 3.6 0 110-7.2 3.6 3.6 0 010 7.2z",
  add: "M19 13h-6v6h-2v-6H5v-2h6V5h2v6h6v2z",
  playNext: "M3 6h12v2H3zm0 4h12v2H3zm0 4h8v2H3zm13 0v-3l5 4-5 4v-3z",
  close: "M19 6.41L17.59 5 12 10.59 6.41 5 5 6.41 10.59 12 5 17.59 6.41 19 12 13.41 17.59 19 19 17.59 13.41 12z",
  up: "M7.41 15.41L12 10.83l4.59 4.58L18 14l-6-6-6 6z",
  down: "M7.41 8.59L12 13.17l4.59-4.58L18 10l-6 6-6-6z",
  upload: "M9 16h6v-6h4l-7-7-7 7h4zm-4 2h14v2H5z",
  logout: "M17 7l-1.41 1.41L18.17 11H8v2h10.17l-2.58 2.58L17 17l5-5zM4 5h8V3H4c-1.1 0-2 .9-2 2v14c0 1.1.9 2 2 2h8v-2H4V5z",
  headset: "M12 1a9 9 0 00-9 9v7c0 1.66 1.34 3 3 3h3v-8H5v-2c0-3.87 3.13-7 7-7s7 3.13 7 7v2h-4v8h3c1.66 0 3-1.34 3-3v-7a9 9 0 00-9-9z",
  swap: "M16 17.01V10h-2v7.01h-3L15 21l4-3.99h-3zM9 3L5 6.99h3V14h2V6.99h3L9 3z",
  playlist: "M15 6H3v2h12V6zm0 4H3v2h12v-2zM3 16h8v-2H3v2zM17 6v8.18c-.31-.11-.65-.18-1-.18-1.66 0-3 1.34-3 3s1.34 3 3 3 3-1.34 3-3V8h3V6h-5z",
  save: "M17 3H5a2 2 0 00-2 2v14a2 2 0 002 2h14a2 2 0 002-2V7l-4-4zm-5 16a3 3 0 110-6 3 3 0 010 6zm3-10H5V5h10v4z",
  edit: "M3 17.25V21h3.75L17.81 9.94l-3.75-3.75L3 17.25zM20.71 7.04a1 1 0 000-1.41l-2.34-2.34a1 1 0 00-1.41 0l-1.83 1.83 3.75 3.75 1.83-1.83z",
  drag: "M3 15h18v-2H3v2zm0 4h18v-2H3v2zm0-8h18V9H3v2zm0-6v2h18V5H3z",
  trash: "M6 19c0 1.1.9 2 2 2h8c1.1 0 2-.9 2-2V7H6v12zM19 4h-3.5l-1-1h-5l-1 1H5v2h14V4z",
  back: "M20 11H7.83l5.59-5.59L12 4l-8 8 8 8 1.41-1.41L7.83 13H20v-2z",
  link: "M3.9 12a3.1 3.1 0 013.1-3.1h4V7H7a5 5 0 000 10h4v-1.9H7A3.1 3.1 0 013.9 12zM8 13h8v-2H8v2zm9-6h-4v1.9h4a3.1 3.1 0 010 6.2h-4V17h4a5 5 0 000-10z",
  stats: "M5 9.2h3V19H5V9.2zM10.6 5h2.8v14h-2.8V5zm5.6 8H19v6h-2.8v-6z",
  sync: "M12 4V1L8 5l4 4V6c3.31 0 6 2.69 6 6 0 1.01-.25 1.97-.7 2.8l1.46 1.46A7.93 7.93 0 0020 12c0-4.42-3.58-8-8-8zm0 14c-3.31 0-6-2.69-6-6 0-1.01.25-1.97.7-2.8L5.24 7.74A7.93 7.93 0 004 12c0 4.42 3.58 8 8 8v3l4-4-4-4v3z",
};

const S = { me: null, csrf: null, guild: null, tab: "player", data: null, recv: 0, es: null, view: null };
const $ = (sel, root = document) => root.querySelector(sel);

function icon(name) {
  const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  svg.setAttribute("viewBox", "0 0 24 24");
  svg.setAttribute("class", "i");
  svg.setAttribute("aria-hidden", "true");
  const path = document.createElementNS("http://www.w3.org/2000/svg", "path");
  path.setAttribute("d", ICONS[name] || "");
  svg.append(path);
  return svg;
}

// h("div.cls", {attrs, on: {click}}, children...)
function h(spec, attrs = {}, ...children) {
  const [tag, ...classes] = spec.split(".");
  const el = document.createElement(tag || "div");
  if (classes.length) el.className = classes.join(" ");
  for (const [k, v] of Object.entries(attrs || {})) {
    if (v === undefined || v === null || v === false) continue;
    if (k === "on") for (const [ev, fn] of Object.entries(v)) el.addEventListener(ev, fn);
    else if (k === "text") el.textContent = v;
    else if (k in el && typeof v !== "string") el[k] = v;
    else el.setAttribute(k, v === true ? "" : v);
  }
  for (const c of children.flat()) if (c !== null && c !== undefined && c !== false) el.append(c);
  return el;
}

function fill(el, ...children) {
  el.replaceChildren(...children.flat().filter((c) => c !== null && c !== undefined && c !== false));
  return el;
}

function iconBtn(name, title, onClick, extra = {}) {
  return h("button.icon-btn" + (extra.cls ? "." + extra.cls : ""), { type: "button", title, "aria-label": title, disabled: extra.disabled, on: { click: onClick } }, icon(name));
}

function fmt(ms) {
  if (ms == null || !isFinite(ms)) return "–:––";
  const s = Math.max(0, Math.floor(ms / 1000));
  const hh = Math.floor(s / 3600), mm = Math.floor((s % 3600) / 60), ss = s % 60;
  return (hh ? hh + ":" + String(mm).padStart(2, "0") : mm) + ":" + String(ss).padStart(2, "0");
}

// "42 min" / "1 h 20 min" for playlist lengths.
function dur(ms) {
  const m = Math.round((ms || 0) / 60000);
  return m >= 60 ? `${Math.floor(m / 60)} h ${m % 60} min` : `${m} min`;
}

let toastTimer = 0;
function toast(text, err = false) {
  if (!text) return;
  const el = $("#toast");
  el.textContent = text.replace(/\*\*/g, "").replace(/\\(.)/g, "$1");
  el.className = "show" + (err ? " err" : "");
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => (el.className = ""), 3200);
}

async function api(path, opts = {}) {
  const init = { credentials: "same-origin", headers: {} };
  if (opts.method) init.method = opts.method;
  if (opts.json !== undefined) {
    init.method = init.method || "POST";
    init.headers["Content-Type"] = "application/json";
    init.body = JSON.stringify(opts.json);
  }
  if (init.method && init.method !== "GET") init.headers["X-CSRF-Token"] = S.csrf || "";
  const res = await fetch(path, init);
  let body = null;
  try { body = await res.json(); } catch { /* empty */ }
  if (!res.ok) {
    const err = new Error((body && body.error) || "Something went wrong.");
    err.status = res.status;
    throw err;
  }
  return body;
}

async function act(action, value) {
  try {
    const r = await api(`/api/g/${S.guild}/op`, { json: { action, value } });
    if (r && r.text && !["pause", "resume", "volume", "seek"].includes(action)) toast(r.text);
  } catch (e) { toast(e.message, true); }
}

async function enqueue(query, position = "end", source) {
  try {
    const r = await api(`/api/g/${S.guild}/enqueue`, { json: { query, position, source } });
    toast(r.text || "Added.");
  } catch (e) { toast(e.message, true); }
}

function guildIcon(g, cls = "guild-icon") {
  const box = h("div." + cls);
  if (g.icon) box.append(h("img", { src: `https://cdn.discordapp.com/icons/${g.id}/${g.icon}.png?size=128`, alt: "" }));
  else box.textContent = (g.name || "?").trim().charAt(0).toUpperCase();
  return box;
}

function avatar(user) {
  if (user.avatar) return h("img.avatar", { src: `https://cdn.discordapp.com/avatars/${user.id}/${user.avatar}.png?size=64`, alt: user.name, title: user.name });
  return h("div.avatar", { title: user.name, text: (user.name || "?").charAt(0).toUpperCase() });
}

// Artwork with a fallback chain (a large URL may not exist for every video).
function art(urls, cls, eager) {
  const list = (Array.isArray(urls) ? urls : [urls]).filter(Boolean);
  if (!list.length) return h("div." + cls + ".ph", {}, icon("note"));
  const img = h("img." + cls, { src: list[0], alt: "", loading: eager ? "eager" : "lazy", referrerpolicy: "no-referrer", decoding: "async" });
  let i = 0;
  img.addEventListener("error", () => {
    i += 1;
    if (i < list.length) img.src = list[i];
    else img.replaceWith(h("div." + cls + ".ph", {}, icon("note")));
  });
  return img;
}

function setWash(url) {
  $("#wash").style.backgroundImage = url ? `url("${url.replace(/"/g, "")}")` : "";
}

// ---------- routing ----------

function parsePath() {
  const m = location.pathname.match(/^\/g\/(\d+)(?:\/(\w+))?\/?$/);
  return m ? { guild: m[1], tab: m[2] || "player" } : { guild: null, tab: null };
}

function go(path) {
  if (location.pathname !== path) history.pushState({}, "", path);
  route();
}

window.addEventListener("popstate", route);
document.addEventListener("click", (e) => {
  const a = e.target.closest("a[data-nav]");
  if (a && !e.ctrlKey && !e.metaKey && e.button === 0) { e.preventDefault(); go(a.getAttribute("href")); }
});

async function route() {
  const app = $("#app");
  if (!S.me) {
    try {
      const me = await api("/api/me");
      S.me = me.user; S.csrf = me.csrf; S.guilds = me.guilds;
    } catch (e) {
      if (e.status === 401) return landing(app);
      app.replaceChildren(h("main.center", {}, h("div.msg.err", {}, h("p", { text: e.message }), h("button.btn", { on: { click: () => location.reload() } }, "Retry"))));
      return;
    }
  }
  const { guild, tab } = parsePath();
  if (!guild) {
    if (S.guilds.length === 1) return go(`/g/${S.guilds[0].id}`);
    return picker(app);
  }
  if (guild !== S.guild) await openGuild(guild);
  if (!S.data) return;
  S.tab = ["player", "search", "library", "playlists", "stats", "settings"].includes(tab) ? tab : "player";
  if (S.tab !== "playlists") S.openPlaylist = null;
  renderShell();
}

function landing(app) {
  const next = encodeURIComponent(location.pathname === "/" ? "/" : location.pathname);
  app.replaceChildren(
    h("main.center", {}, h("div.hero-card", {},
      h("img.logo", { src: "/static/icon.svg", alt: "" }),
      h("h1", { text: "Vidcue" }),
      h("a.btn.primary", { href: `/login?next=${next}` }, icon("headset"), "Log in with Discord"),
    )),
  );
}

function picker(app) {
  closeEvents();
  S.guild = null; S.data = null; setWash(null);
  const tiles = S.guilds.map((g) => h("a.guild-tile", { href: `/g/${g.id}`, "data-nav": "" }, guildIcon(g), h("div", { text: g.name })));
  app.replaceChildren(
    h("main.center", {}, h("div.hero-card", {},
      h("img.logo", { src: "/static/icon.svg", alt: "" }),
      tiles.length ? h("div.picker", {}, tiles)
        : h("div.msg", {}, h("p", { text: "You are not in a server that uses this bot." }), logoutButton(true)),
    )),
  );
}

function logoutButton(wide) {
  const run = async () => {
    try { await api("/logout", { method: "POST" }); } catch { /* ignore */ }
    location.href = "/";
  };
  return wide ? h("button.btn", { type: "button", on: { click: run } }, icon("logout"), "Log out") : iconBtn("logout", "Log out", run);
}

// ---------- guild ----------

async function openGuild(id) {
  closeEvents();
  S.guild = id; S.data = null;
  try {
    const d = await api(`/api/g/${id}/state`);
    S.csrf = d.csrf || S.csrf;
    applyData(d, false);
  } catch (e) {
    S.guild = null;
    const app = $("#app");
    app.replaceChildren(h("main.center", {}, h("div.msg.err", {}, h("p", { text: e.status === 404 ? "This server is not available." : e.message }), h("a.btn", { href: "/", "data-nav": "" }, "Back"))));
    return;
  }
  const es = new EventSource(`/api/g/${id}/events`);
  es.addEventListener("state", (ev) => { try { applyData(JSON.parse(ev.data), true); } catch { /* ignore */ } });
  S.es = es;
}

function closeEvents() { if (S.es) { S.es.close(); S.es = null; } }

function applyData(d, live) {
  S.data = d; S.recv = performance.now();
  if (live) updateLive();
}

// Parts are rebuilt only when their content changes, so an update every few seconds does not
// reload 200 thumbnails or reset a slider while someone drags it.
const keys = {};
function changed(part, value) {
  const k = JSON.stringify(value);
  if (keys[part] === k) return false;
  keys[part] = k;
  return true;
}

function position() {
  const p = S.data && S.data.player;
  if (!p || !p.now) return 0;
  let pos = p.position_ms || 0;
  if (!p.paused && !p.loading) pos += performance.now() - S.recv;
  return p.duration_ms ? Math.min(pos, p.duration_ms) : pos;
}

function renderShell() {
  const d = S.data;
  const tabs = [["player", "note", "Now playing"], ["search", "search", "Search"], ["library", "library", "Library"], ["playlists", "playlist", "Playlists"], ["stats", "stats", "Stats"], ["settings", "settings", "Settings"]];
  const sidebar = h("nav.sidebar", { "aria-label": "Sections" },
    h("a.side-guild", { href: "/", "data-nav": "", title: d.guild.name }, guildIcon(d.guild)),
    ...tabs.map(([t, ic, label]) =>
      h("a.icon-btn" + (S.tab === t ? ".active" : ""), { href: `/g/${S.guild}${t === "player" ? "" : "/" + t}`, "data-nav": "", title: label, "aria-label": label }, icon(ic))),
    h("div.spacer"),
    avatar(S.me),
    h("div.logout", {}, logoutButton(false)),
  );
  const main = h("main.view");
  S.view = { main };
  ({ player: viewPlayer, search: viewSearch, library: viewLibrary, playlists: viewPlaylists, stats: viewStats, settings: viewSettings })[S.tab](main);
  $("#app").replaceChildren(h("div.shell", {}, sidebar, main), capsule());
  for (const k of Object.keys(keys)) delete keys[k];
  updateLive();
}

// ---------- player view ----------

function viewPlayer(main) {
  main.append(h("section.np", { id: "np" }), h("div.section-head", {}, h("h2", { id: "qhead", text: "Up next" }), h("div.head-acts", { id: "qactions" })), h("div.list", { id: "queue" }));
}

function largeArt(e) {
  return [e.artwork_large, e.artwork];
}

function extraControls(p, me) {
  const vol = h("input.vol", { type: "range", min: "0", max: "200", value: String(p.volume), disabled: !me.dj, "aria-label": "Volume" });
  vol.addEventListener("change", () => act("volume", +vol.value));
  const loopIcon = p.loop === "track" ? "repeatOne" : "repeat";
  const nextLoop = { off: "queue", queue: "track", track: "off" }[p.loop] || "off";
  return h("div.np-extra", {},
    iconBtn(loopIcon, `Loop: ${p.loop}`, () => act("loop", nextLoop), { cls: p.loop !== "off" ? "on" : "", disabled: !me.dj }),
    iconBtn("infinity", p.autoplay ? "Autoplay on" : "Autoplay off", () => act("autoplay", !p.autoplay), { cls: p.autoplay ? "on" : "", disabled: !me.dj }),
    iconBtn("stop", "Stop", () => act("stop"), { disabled: !me.dj || !p.now }),
    h("span.vol-wrap", {}, icon("volume"), vol));
}

function renderNowPlaying() {
  const box = $("#np");
  if (!box) return;
  const d = S.data, p = d.player, now = p.now, me = d.me;
  const { position_ms, ...rest } = p;
  if (!changed("np", [rest, me, Math.round(position_ms / 5000)])) return;
  if (!now) {
    fill(box,
      h("div.np-art.ph", {}, icon("note")),
      h("div.np-meta", {},
        h("h1.np-title", { text: "Nothing playing" }),
        h("div.chips", {},
          p.connected ? h("span.chip", {}, icon("headset"), p.channel || "Voice") : null,
          me.voice ? h("span.chip", {}, "You: " + me.voice) : null),
        h("div.np-actions", {},
          h("a.btn.primary", { href: `/g/${S.guild}/search`, "data-nav": "" }, icon("search"), "Find music"),
          !p.connected && me.can_add ? h("button.btn", { type: "button", on: { click: () => act("join") } }, icon("headset"), "Join") : null),
      ),
    );
    return;
  }
  const seek = h("input", { type: "range", min: "0", max: String(p.duration_ms || 0), value: String(position()), disabled: !me.dj || p.live || !p.duration_ms, "aria-label": "Position" });
  seek.addEventListener("change", () => act("seek", String(Math.floor(seek.value / 1000))));
  seek.addEventListener("input", () => { seek.dataset.drag = "1"; $("#np-pos").textContent = fmt(+seek.value); });
  seek.addEventListener("change", () => delete seek.dataset.drag);
  fill(box,
    art(largeArt(now), "np-art", true),
    h("div.np-meta", {},
      h("div.chips", {},
        p.live ? h("span.chip.live", { text: "LIVE" }) : null,
        p.channel ? h("span.chip", {}, icon("headset"), p.channel) : null,
        now.autoplay ? h("span.chip", {}, icon("infinity"), "Autoplay") : now.requester ? h("span.chip", { text: now.requester }) : null),
      h("h1.np-title", { text: now.title }),
      now.artist ? h("div.np-artist", { text: now.artist }) : null,
      h("div.progress", {}, h("span", { id: "np-pos", text: fmt(position()) }), seek, h("span", { text: p.live ? "LIVE" : fmt(p.duration_ms) })),
      p.votes ? h("div.chips", {}, h("span.chip", { text: `Skip votes ${p.votes}/${p.votes_needed}` })) : null,
      extraControls(p, me),
    ),
  );
  box.querySelector("input[type=range]").id = "np-seek";
}

function renderQueue() {
  const list = $("#queue");
  if (!list) return;
  const d = S.data, me = d.me;
  if (S.dragging) return; // redrawn when the drag ends
  if (!changed("queue", [d.queue, me.dj, d.player.autoplay])) return;
  const head = $("#qhead");
  if (head) head.textContent = d.queue.length ? `Up next · ${d.queue.length}` : "Up next";
  fill($("#qactions"),
    d.queue.length || d.player.now ? iconBtn("save", "Save as playlist", saveQueue) : null,
    me.dj && d.queue.length > 1 ? iconBtn("shuffle", "Shuffle", () => act("shuffle")) : null,
    d.queue.length ? iconBtn("close", me.dj ? "Clear queue" : "Remove my songs", () => act("clear", me.dj ? "upcoming" : "mine")) : null,
  );
  if (!d.queue.length) {
    fill(list, h("div.empty-note", {}, icon(d.player.autoplay ? "infinity" : "note"), d.player.autoplay ? "Autoplay continues when the queue ends." : "The queue is empty."));
    return;
  }
  const rows = document.createDocumentFragment();
  for (const [i, e] of d.queue.entries()) {
    const handle = me.dj ? h("button.drag", { type: "button", title: "Drag to move", "aria-label": "Drag to move" }, icon("drag")) : null;
    const el = h("div.row" + (me.dj ? ".dj" : ""), { "data-pos": String(i) },
      handle,
      art(e.artwork, "thumb"),
      h("div.t", {}, h("div.t1", { text: e.title }), h("div.t2", { text: [e.artist, fmt(e.duration_ms), e.autoplay ? "Autoplay" : e.requester].filter(Boolean).join(" · ") })),
      h("div.acts", {},
        me.dj && i > 0 ? iconBtn("playNext", "Play next", () => act("move", [e.index, d.queue[0].index]), { cls: "move" }) : null,
        iconBtn("close", "Remove", () => act("remove", e.index)),
      ),
    );
    if (handle) handle.addEventListener("pointerdown", (ev) => startDrag(ev, el, list));
    rows.append(el);
  }
  list.replaceChildren(rows);
}

// Drag a queue row by its handle (mouse and touch). The other rows slide apart to show
// where it lands; dropping sends one move.
function startDrag(ev, el, list) {
  if (ev.button !== 0) return;
  ev.preventDefault();
  const rows = [...list.children];
  const from = rows.indexOf(el);
  const rects = rows.map((r) => r.getBoundingClientRect());
  const height = rects[from].height + 2;
  const startY = ev.clientY;
  let to = from;
  S.dragging = true;
  el.classList.add("dragging");
  list.classList.add("sorting");
  const handle = ev.currentTarget;
  handle.setPointerCapture(ev.pointerId);
  const move = (e) => {
    const dy = e.clientY - startY;
    el.style.transform = `translateY(${dy}px)`;
    const centre = rects[from].top + rects[from].height / 2 + dy;
    to = from;
    for (let i = 0; i < rects.length; i++) {
      const mid = rects[i].top + rects[i].height / 2;
      if (i < from && centre < mid) { to = i; break; }
      if (i > from && centre > mid) to = i;
    }
    rows.forEach((r, i) => {
      if (r === el) return;
      const shift = from < to && i > from && i <= to ? -height : to < from && i >= to && i < from ? height : 0;
      r.style.transform = shift ? `translateY(${shift}px)` : "";
    });
    // Keep the dragged row in view near the window edges.
    if (e.clientY < 80) window.scrollBy(0, -12);
    else if (e.clientY > innerHeight - 120) window.scrollBy(0, 12);
  };
  const end = () => {
    handle.removeEventListener("pointermove", move);
    handle.removeEventListener("pointerup", end);
    handle.removeEventListener("pointercancel", end);
    rows.forEach((r) => { r.style.transform = ""; });
    el.classList.remove("dragging");
    list.classList.remove("sorting");
    S.dragging = false;
    const q = S.data.queue;
    if (to !== from && q[from] && q[to]) {
      // The queue removes, then inserts at the target's position (1-based), which is where
      // the row we dropped on was. Show the new order at once; the server's update follows.
      const base = q[0].index, src = q[from].index, dest = q[to].index;
      const [moved] = q.splice(from, 1);
      q.splice(to, 0, moved);
      q.forEach((e, i) => { e.index = base + i; });
      act("move", [src, dest]);
    }
    delete keys.queue;
    renderQueue();
  };
  handle.addEventListener("pointermove", move);
  handle.addEventListener("pointerup", end);
  handle.addEventListener("pointercancel", end);
}

async function saveQueue() {
  const name = await askText("Save queue as playlist", "Playlist name");
  if (!name) return;
  try {
    const r = await api(`/api/g/${S.guild}/playlists`, { json: { name, from: "queue" } });
    toast(r.text);
  } catch (e) { toast(e.message, true); }
}

// A small in-page dialog for one line of text; resolves to the text or null.
function askText(title, placeholder, value = "") {
  return new Promise((resolve) => {
    const input = h("input", { type: "text", placeholder, value, maxlength: "500", "aria-label": placeholder });
    const close = (result) => { overlay.remove(); resolve(result); };
    const submit = () => { const v = input.value.trim(); if (v) close(v); };
    const overlay = h("div.modal-bg", { on: { click: (e) => { if (e.target === overlay) close(null); } } },
      h("form.modal", { on: { submit: (e) => { e.preventDefault(); submit(); } } },
        h("h3", { text: title }), input,
        h("div.form-actions", {},
          h("button.btn", { type: "button", on: { click: () => close(null) } }, "Cancel"),
          h("button.btn.primary", { type: "submit" }, "OK"))));
    overlay.addEventListener("keydown", (e) => { if (e.key === "Escape") close(null); });
    document.body.append(overlay);
    input.focus();
  });
}

// ---------- capsule ----------

function capsule() {
  return h("div.capsule", { id: "capsule" });
}

function renderCapsule() {
  const box = $("#capsule");
  if (!box) return;
  const d = S.data, p = d.player, me = d.me, now = p.now;
  const { position_ms, ...rest } = p;
  if (!changed("capsule", [rest, me])) return;
  const loopIcon = p.loop === "track" ? "repeatOne" : "repeat";
  const nextLoop = { off: "queue", queue: "track", track: "off" }[p.loop] || "off";
  const vol = h("input.vol", { type: "range", min: "0", max: "200", value: String(p.volume), disabled: !me.dj, "aria-label": "Volume", title: `Volume ${p.volume}%` });
  vol.addEventListener("change", () => act("volume", +vol.value));
  const playing = now && !p.paused;
  fill(box,
    h("div.mini", {},
      now && now.artwork ? h("img", { src: now.artwork, alt: "", referrerpolicy: "no-referrer" }) : h("div.ph", {}, icon("note")),
      h("div.t", {}, h("div.t1", { text: now ? now.title : p.connected ? "Ready" : "Not in voice" }), h("div.t2", { text: now ? now.artist || "" : p.channel || me.voice || "" }))),
    h("div.ctrl", {},
      iconBtn("prev", "Previous", () => act("previous"), { disabled: !me.dj || !now }),
      p.connected || now
        ? h("button.icon-btn.big", { type: "button", title: playing ? "Pause" : "Play", "aria-label": playing ? "Pause" : "Play", disabled: !me.dj || !now, on: { click: () => act(playing ? "pause" : "resume") } }, icon(playing ? "pause" : "play"))
        : h("button.icon-btn.big", { type: "button", title: "Join my voice channel", "aria-label": "Join my voice channel", disabled: !me.can_add, on: { click: () => act("join") } }, icon("headset")),
      iconBtn("next", me.dj ? "Skip" : "Vote to skip", () => act("skip"), { disabled: !now }),
    ),
    h("div.right", {},
      iconBtn(loopIcon, `Loop: ${p.loop}`, () => act("loop", nextLoop), { cls: p.loop !== "off" ? "on" : "", disabled: !me.dj }),
      iconBtn("infinity", p.autoplay ? "Autoplay on" : "Autoplay off", () => act("autoplay", !p.autoplay), { cls: p.autoplay ? "on" : "", disabled: !me.dj }),
      iconBtn("stop", "Stop", () => act("stop"), { disabled: !me.dj || !now }),
      icon("volume"), vol,
    ),
    h("div.pbar", {}, h("div", { id: "cap-bar" })),
  );
}

function updateLive() {
  if (!S.data) return;
  const now = S.data.player.now;
  setWash(now && (now.artwork_large || now.artwork));
  document.title = now ? `${now.title} · Vidcue` : "Vidcue";
  renderCapsule();
  if (S.tab === "player") { renderNowPlaying(); renderQueue(); }
  tick();
}

function tick() {
  if (!S.data) return;
  const p = S.data.player;
  const pos = position();
  const bar = $("#cap-bar");
  if (bar) bar.style.width = p.duration_ms && !p.live ? `${(100 * pos) / p.duration_ms}%` : "0";
  const seek = $("#np-seek");
  if (seek && !seek.dataset.drag) seek.value = String(pos);
  const label = $("#np-pos");
  if (label && !(seek && seek.dataset.drag)) label.textContent = fmt(pos);
}
setInterval(tick, 500);

// ---------- search ----------

let searchSource = "auto";
let lastQuery = "";
function viewSearch(main) {
  const input = h("input", { type: "search", placeholder: "Songs, or a YouTube / Spotify / Apple Music / Deezer link", value: lastQuery, "aria-label": "Search", autocomplete: "off" });
  const results = h("div.list", { id: "results" });
  const run = async () => {
    const q = input.value.trim();
    lastQuery = q;
    if (!q) return recent(results);
    if (/^https?:\/\//.test(q)) {
      results.replaceChildren(row({ title: q, kind: "link", ref: q }, true));
      return;
    }
    results.replaceChildren(h("div.empty-note", {}, h("span.spin", {}, icon("sync"))));
    try {
      const r = await api(`/api/g/${S.guild}/search?q=${encodeURIComponent(q)}&source=${searchSource}`);
      results.replaceChildren(...(r.results.length ? r.results.map((e) => row(e)) : [h("div.empty-note", { text: "Nothing found." })]));
    } catch (e) { results.replaceChildren(h("div.empty-note", { text: e.message })); }
  };
  const tabs = h("div.tabs", {}, ...[["auto", "All"], ["ytmusic", "Songs"], ["youtube", "Videos"], ["library", "Library"]].map(([k, label]) =>
    h("button.tab" + (searchSource === k ? ".active" : ""), { type: "button", on: { click: (e) => { searchSource = k; tabs.querySelectorAll(".tab").forEach((t) => t.classList.remove("active")); e.target.classList.add("active"); run(); } } }, label)));
  let timer = 0;
  input.addEventListener("input", () => { clearTimeout(timer); timer = setTimeout(run, 450); });
  input.addEventListener("keydown", (e) => { if (e.key === "Enter") { clearTimeout(timer); run(); } });
  main.append(h("div.searchbar", {}, icon("search"), input), tabs, results);
  setTimeout(() => input.focus(), 0);
  run();
}

// Recently played, each song once; tap to queue it again.
async function recent(list) {
  try {
    const r = await api(`/api/g/${S.guild}/history`);
    if (!r.items.length || $("#results") !== list || lastQuery) return list.replaceChildren();
    fill(list, h("div.section-head", {}, h("h2", { text: "Recently played" })), ...r.items.map((e) => row(e, true)));
  } catch { list.replaceChildren(); }
}

function row(e, isLink) {
  const can = S.data.me.can_add;
  const add = () => enqueue(e.ref, "end", isLink ? undefined : searchSource === "library" ? "library" : undefined);
  return h("div.row" + (can ? ".clickable" : ""), { on: { click: (ev) => { if (can && !ev.target.closest("button")) add(); } } },
    art(e.artwork, "thumb"),
    h("div.t", {}, h("div.t1", { text: e.title }), h("div.t2", { text: [e.artist, e.duration_ms ? fmt(e.duration_ms) : null, e.kind === "local" ? "Library" : null].filter(Boolean).join(" · ") })),
    h("div.acts", {},
      iconBtn("playNext", "Play next", () => enqueue(e.ref, "next"), { disabled: !can }),
      iconBtn("add", "Add to queue", add, { disabled: !can })),
  );
}

// ---------- playlists ----------

function viewPlaylists(main) {
  if (S.openPlaylist) return viewPlaylist(main, S.openPlaylist);
  const grid = h("div.cards");
  const create = async (from) => {
    let link;
    if (from === "link") {
      link = await askText("Import a playlist", "Spotify, Apple Music, Deezer or YouTube link");
      if (!link) return;
    }
    const name = await askText(from === "queue" ? "Save queue as playlist" : "New playlist", "Playlist name");
    if (!name) return;
    toast(from === "link" ? "Importing…" : "Saving…");
    try {
      const r = await api(`/api/g/${S.guild}/playlists`, { json: { name, from, link } });
      toast(r.text);
      load();
    } catch (e) { toast(e.message, true); }
  };
  const load = async () => {
    try {
      const r = await api(`/api/g/${S.guild}/playlists`);
      if (!r.playlists.length) {
        fill(grid, h("div.empty-note", {}, icon("playlist"), "No playlists yet. Save the queue or import a Spotify, Apple Music or YouTube playlist."));
        return;
      }
      fill(grid, ...r.playlists.map((p) => h("button.card", { type: "button", on: { click: () => { S.openPlaylist = p.id; renderShell(); } } },
        art(p.artwork, "card-art"),
        h("div.t1", { text: p.name }),
        h("div.t2", { text: `${p.tracks} songs · ${dur(p.duration_ms)}` }))));
    } catch (e) { fill(grid, h("div.empty-note", { text: e.message })); }
  };
  main.append(
    h("div.section-head", {}, h("h2", { text: "Playlists" }),
      h("div.head-acts", {},
        h("button.btn", { type: "button", on: { click: () => create("link") } }, icon("link"), "Import"),
        h("button.btn", { type: "button", on: { click: () => create("queue") } }, icon("save"), "Save queue"),
        h("button.btn", { type: "button", on: { click: () => create("empty") } }, icon("add"), "New"))),
    grid);
  load();
}

async function viewPlaylist(main, id) {
  const back = () => { S.openPlaylist = null; renderShell(); };
  main.append(h("button.btn.back", { type: "button", on: { click: back } }, icon("back"), "Playlists"));
  const body = h("div");
  main.append(body);
  const load = async () => {
    let r;
    try { r = await api(`/api/g/${S.guild}/playlists/${id}`); }
    catch (e) { if (e.status === 404) return back(); fill(body, h("div.empty-note", { text: e.message })); return; }
    const p = r.playlist, can = S.data.me.can_add;
    const play = async (opts) => {
      try { const x = await api(`/api/g/${S.guild}/playlists/${id}/play`, { json: opts }); toast(x.text); }
      catch (e) { toast(e.message, true); }
    };
    const post = async (path, json) => {
      try { const x = await api(`/api/g/${S.guild}/playlists/${id}/${path}`, { json }); toast(x.text); load(); }
      catch (e) { toast(e.message, true); }
    };
    const rows = r.items.map((e) => h("div.row", {},
      art(e.artwork, "thumb"),
      h("div.t", {}, h("div.t1", { text: e.title }), h("div.t2", { text: [e.artist, e.duration_ms ? fmt(e.duration_ms) : null].filter(Boolean).join(" · ") })),
      h("div.acts", {}, p.can_edit ? iconBtn("close", "Remove from playlist", () => post("remove", { index: e.index })) : null)));
    fill(body,
      h("section.pl-head", {},
        art([p.artwork], "pl-art", true),
        h("div.np-meta", {},
          h("h1.np-title", { text: p.name }),
          h("div.np-artist", { text: `${p.tracks} songs · ${dur(p.duration_ms)}` }),
          h("div.np-actions", {},
            h("button.btn.primary", { type: "button", disabled: !can || !p.tracks, on: { click: () => play({}) } }, icon("play"), "Play"),
            h("button.btn", { type: "button", disabled: !can || !p.tracks, on: { click: () => play({ shuffle: true }) } }, icon("shuffle"), "Shuffle"),
            h("button.btn", { type: "button", disabled: !can || !p.tracks, on: { click: () => play({ position: "next" }) } }, icon("playNext"), "Play next"),
            p.can_edit ? iconBtn("add", "Add songs", async () => { const q = await askText("Add to playlist", "Song name or link"); if (q) { toast("Adding…"); post("add", { query: q }); } }) : null,
            p.can_edit ? iconBtn("edit", "Rename", async () => { const n = await askText("Rename playlist", "Playlist name", p.name); if (n) post("rename", { name: n }); }) : null,
            p.can_edit ? iconBtn("trash", "Delete playlist", async () => {
              if (!confirm(`Delete “${p.name}”?`)) return;
              try { const x = await api(`/api/g/${S.guild}/playlists/${id}`, { method: "DELETE" }); toast(x.text); back(); }
              catch (e) { toast(e.message, true); }
            }) : null),
          can ? null : h("div.t2", { text: "Join a voice channel to play it." }))),
      rows.length ? h("div.list", {}, ...rows) : h("div.empty-note", { text: "This playlist is empty." }));
  };
  load();
}

// ---------- library ----------

function viewLibrary(main) {
  const input = h("input", { type: "search", placeholder: "Library", "aria-label": "Filter library", autocomplete: "off" });
  const list = h("div.list");
  const load = async () => {
    try {
      const r = await api(`/api/g/${S.guild}/library?q=${encodeURIComponent(input.value.trim())}`);
      list.replaceChildren(...(r.results.length ? r.results.map((e) => row(e)) : [h("div.empty-note", { text: "No files." })]));
      if (r.can_upload && !main.querySelector(".drop")) main.insertBefore(dropzone(load), main.children[1]);
    } catch (e) { list.replaceChildren(h("div.empty-note", { text: e.message })); }
  };
  let timer = 0;
  input.addEventListener("input", () => { clearTimeout(timer); timer = setTimeout(load, 300); });
  main.append(h("div.searchbar", {}, icon("library"), input), list);
  load();
}

function dropzone(reload) {
  const file = h("input", { type: "file", accept: "audio/*,.mp3,.flac,.ogg,.opus,.m4a,.wav,.aac", multiple: true });
  const bar = h("div.bar.hidden", {}, h("div"));
  const label = h("div", { text: "Drop audio files or click to upload" });
  const zone = h("label.drop", {}, icon("upload"), label, bar, file);
  const send = async (files) => {
    bar.classList.remove("hidden");
    for (const f of files) {
      label.textContent = f.name;
      try { await uploadOne(f, (pct) => (bar.firstChild.style.width = pct + "%")); toast("Uploaded " + f.name); }
      catch (e) { toast(e.message, true); }
    }
    bar.firstChild.style.width = "0";
    bar.classList.add("hidden");
    label.textContent = "Drop audio files or click to upload";
    reload();
  };
  file.addEventListener("change", () => send([...file.files]));
  zone.addEventListener("dragover", (e) => { e.preventDefault(); zone.classList.add("over"); });
  zone.addEventListener("dragleave", () => zone.classList.remove("over"));
  zone.addEventListener("drop", (e) => { e.preventDefault(); zone.classList.remove("over"); send([...e.dataTransfer.files]); });
  return zone;
}

function uploadOne(f, progress) {
  return new Promise((resolve, reject) => {
    if (f.size > 95 * 1024 * 1024) return reject(new Error("Files can be at most 95 MB."));
    const xhr = new XMLHttpRequest();
    xhr.open("POST", `/api/g/${S.guild}/upload`);
    xhr.setRequestHeader("X-CSRF-Token", S.csrf || "");
    xhr.upload.onprogress = (e) => e.lengthComputable && progress(Math.round((100 * e.loaded) / e.total));
    xhr.onload = () => {
      let body = {};
      try { body = JSON.parse(xhr.responseText); } catch { /* empty */ }
      xhr.status < 300 ? resolve(body) : reject(new Error(body.error || "Upload failed."));
    };
    xhr.onerror = () => reject(new Error("Upload failed."));
    const form = new FormData();
    form.append("file", f, f.name);
    xhr.send(form);
  });
}

// ---------- stats ----------

const RANGES = [["30d", "30 days"], ["90d", "90 days"], ["365d", "Year"], ["all", "All time"]];
const SOURCE_NAMES = { youtube: "YouTube", ytmusic: "YouTube Music", local: "Library", spotify: "Spotify", apple: "Apple Music", deezer: "Deezer", tidal: "Tidal", soundcloud: "SoundCloud", url: "Links", radio: "Radio" };
const WEEKDAYS = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
let statsRange = "30d", statsMetric = "time";
try { statsRange = localStorage.getItem("statsRange") || statsRange; statsMetric = localStorage.getItem("statsMetric") || statsMetric; } catch { /* storage blocked */ }

const num = (n) => Math.round(n).toLocaleString();
// Listening time: "48 min", "12.5 h", "1,204 h".
function hours(ms) {
  const h = (ms || 0) / 3600000;
  if (h < 1) return `${Math.round(h * 60)} min`;
  return `${h < 10 ? h.toFixed(1) : num(h)} h`;
}
// Bucket label in the viewer's time (the server aligned buckets to their midnight).
function bucketLabel(ms, bucket, long) {
  const d = new Date(ms);
  if (bucket === "month") return d.toLocaleDateString(undefined, { month: long ? "long" : "short", year: "numeric" });
  const day = d.toLocaleDateString(undefined, { day: "numeric", month: "short", ...(long ? { year: "numeric" } : {}) });
  return bucket === "week" && long ? `Week of ${day}` : day;
}
// "12% more than the 30 days before" style change, or null without a comparable period.
function change(now, before) {
  if (before == null || !before) return null;
  const pct = Math.round(((now - before) / before) * 100);
  if (pct === 0) return h("span.delta", { text: "Same as before" });
  return h("span.delta", { text: `${pct > 0 ? "▲" : "▼"} ${Math.abs(pct)}%`, title: "Compared with the period before" });
}

function viewStats(main) {
  const body = h("div.stats");
  const tabs = h("div.tabs", { role: "tablist", "aria-label": "Period" }, ...RANGES.map(([k, label]) =>
    h("button.tab" + (statsRange === k ? ".active" : ""), { type: "button", role: "tab", "aria-selected": String(statsRange === k), on: { click: () => {
      statsRange = k;
      try { localStorage.setItem("statsRange", k); } catch { /* storage blocked */ }
      tabs.querySelectorAll(".tab").forEach((t, i) => { const on = RANGES[i][0] === k; t.classList.toggle("active", on); t.setAttribute("aria-selected", String(on)); });
      load();
    } } }, label)));
  main.append(h("div.section-head", {}, h("h2", { text: "Stats" })), tabs, body);
  let seq = 0;
  const load = async () => {
    const mine = ++seq;
    body.classList.add("loading");
    try {
      const r = await api(`/api/g/${S.guild}/stats?range=${statsRange}&tz=${-new Date().getTimezoneOffset()}`);
      if (mine !== seq || !body.isConnected) return;
      renderStats(body, r);
    } catch (e) {
      if (mine === seq) fill(body, h("div.empty-note", { text: e.message }));
    }
    body.classList.remove("loading");
  };
  load();
}

function renderStats(body, r) {
  const t = r.totals, p = r.previous;
  if (!t.plays) {
    return fill(body, h("div.empty-note", {}, icon("stats"), h("span", { text: "Nothing played in this period. Songs appear here once they finish or are skipped." })));
  }
  const skipRate = t.plays ? Math.round((100 * t.skipped) / t.plays) : 0;
  const tile = (value, label, delta) => h("div.stat", {}, h("div.stat-v", { text: value }), h("div.stat-l", {}, h("span", { text: label }), delta));
  const since = r.listened_since_ms;
  const partial = since == null ? "Listening time is recorded for songs played from this version on."
    : since > r.from_ms ? `Listening time counts songs played since ${new Date(since).toLocaleDateString(undefined, { day: "numeric", month: "long", year: "numeric" })}.` : null;
  fill(body,
    h("section.stats-hero", {},
      h("div.hero-num", {},
        h("div.big", { text: hours(t.listened_ms) }),
        h("div.hero-sub", {}, h("span", { text: "listened" }), change(t.listened_ms, p && p.listened_ms))),
      h("div.stat-row", {},
        tile(num(t.plays), "songs played", change(t.plays, p && p.plays)),
        tile(num(t.unique_songs), "different songs", change(t.unique_songs, p && p.unique_songs)),
        tile(num(t.listeners), t.listeners === 1 ? "listener" : "listeners", change(t.listeners, p && p.listeners)),
        tile(`${skipRate}%`, "skipped", null))),
    timelineChart(r),
    partial && h("p.footnote", { text: partial }),
    h("div.stats-grid", {},
      h("section", {}, h("h3", { text: "Top songs" }), topSongs(r.top_songs)),
      h("section", {}, h("h3", { text: "Top artists" }), barList(r.top_artists.map((a) => ({ name: a.name, plays: a.plays, ms: a.listened_ms }))))),
    h("section", {}, h("h3", { text: "When the server listens" }), heatmap(r.heatmap)),
    h("div.stats-grid", {},
      h("section", {}, h("h3", { text: "Who added the music" }), barList(r.listeners.map((l) => ({ name: l.autoplay ? "Autoplay" : l.name, plays: l.plays, ms: l.listened_ms, muted: l.autoplay })))),
      h("section", {}, h("h3", { text: "Where it came from" }), barList(r.sources.map((s) => ({ name: SOURCE_NAMES[s.name] || s.name, plays: s.plays, ms: s.listened_ms }))))),
  );
}

// Bars per day/week/month with a recessive grid, a hover tooltip and a table view.
function timelineChart(r) {
  const pts = r.timeline.map(([start, plays, ms]) => ({ start, plays, ms }));
  const wrap = h("section.timeline");
  const draw = () => {
    const metric = statsMetric;
    const val = (q) => (metric === "time" ? q.ms / 3600000 : q.plays);
    const show = (q) => (metric === "time" ? hours(q.ms) : `${num(q.plays)} ${q.plays === 1 ? "song" : "songs"}`);
    const max = Math.max(...pts.map(val), 0);
    const step = niceStep(max / 3);
    const top = Math.max(step * 3, step);
    const toggle = h("div.seg", { role: "group", "aria-label": "Measure" }, ...[["time", "Hours"], ["plays", "Songs"]].map(([k, label]) =>
      h("button" + (metric === k ? ".on" : ""), { type: "button", "aria-pressed": String(metric === k), on: { click: () => {
        statsMetric = k;
        try { localStorage.setItem("statsMetric", k); } catch { /* storage blocked */ }
        draw();
      } } }, label)));
    const tableBtn = h("button.link-btn", { type: "button", "aria-expanded": "false", text: "Table" });
    const grid = h("div.grid-lines", { "aria-hidden": "true" }, ...[3, 2, 1, 0].map((i) =>
      h("div", {}, h("span", { text: metric === "time" ? `${fmtNum(step * i)} h` : fmtNum(step * i) }))));
    const tip = h("div.tip", { role: "status" });
    const bars = h("div.bars", { style: `grid-template-columns: repeat(${pts.length}, minmax(0, 1fr)); gap: ${pts.length > 60 ? 1 : 2}px` },
      ...pts.map((q) => {
        const pct = top ? (100 * val(q)) / top : 0;
        return h("div.col", { tabindex: "0", "aria-label": `${bucketLabel(q.start, r.bucket, true)}: ${show(q)}`, "data-tip": "" },
          h("div.bar" + (pct > 0 ? "" : ".zero"), { style: `height: ${pct > 0 ? Math.max(pct, 1.5) : 0}%` }));
      }));
    const showTip = (col) => {
      const i = [...bars.children].indexOf(col);
      if (i < 0) return;
      const q = pts[i];
      fill(tip, h("b", { text: bucketLabel(q.start, r.bucket, true) }), h("span", { text: hours(q.ms) }), h("span", { text: `${num(q.plays)} ${q.plays === 1 ? "song" : "songs"}` }));
      bars.querySelectorAll(".col.hot").forEach((c) => c.classList.remove("hot"));
      col.classList.add("hot");
      tip.classList.add("show");
      const box = bars.getBoundingClientRect(), c = col.getBoundingClientRect();
      const x = c.left + c.width / 2 - box.left;
      tip.style.left = `${Math.min(Math.max(x, 70), box.width - 70)}px`;
    };
    const hide = () => { tip.classList.remove("show"); bars.querySelectorAll(".col.hot").forEach((c) => c.classList.remove("hot")); };
    bars.addEventListener("pointermove", (e) => { const col = e.target.closest(".col"); if (col) showTip(col); });
    bars.addEventListener("pointerleave", hide);
    bars.addEventListener("focusin", (e) => { const col = e.target.closest(".col"); if (col) showTip(col); });
    bars.addEventListener("focusout", hide);
    const mid = pts[Math.floor((pts.length - 1) / 2)];
    const axis = h("div.x-axis", { "aria-hidden": "true" },
      h("span", { text: bucketLabel(pts[0].start, r.bucket) }),
      pts.length > 2 && h("span", { text: bucketLabel(mid.start, r.bucket) }),
      pts.length > 1 && h("span", { text: bucketLabel(pts[pts.length - 1].start, r.bucket) }));
    const table = h("div.table-wrap.hidden", {}, h("table", {},
      h("thead", {}, h("tr", {}, h("th", { text: r.bucket === "month" ? "Month" : r.bucket === "week" ? "Week of" : "Day" }), h("th", { text: "Listened" }), h("th", { text: "Songs" }))),
      h("tbody", {}, ...pts.slice().reverse().map((q) => h("tr", {}, h("td", { text: bucketLabel(q.start, r.bucket, true) }), h("td", { text: hours(q.ms) }), h("td", { text: num(q.plays) }))))));
    tableBtn.addEventListener("click", () => {
      const open = table.classList.toggle("hidden") === false;
      tableBtn.setAttribute("aria-expanded", String(open));
      tableBtn.textContent = open ? "Chart" : "Table";
      plot.classList.toggle("hidden", open);
    });
    const plot = h("div.plot", {}, grid, bars, tip);
    fill(wrap, h("div.chart-head", {}, toggle, tableBtn), plot, h("div.x-wrap", {}, axis), table);
  };
  draw();
  return wrap;
}

// 1, 2 or 5 × a power of ten at or above `x`.
function niceStep(x) {
  if (!(x > 0)) return 1;
  const p = 10 ** Math.floor(Math.log10(x));
  const f = x / p;
  return (f <= 1 ? 1 : f <= 2 ? 2 : f <= 5 ? 5 : 10) * p;
}
const fmtNum = (n) => (n < 10 && n % 1 ? n.toFixed(1) : num(n));

function topSongs(songs) {
  const can = S.data.me.can_add;
  return h("ol.list.ranked", {}, ...songs.map((s, i) => h("li.row.rank-row" + (can && s.ref ? ".clickable" : ""), { on: { click: (ev) => { if (can && s.ref && !ev.target.closest("button")) enqueue(s.ref); } } },
    h("span.rank", { text: String(i + 1) }),
    art(s.artwork, "thumb"),
    h("div.t", {}, h("div.t1", { text: s.title }), h("div.t2", { text: s.artist || "" })),
    h("div.count", {}, h("b", { text: num(s.plays) }), h("span", { text: s.plays === 1 ? "play" : "plays" })),
  )));
}

// Name, a proportional bar and the figure; a share of the leader, not of the total.
function barList(items) {
  if (!items.length) return h("div.empty-note", { text: "Nothing yet." });
  const max = Math.max(...items.map((x) => x.plays));
  return h("ol.bar-list", {}, ...items.map((x) => h("li" + (x.muted ? ".muted" : ""), { title: `${x.name}: ${num(x.plays)} plays, ${hours(x.ms)}` },
    h("div.bl-top", {}, h("span.bl-name", { text: x.name }), h("span.bl-val", { text: num(x.plays) })),
    h("div.bl-track", {}, h("div", { style: `width: ${Math.max((100 * x.plays) / max, 1.5)}%` })))));
}

// Weekday × hour of plays, five steps of one hue (zero is its own empty step).
function heatmap(grid) {
  const max = Math.max(...grid.flat());
  const level = (v) => (v === 0 ? 0 : Math.min(5, 1 + Math.floor((4 * v) / Math.max(max, 1))));
  const busiest = (() => {
    let best = [0, 0, -1];
    grid.forEach((row, d) => row.forEach((v, hr) => { if (v > best[2]) best = [d, hr, v]; }));
    return best;
  })();
  const hourName = (hr) => new Date(2000, 0, 1, hr).toLocaleTimeString(undefined, { hour: "numeric" });
  const table = h("div.heat", { role: "table", "aria-label": "Songs played by weekday and hour" },
    h("div.heat-row.heat-hours", { role: "row", "aria-hidden": "true" }, h("span"), ...Array.from({ length: 24 }, (_, hr) => h("span", { text: hr % 6 === 0 ? hourName(hr) : "" }))),
    ...grid.map((row, d) => h("div.heat-row", { role: "row" },
      h("span.heat-day", { role: "rowheader", text: WEEKDAYS[d] }),
      ...row.map((v, hr) => h("span.cell.l" + level(v), { role: "cell", title: `${WEEKDAYS[d]} ${hourName(hr)}: ${num(v)} ${v === 1 ? "song" : "songs"}`, "aria-label": `${WEEKDAYS[d]} ${hourName(hr)}: ${num(v)}` })))));
  const legend = h("div.heat-legend", { "aria-hidden": "true" }, h("span", { text: "Fewer" }), ...[0, 1, 2, 3, 4, 5].map((l) => h("span.cell.l" + l)), h("span", { text: "More" }));
  const note = busiest[2] > 0 ? h("p.footnote", { text: `Busiest: ${WEEKDAYS[busiest[0]]}s around ${hourName(busiest[1])}.` }) : null;
  return h("div", {}, h("div.heat-scroll", {}, table), h("div.heat-foot", {}, note, legend));
}

// ---------- settings ----------

async function viewSettings(main) {
  main.append(h("div.empty-note", {}, h("span.spin", {}, icon("sync"))));
  let r;
  try { r = await api(`/api/g/${S.guild}/settings`); } catch (e) { main.replaceChildren(h("div.empty-note", { text: e.message })); return; }
  const s = r.settings, ro = !r.editable;
  const toggle = (key) => h("label.switch", {}, h("input", { type: "checkbox", checked: !!s[key], disabled: ro, on: { change: (e) => (s[key] = e.target.checked) } }), h("span"));
  const number = (key, min, max, step = 1) => h("input", { type: "number", min: String(min), max: String(max), step: String(step), value: String(s[key]), disabled: ro, on: { change: (e) => (s[key] = Number(e.target.value)) } });
  const select = (key, items, none) => h("select", { disabled: ro, on: { change: (e) => (s[key] = e.target.value || null) } },
    h("option", { value: "", text: none, selected: !s[key] }),
    ...items.map((i) => h("option", { value: i.id, text: i.name, selected: s[key] === i.id })));
  const volOut = h("span", { text: s.default_volume + "%" });
  const vol = h("input", { type: "range", min: "0", max: "200", value: String(s.default_volume), disabled: ro, on: { input: (e) => { s.default_volume = +e.target.value; volOut.textContent = e.target.value + "%"; } } });
  const field = (label, hint, control) => h("div.field", {}, h("label", {}, label, hint ? h("small", { text: hint }) : null), control);
  const form = h("div.form", {},
    field("DJ role", "Without one, everyone can control playback", select("dj_role_id", r.roles, "Everyone")),
    field("Music channel", "Commands work only here", select("text_channel_id", r.channels, "Any channel")),
    field("Default volume", null, h("div", {}, vol, " ", volOut)),
    field("Autoplay", "Similar songs when the queue ends", toggle("autoplay")),
    field("Skip sponsors", "SponsorBlock on YouTube", toggle("sponsorblock")),
    field("Stay in voice", "Don't leave when idle", toggle("stay_24_7")),
    field("Leave after idle", "Seconds", number("idle_leave_seconds", 0, 86400, 30)),
    field("Vote skip share", "Part of listeners needed (0.1–1)", number("vote_skip_ratio", 0.1, 1, 0.05)),
    field("Minimum votes", null, number("vote_skip_min", 1, 100)),
  );
  const save = h("button.btn.primary", { type: "button", disabled: ro, on: { click: async () => {
    save.disabled = true;
    try { const x = await api(`/api/g/${S.guild}/settings`, { json: s }); toast(x.text || "Saved."); }
    catch (e) { toast(e.message, true); }
    save.disabled = false;
  } } }, "Save");
  fill(main, form,
    ro ? h("div.empty-note", { text: "Only server managers can change these." }) : h("div.form-actions", {}, save),
    h("div.account", {}, avatar(S.me), h("span", { text: S.me.name }), logoutButton(true)));
}

route();
