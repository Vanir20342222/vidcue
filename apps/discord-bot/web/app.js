// Vidcue dashboard. Renders from /api/*; live updates arrive as server-sent events.
// Server text is only ever placed with textContent (never innerHTML).

// One icon set on a 24 px grid: `s` paths are 2 px round strokes, `f` paths are filled,
// `c` paths are strokes in the surface colour (cut-outs on solid shapes). Navigation icons
// come in pairs: grey outline when idle, solid white when selected.
const ICONS = {
  // transport (solid)
  play: { f: "M8 5.6v12.8a1 1 0 0 0 1.52.85l10.4-6.4a1 1 0 0 0 0-1.7L9.52 4.75A1 1 0 0 0 8 5.6z" },
  pause: { f: "M7 5h2.5a1 1 0 0 1 1 1v12a1 1 0 0 1-1 1H7a1 1 0 0 1-1-1V6a1 1 0 0 1 1-1zm7.5 0H17a1 1 0 0 1 1 1v12a1 1 0 0 1-1 1h-2.5a1 1 0 0 1-1-1V6a1 1 0 0 1 1-1z" },
  next: { f: "M5 6.6v10.8a1 1 0 0 0 1.56.83l8-5.4a1 1 0 0 0 0-1.66l-8-5.4A1 1 0 0 0 5 6.6zM17.25 5h1a.75.75 0 0 1 .75.75v12.5a.75.75 0 0 1-.75.75h-1a.75.75 0 0 1-.75-.75V5.75a.75.75 0 0 1 .75-.75z" },
  prev: { f: "M19 6.6v10.8a1 1 0 0 1-1.56.83l-8-5.4a1 1 0 0 1 0-1.66l8-5.4A1 1 0 0 1 19 6.6zM6.75 5h-1a.75.75 0 0 0-.75.75v12.5c0 .41.34.75.75.75h1c.41 0 .75-.34.75-.75V5.75A.75.75 0 0 0 6.75 5z" },
  stop: { f: "M7.5 6h9A1.5 1.5 0 0 1 18 7.5v9a1.5 1.5 0 0 1-1.5 1.5h-9A1.5 1.5 0 0 1 6 16.5v-9A1.5 1.5 0 0 1 7.5 6z" },
  // modes
  shuffle: { s: "M3 7h3.2c1.7 0 3.2.9 4.1 2.3l3.4 5.4c.9 1.4 2.4 2.3 4.1 2.3H21M3 17h3.2c1.4 0 2.6-.6 3.5-1.6M14.3 8.6c.9-1 2.1-1.6 3.5-1.6H21M18 4l3 3-3 3M18 14l3 3-3 3" },
  repeat: { s: "M17 3l3 3-3 3M4 11V9.5A3.5 3.5 0 0 1 7.5 6H20M7 21l-3-3 3-3M20 13v1.5a3.5 3.5 0 0 1-3.5 3.5H4" },
  repeatOne: { s: "M17 3l3 3-3 3M4 11V9.5A3.5 3.5 0 0 1 7.5 6H20M7 21l-3-3 3-3M20 13v1.5a3.5 3.5 0 0 1-3.5 3.5H4M11 10.5l1.5-1V15" },
  infinity: { s: "M12 12c-1.9-2.6-3.9-4-6-4a4 4 0 0 0 0 8c2.1 0 4.1-1.4 6-4zm0 0c1.9 2.6 3.9 4 6 4a4 4 0 0 0 0-8c-2.1 0-4.1 1.4-6 4z" },
  volume: { f: "M4.5 9H7l4.2-3.5a.5.5 0 0 1 .8.38v12.24a.5.5 0 0 1-.8.38L7 15H4.5a1 1 0 0 1-1-1v-4a1 1 0 0 1 1-1z", s: "M15.5 9a4.5 4.5 0 0 1 0 6M18.5 6a8.5 8.5 0 0 1 0 12" },
  // navigation pairs
  nowPlaying: { s: "M9 17.5V5.5l11-2v12M9 17.5a2.75 2.75 0 1 1-5.5 0 2.75 2.75 0 1 1 5.5 0zM20 15.5a2.75 2.75 0 1 1-5.5 0 2.75 2.75 0 1 1 5.5 0z" },
  nowPlayingSolid: { s: "M9 17.5V5.5l11-2v12", f: "M9.75 17.5a3.5 3.5 0 1 1-7 0 3.5 3.5 0 1 1 7 0zM20.75 15.5a3.5 3.5 0 1 1-7 0 3.5 3.5 0 1 1 7 0zM8 4.7l13-2.4v4.4L8 9.1z" },
  search: { s: "M18 11a7 7 0 1 1-14 0 7 7 0 1 1 14 0zM20.5 20.5 16 16" },
  searchSolid: { s: "M20.5 20.5 16 16", w: 3, f: "M11 3a8 8 0 1 0 0 16 8 8 0 1 0 0-16zm0 3.3a4.7 4.7 0 1 1 0 9.4 4.7 4.7 0 1 1 0-9.4z" },
  library: { s: "M8.5 3h11A1.5 1.5 0 0 1 21 4.5v11a1.5 1.5 0 0 1-1.5 1.5h-11A1.5 1.5 0 0 1 7 15.5v-11A1.5 1.5 0 0 1 8.5 3zM3 7v12.5A1.5 1.5 0 0 0 4.5 21H17M13 13.5a1.5 1.5 0 1 1-3 0 1.5 1.5 0 1 1 3 0zM13 13.5V7h3" },
  librarySolid: { s: "M3 7v12.5A1.5 1.5 0 0 0 4.5 21H17", f: "M8.5 2h11A2.5 2.5 0 0 1 22 4.5v11a2.5 2.5 0 0 1-2.5 2.5h-11A2.5 2.5 0 0 1 6 15.5v-11A2.5 2.5 0 0 1 8.5 2z", c: "M13 13.5a1.5 1.5 0 1 1-3 0 1.5 1.5 0 1 1 3 0zM13 13.5V7h3" },
  playlists: { s: "M3 6h12M3 11h12M3 16h6M16.5 18V6.5L21 8M16.5 18a2.5 2.5 0 1 1-5 0 2.5 2.5 0 1 1 5 0z" },
  playlistsSolid: { s: "M3 6h12M3 11h12M3 16h6M16.5 18V6.5L21 8", w: 2.6, f: "M17.25 18a3.25 3.25 0 1 1-6.5 0 3.25 3.25 0 1 1 6.5 0z" },
  stats: { s: "M5.5 10h2A1.5 1.5 0 0 1 9 11.5v7A1.5 1.5 0 0 1 7.5 20h-2A1.5 1.5 0 0 1 4 18.5v-7A1.5 1.5 0 0 1 5.5 10zM11 4h2a1.5 1.5 0 0 1 1.5 1.5v13A1.5 1.5 0 0 1 13 20h-2a1.5 1.5 0 0 1-1.5-1.5v-13A1.5 1.5 0 0 1 11 4zM16.5 13h2a1.5 1.5 0 0 1 1.5 1.5v4a1.5 1.5 0 0 1-1.5 1.5h-2a1.5 1.5 0 0 1-1.5-1.5v-4a1.5 1.5 0 0 1 1.5-1.5z" },
  statsSolid: { f: "M5.5 10h2A1.5 1.5 0 0 1 9 11.5v7A1.5 1.5 0 0 1 7.5 20h-2A1.5 1.5 0 0 1 4 18.5v-7A1.5 1.5 0 0 1 5.5 10zM11 4h2a1.5 1.5 0 0 1 1.5 1.5v13A1.5 1.5 0 0 1 13 20h-2a1.5 1.5 0 0 1-1.5-1.5v-13A1.5 1.5 0 0 1 11 4zM16.5 13h2a1.5 1.5 0 0 1 1.5 1.5v4a1.5 1.5 0 0 1-1.5 1.5h-2a1.5 1.5 0 0 1-1.5-1.5v-4a1.5 1.5 0 0 1 1.5-1.5z" },
  people: { s: "M12 11a3.5 3.5 0 1 0 0-7 3.5 3.5 0 0 0 0 7zM5 20v-1a5 5 0 0 1 5-5h4a5 5 0 0 1 5 5v1M18 5.5a3 3 0 0 1 0 5M21.5 18.5v-.5a4 4 0 0 0-2.5-3.7M6 5.5a3 3 0 0 0 0 5M2.5 18.5v-.5A4 4 0 0 1 5 14.3" },
  table: { s: "M4 6h16M4 12h16M4 18h16" },
  settings: { s: "M4 7h9M18 7h2M4 17h2M11 17h9M17 7a2 2 0 1 1-4 0 2 2 0 1 1 4 0zM11 17a2 2 0 1 1-4 0 2 2 0 1 1 4 0z" },
  settingsSolid: { s: "M4 7h9M18 7h2M4 17h2M11 17h9", w: 2.6, f: "M18 7a3 3 0 1 1-6 0 3 3 0 1 1 6 0zM12 17a3 3 0 1 1-6 0 3 3 0 1 1 6 0z" },
  note: { s: "M9 17.5V5.5l11-2v12M9 17.5a2.75 2.75 0 1 1-5.5 0 2.75 2.75 0 1 1 5.5 0zM20 15.5a2.75 2.75 0 1 1-5.5 0 2.75 2.75 0 1 1 5.5 0z" },
  // actions
  add: { s: "M12 5v14M5 12h14" },
  addQueue: { s: "M4 6h12M4 11h12M4 16h7M17.5 13v7M14 16.5h7" },
  playNext: { s: "M4 6h12M4 11h12M4 16h7", f: "M15 13.4v6.2a.6.6 0 0 0 .92.5l4.6-3.1a.6.6 0 0 0 0-1l-4.6-3.1a.6.6 0 0 0-.92.5z" },
  close: { s: "M6 6l12 12M18 6 6 18" },
  drag: { s: "M9 6h.01M15 6h.01M9 12h.01M15 12h.01M9 18h.01M15 18h.01", w: 3.2 },
  upload: { s: "M12 15V4M7 9l5-5 5 5M5 20h14" },
  login: { s: "M14 4h4a2 2 0 0 1 2 2v12a2 2 0 0 1-2 2h-4M9 17l5-5-5-5M14 12H3" },
  logout: { s: "M10 4H6a2 2 0 0 0-2 2v12a2 2 0 0 0 2 2h4M16 17l5-5-5-5M21 12H9" },
  headset: { s: "M4 15v-3a8 8 0 0 1 16 0v3", f: "M3.5 14h3.5v7H5a1.5 1.5 0 0 1-1.5-1.5zM17 14h3.5v5.5A1.5 1.5 0 0 1 19 21h-2z" },
  save: { s: "M18 21l-6-4-6 4V5a2 2 0 0 1 2-2h8a2 2 0 0 1 2 2zM12 7v6M9 10h6" },
  edit: { s: "M4 20h4L19 9l-4-4L4 16zM13.5 6.5l4 4" },
  trash: { s: "M4 7h16M10 11v6M14 11v6M6 7l1 12a2 2 0 0 0 2 2h6a2 2 0 0 0 2-2l1-12M9 7V4h6v3" },
  back: { s: "M15 5l-7 7 7 7" },
  chevronUp: { s: "M6 15l6-6 6 6" },
  chevronDown: { s: "M6 9l6 6 6-6" },
  chevronLeft: { s: "M15 6l-6 6 6 6" },
  chevronRight: { s: "M9 6l6 6-6 6" },
  lock: { s: "M6.5 11h11a1.5 1.5 0 0 1 1.5 1.5v7a1.5 1.5 0 0 1-1.5 1.5h-11A1.5 1.5 0 0 1 5 19.5v-7A1.5 1.5 0 0 1 6.5 11zM8 11V8a4 4 0 0 1 8 0v3" },
  sort: { s: "M7 4v16M3.5 16.5 7 20l3.5-3.5M17 20V4M13.5 7.5 17 4l3.5 3.5" },
  folder: { s: "M3 7.5A1.5 1.5 0 0 1 4.5 6h4.4l2 2.2h8.6A1.5 1.5 0 0 1 21 9.7v8.8a1.5 1.5 0 0 1-1.5 1.5h-15A1.5 1.5 0 0 1 3 18.5z" },
  refresh: { s: "M20 11a8 8 0 0 0-14.9-3.5M4 4v4h4M4 13a8 8 0 0 0 14.9 3.5M20 20v-4h-4" },
  link: { s: "M10 14a4 4 0 0 0 5.66 0l3-3a4 4 0 0 0-5.66-5.66l-1 1M14 10a4 4 0 0 0-5.66 0l-3 3a4 4 0 0 0 5.66 5.66l1-1" },
  servers: { s: "M5.5 4h4A1.5 1.5 0 0 1 11 5.5v4A1.5 1.5 0 0 1 9.5 11h-4A1.5 1.5 0 0 1 4 9.5v-4A1.5 1.5 0 0 1 5.5 4zM14.5 4h4A1.5 1.5 0 0 1 20 5.5v4a1.5 1.5 0 0 1-1.5 1.5h-4A1.5 1.5 0 0 1 13 9.5v-4A1.5 1.5 0 0 1 14.5 4zM5.5 13h4a1.5 1.5 0 0 1 1.5 1.5v4A1.5 1.5 0 0 1 9.5 20h-4A1.5 1.5 0 0 1 4 18.5v-4A1.5 1.5 0 0 1 5.5 13zM14.5 13h4a1.5 1.5 0 0 1 1.5 1.5v4a1.5 1.5 0 0 1-1.5 1.5h-4a1.5 1.5 0 0 1-1.5-1.5v-4a1.5 1.5 0 0 1 1.5-1.5z" },
  check: { s: "M5 12.5l4.5 4.5L19 7" },
  more: { f: "M7.5 12a1.75 1.75 0 1 1-3.5 0 1.75 1.75 0 1 1 3.5 0zM13.75 12a1.75 1.75 0 1 1-3.5 0 1.75 1.75 0 1 1 3.5 0zM20 12a1.75 1.75 0 1 1-3.5 0 1.75 1.75 0 1 1 3.5 0z" },
  minus: { s: "M5 12h14" },
  shield: { s: "M12 3l7.5 3v5.5c0 4.6-3.2 8.3-7.5 9.5-4.3-1.2-7.5-4.9-7.5-9.5V6z", f: "M12 8.5a2 2 0 1 1 0 4 2 2 0 1 1 0-4zM8.5 16.2c.5-1.7 1.9-2.7 3.5-2.7s3 1 3.5 2.7c-1 .9-2.2 1.5-3.5 1.9-1.3-.4-2.5-1-3.5-1.9z" },
  vote: { s: "M7 11v9M7 11l3.6-7.2a1.9 1.9 0 0 1 3.4 1.5L13 10h5.3a2 2 0 0 1 2 2.4l-1.4 6A2 2 0 0 1 17 20H7M3.5 11H7v9H3.5z" },
  queue: { s: "M4 6h16M4 11h16M4 16h9M17 14.5v6l4.5-3z" },
  clock: { s: "M21 12a9 9 0 1 1-18 0 9 9 0 1 1 18 0zM12 7v5l3 2" },
  alert: { s: "M12 8v5M12 16.5h.01M10.3 3.9 2.6 17.5A2 2 0 0 0 4.3 20.5h15.4a2 2 0 0 0 1.7-3L13.7 3.9a2 2 0 0 0-3.4 0z" },
  live: { s: "M7.8 7.8a6 6 0 0 0 0 8.4M16.2 7.8a6 6 0 0 1 0 8.4M5 5a10 10 0 0 0 0 14M19 5a10 10 0 0 1 0 14", f: "M14 12a2 2 0 1 1-4 0 2 2 0 1 1 4 0z" },
};

const S = { me: null, csrf: null, guild: null, tab: "player", data: null, recv: 0, es: null };
const $ = (sel, root = document) => root.querySelector(sel);

function icon(name) {
  const NS = "http://www.w3.org/2000/svg";
  const svg = document.createElementNS(NS, "svg");
  svg.setAttribute("viewBox", "0 0 24 24");
  svg.setAttribute("class", "i");
  svg.setAttribute("aria-hidden", "true");
  const def = ICONS[name] || {};
  for (const kind of ["f", "s", "c"]) {
    if (!def[kind]) continue;
    const path = document.createElementNS(NS, "path");
    path.setAttribute("d", def[kind]);
    path.setAttribute("class", kind);
    if (kind !== "f" && def.w) path.setAttribute("stroke-width", String(def.w));
    svg.append(path);
  }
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
  return h("button.icon-btn" + (extra.cls ? "." + extra.cls : ""), { type: "button", title, "aria-label": title, "aria-pressed": extra.pressed === undefined ? null : String(!!extra.pressed), disabled: extra.disabled, on: { click: onClick } }, icon(name));
}

// Range inputs paint their filled part from --fill (set through CSSOM, which the CSP allows).
function rangeFill(input) {
  const set = () => input.style.setProperty("--fill", `${(100 * (input.value - input.min)) / ((input.max - input.min) || 1)}%`);
  set();
  input.addEventListener("input", set);
  return input;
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

let toastTimer = 0, toastAt = 0;
function toast(text, err = false) {
  if (!text) return;
  toastAt = performance.now();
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
    return true;
  } catch (e) { toast(e.message, true); return false; }
}

// "Added" feedback: the button's icon morphs into a check for a moment once the server took it.
function confirmed(btn) {
  if (!btn || btn.classList.contains("done")) return;
  const was = [...btn.childNodes];
  btn.classList.add("done");
  btn.replaceChildren(icon("check"), ...was.filter((n) => n.nodeType === 1 && !n.matches("svg")));
  setTimeout(() => { btn.classList.remove("done"); btn.replaceChildren(...was); }, 1600);
}

// An icon button that runs an async action and confirms it with a check when it succeeds.
function addBtn(name, title, run, extra = {}) {
  const b = iconBtn(name, title, async (ev) => {
    ev.stopPropagation();
    if (b.classList.contains("done")) return;
    if (await run()) confirmed(b);
  }, extra);
  return b;
}

// Video artwork (YouTube frames) is 16:9; music artwork is square.
const isVideoArt = (url) => /^https:\/\/i\.ytimg\.com\//.test(url || "");
const mostlyVideo = (items) => items.length > 0 && items.filter((e) => isVideoArt(e.artwork)).length * 2 > items.length;

// Row actions: inline icons for pointers (shown on hover/focus), one overflow button that opens
// a sheet on touch screens. `items` are [icon, label, run] and null entries are skipped.
function rowActions(e, items) {
  items = items.filter(Boolean);
  if (!items.length) return h("div.acts");
  const inline = items.map(([ic, label, run, opts = {}]) => (opts.add ? addBtn : iconBtn)(ic, label, opts.add ? run : (ev) => { ev.stopPropagation(); run(); }, { cls: "inline" + (opts.cls ? " " + opts.cls : "") }));
  const more = iconBtn("more", "More", (ev) => { ev.stopPropagation(); sheet(e, items); }, { cls: "more" });
  return h("div.acts", {}, inline, more);
}

// A bottom sheet with the song on top and its actions as big rows (touch).
function sheet(e, items) {
  const close = () => { bg.classList.add("out"); setTimeout(() => bg.remove(), 180); };
  const bg = h("div.sheet-bg", { on: { click: (ev) => { if (ev.target === bg) close(); } } },
    h("div.sheet", { role: "dialog", "aria-label": e.title },
      h("div.sheet-head", {}, e.kind === "local" ? genTile(e.title, "thumb") : art(e.artwork, "thumb"), trackText({ ...e, requester: null, autoplay: false })),
      ...items.map(([ic, label, run]) => h("button.sheet-item", { type: "button", on: { click: async () => { close(); await run(); } } }, icon(ic), h("span", { text: label })))));
  bg.addEventListener("keydown", (ev) => { if (ev.key === "Escape") close(); });
  window.addEventListener("popstate", close, { once: true });
  document.body.append(bg);
  bg.querySelector(".sheet-item").focus();
}

// A server's icon, or a generated tile (hue and letter from its name) when it has none or
// it fails to load.
function guildIcon(g, cls = "guild-icon", size = 128) {
  if (!g.icon) return genTile(g.name, cls);
  const img = h("img", { src: `https://cdn.discordapp.com/icons/${g.id}/${g.icon}.png?size=${size}`, alt: "", referrerpolicy: "no-referrer", decoding: "async" });
  const box = h("div." + cls, {}, img);
  img.addEventListener("error", () => box.replaceWith(genTile(g.name, cls)));
  return box;
}

function avatar(user) {
  const letter = () => h("div.avatar", { title: user.name, text: (user.name || "?").charAt(0).toUpperCase() });
  if (!user.avatar) return letter();
  const img = h("img.avatar", { src: `https://cdn.discordapp.com/avatars/${user.id}/${user.avatar}.png?size=64`, alt: user.name, title: user.name, referrerpolicy: "no-referrer" });
  img.addEventListener("error", () => img.replaceWith(letter()));
  return img;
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

// A generated cover for things without artwork (library files, empty playlists): a gradient
// whose hue comes from the name, with its first letter.
function genTile(name, cls) {
  const text = String(name || "?");
  let hash = 0;
  for (const ch of text) hash = (hash * 31 + ch.codePointAt(0)) >>> 0;
  const el = h("div." + cls + ".gen", { "aria-hidden": "true" }, h("span", { text: (text.match(/[\p{L}\p{N}]/u) || ["♪"])[0].toUpperCase() }));
  el.style.setProperty("--h", String(hash % 360));
  return el;
}

// Artwork when there is some, otherwise a generated tile for files and a note for the rest.
function cover(e, cls, large, eager) {
  const urls = (large ? [e.artwork_large, e.artwork] : [e.artwork]).filter(Boolean);
  if (urls.length) return art(urls, cls, eager);
  return e.kind === "local" ? genTile(e.title, cls) : h("div." + cls + ".ph", {}, icon("note"));
}

// A playlist cover: a 2x2 collage of its first four covers, else its one cover, else a
// generated tile from its name (an empty playlist gets an outlined tile with a plus).
function collage(p, cls, eager) {
  const covers = (p.covers || []).filter(Boolean);
  if (covers.length >= 4) {
    return h("div." + cls + ".collage", { "aria-hidden": "true" }, covers.slice(0, 4).map((u) => art(u, "collage-art", eager)));
  }
  const one = covers[0] || p.artwork;
  if (one) return isVideoArt(one) ? soloCover(one, cls, eager) : art(one, cls, eager);
  if (!p.tracks) {
    const tile = genTile(p.name, cls + ".empty");
    tile.replaceChildren(h("span.empty-mark", {}, icon("add")));
    return tile;
  }
  return genTile(p.name, cls);
}

// A 16:9 frame on a square tile: the whole frame (no cropped-out middle) over a blurred,
// enlarged copy of itself.
function soloCover(url, cls, eager) {
  const img = art(url, "solo-art", eager);
  const wrap = h("div." + cls + ".solo", { "aria-hidden": "true" }, img);
  if (img.tagName === "IMG") wrap.prepend(h("img.solo-fill", { src: url, alt: "", loading: eager ? "eager" : "lazy", referrerpolicy: "no-referrer", decoding: "async", on: { error: (e) => e.target.remove() } }));
  return wrap;
}

// A horizontal, scrollable row of cards with arrow buttons on wide screens.
function shelf(title, cards, cls = "") {
  const track = h("div.shelf-track", {}, cards);
  const page = (dir) => track.scrollBy({ left: dir * Math.max(200, track.clientWidth * 0.85), behavior: "smooth" });
  const prev = iconBtn("chevronLeft", "Back", () => page(-1), { cls: "shelf-arrow" });
  const next = iconBtn("chevronRight", "More", () => page(1), { cls: "shelf-arrow" });
  const sync = () => {
    prev.disabled = track.scrollLeft < 4;
    next.disabled = track.scrollLeft + track.clientWidth >= track.scrollWidth - 4;
  };
  track.addEventListener("scroll", sync, { passive: true });
  // Arrow keys, Home and End move between cards.
  track.addEventListener("keydown", (ev) => {
    const step = { ArrowLeft: -1, ArrowRight: 1, Home: -Infinity, End: Infinity }[ev.key];
    if (!step) return;
    const covers = [...track.querySelectorAll(".tile-cover")];
    const at = covers.findIndex((c) => c.closest(".tile").contains(document.activeElement));
    if (at < 0) return;
    ev.preventDefault();
    const to = covers[Math.max(0, Math.min(covers.length - 1, at + step))];
    to.focus({ preventScroll: true });
    to.scrollIntoView({ block: "nearest", inline: "nearest", behavior: motion() ? "smooth" : "auto" });
  });
  if (window.ResizeObserver) new ResizeObserver(sync).observe(track);
  requestAnimationFrame(sync);
  return h("section.shelf" + cls, {},
    h("div.section-head", {}, h("h2", { text: title }), h("div.head-acts.shelf-nav", {}, prev, next)),
    track);
}

// A song as an artwork card. Tapping queues it; the round button plays it next.
function songTile(e) {
  const can = S.data.me.can_add, playing = !!S.data.player.now;
  const coverBtn = h("button.tile-cover", { type: "button", "aria-label": `Add ${e.title} to queue`, disabled: !can, on: { click: async () => { if (await enqueue(e.ref, "end")) tileAdded(coverBtn); } } },
    cover(e, "tile-art"));
  return h("div.tile", { title: [e.title, e.artist].filter(Boolean).join("\n") },
    h("div.tile-media", {}, coverBtn,
      can ? h("button.tile-play", { type: "button", title: playing ? "Play next" : "Play", "aria-label": playing ? "Play next" : "Play", on: { click: async (ev) => { const b = ev.currentTarget; if (await enqueue(e.ref, playing ? "next" : "end")) confirmed(b); } } }, icon("play")) : null),
    h("div.t1", { text: e.title }),
    h("div.t2", { text: e.artist || "" }));
}

// A check that pops over a cover once its song is queued.
function tileAdded(coverBtn) {
  const old = coverBtn.querySelector(".tile-check");
  if (old) old.remove();
  const mark = h("span.tile-check", { "aria-hidden": "true" }, icon("check"));
  coverBtn.append(mark);
  setTimeout(() => mark.remove(), 1400);
}

// A playlist as an artwork card. The round button plays it; the card opens it.
function playlistTile(p) {
  const can = S.data.me.can_add && p.tracks;
  const open = () => { S.openPlaylist = p.id; go(tabHref("playlists")); };
  const play = async () => {
    try { const x = await api(`/api/g/${S.guild}/playlists/${p.id}/play`, { json: {} }); toast(x.text); }
    catch (e) { toast(e.message, true); }
  };
  return h("div.tile", { title: `${p.name}\n${p.tracks} songs` },
    h("div.tile-media", {},
      h("button.tile-cover", { type: "button", "aria-label": p.name, "data-playlist": String(p.id), on: { click: open } }, collage(p, "tile-art")),
      can ? h("button.tile-play", { type: "button", title: "Play", "aria-label": `Play ${p.name}`, on: { click: play } }, icon("play")) : null),
    h("div.t1", { text: p.name }),
    h("div.t2", { text: `${p.tracks} songs` }));
}

// Recently played, each song once (cached for a minute so live updates don't refetch).
let historyCache = null;
async function recentItems() {
  if (historyCache && historyCache.guild === S.guild && performance.now() - historyCache.at < 60000) return historyCache.items;
  const r = await api(`/api/g/${S.guild}/history`);
  historyCache = { guild: S.guild, at: performance.now(), items: r.items };
  return r.items;
}

// The wash cross-fades: each cover gets its own layer, which fades in once the image has
// loaded while the previous one fades out.
function setWash(url) {
  const wash = $("#wash");
  if (!wash || (wash.dataset.url || "") === (url || "")) return;
  wash.dataset.url = url || "";
  for (const old of wash.children) { old.classList.remove("on"); setTimeout(() => old.remove(), 700); }
  if (!url) return;
  const layer = h("i");
  layer.style.backgroundImage = `url("${url.replace(/"/g, "")}")`;
  wash.append(layer);
  const img = new Image();
  img.referrerPolicy = "no-referrer";
  img.onload = img.onerror = () => requestAnimationFrame(() => layer.classList.add("on"));
  img.src = url;
}

const motion = () => !matchMedia("(prefers-reduced-motion: reduce)").matches;

// Screen-reader announcements for changes that happen without a click (new song, votes,
// loop and autoplay changed by someone else). A toast already speaks for itself.
let liveRegion = null, spoken = null;
function announce(text) {
  if (!liveRegion) { liveRegion = h("div.sr", { role: "status", "aria-live": "polite" }); document.body.append(liveRegion); }
  liveRegion.textContent = "";
  setTimeout(() => { liveRegion.textContent = text; }, 60);
}
function announceChanges(p) {
  const now = p.now ? [p.now.title, p.now.artist].filter(Boolean).join(", ") : "";
  const next = { now, loop: p.loop, autoplay: !!p.autoplay, votes: p.votes || 0, guild: S.guild };
  const was = spoken;
  spoken = next;
  if (!was || was.guild !== next.guild) return;
  const quiet = performance.now() - toastAt < 2500;
  const say = [];
  if (now && now !== was.now) say.push(`Now playing ${now}`);
  else if (!now && was.now) say.push("Nothing playing");
  if (!quiet && next.loop !== was.loop) say.push({ off: "Loop off", queue: "Looping the queue", track: "Looping this song" }[next.loop] || "");
  if (!quiet && next.autoplay !== was.autoplay) say.push(next.autoplay ? "Autoplay on" : "Autoplay off");
  if (next.votes > was.votes && now === was.now) say.push(`Skip votes ${next.votes} of ${p.votes_needed}`);
  if (say.filter(Boolean).length) announce(say.filter(Boolean).join(". "));
}

// ---------- routing ----------

function parsePath() {
  const m = location.pathname.match(/^\/g\/(\d+)(?:\/(\w+))?\/?$/);
  return m ? { guild: m[1], tab: m[2] || "player" } : { guild: null, tab: null };
}

// Moves inside one server cross-fade (and the capsule cover grows into Now playing) where
// the browser supports view transitions; opening another server just swaps.
function go(path) {
  if (location.pathname !== path) history.pushState({}, "", path);
  const { guild } = parsePath();
  if (document.startViewTransition && motion() && S.data && guild === S.guild) {
    document.startViewTransition(() => { S.vt = true; return route().finally(() => { S.vt = false; }); });
  } else route();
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

// The backdrop of the pages outside a server: a tilted wall of generated covers under a
// colour wash (the same markup as the server-rendered message page, see page.rs).
function mosaic() {
  return h("div.mosaic", { "aria-hidden": "true" }, Array.from({ length: 18 }, () => h("i")));
}

function landing(app) {
  const next = encodeURIComponent(location.pathname === "/" ? "/" : location.pathname);
  setWash(null);
  document.title = "Vidcue";
  app.replaceChildren(
    h("main.stage", {}, mosaic(), h("div.hero-card", {},
      h("img.logo", { src: "/static/icon.svg", alt: "" }),
      h("h1", { text: "Vidcue" }),
      h("a.btn.primary.lg", { href: `/login?next=${next}` }, icon("login"), "Log in with Discord"),
    )),
  );
}

function picker(app) {
  closeEvents();
  S.guild = null; S.data = null; setWash(null);
  document.title = "Vidcue";
  const tiles = S.guilds.map((g) => h("a.guild-tile", { href: `/g/${g.id}`, "data-nav": "", title: g.name }, guildIcon(g, "guild-icon", 256), h("span", { text: g.name })));
  const top = h("header.stage-top", {}, h("img.logo.sm", { src: "/static/icon.svg", alt: "" }), h("span.spacer"), avatar(S.me), logoutButton(false));
  app.replaceChildren(
    h("main.stage.picker-page", {}, mosaic(), top,
      tiles.length ? h("nav.picker", { "aria-label": "Servers" }, tiles)
        : h("div.empty-state.stage-empty", {},
          h("span.empty-icon", {}, icon("servers")),
          h("h3", { text: "No servers with Vidcue yet" }),
          logoutButton(true))),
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
  S.guild = id; S.data = null; S.idleWash = null;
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

const TABS = [
  ["player", "nowPlaying", "Now playing"],
  ["search", "search", "Search"],
  ["library", "library", "Library"],
  ["playlists", "playlists", "Playlists"],
  ["stats", "stats", "Stats"],
  ["settings", "settings", "Settings"],
];

function tabHref(t) { return `/g/${S.guild}${t === "player" ? "" : "/" + t}`; }

function renderShell() {
  const d = S.data;
  const sidebar = h("nav.sidebar", { "aria-label": "Sections" },
    h("a.side-guild", { href: "/", "data-nav": "", title: d.guild.name, "aria-label": "Servers" }, guildIcon(d.guild)),
    ...TABS.map(([t, ic, label]) => {
      const on = S.tab === t;
      return h("a.nav" + (on ? ".active" : ""), { href: tabHref(t), "data-nav": "", title: label, "aria-label": label, "aria-current": on ? "page" : null }, icon(on ? ic + "Solid" : ic));
    }),
    h("div.spacer"),
    h("div.side-me", { title: S.me.name }, avatar(S.me)),
  );
  const main = h("main.view.view-" + S.tab + (S.vt ? "" : ".enter"), { tabindex: "-1" });
  ({ player: viewPlayer, search: viewSearch, library: viewLibrary, playlists: viewPlaylists, stats: viewStats, settings: viewSettings })[S.tab](main);
  document.body.dataset.tab = S.tab;
  // Keyboard focus survives the redraw: back onto the same sidebar link, else the new view.
  const had = document.activeElement;
  const navHref = had && had.closest && had.closest(".sidebar a") ? had.getAttribute("href") : null;
  const inApp = had && had !== document.body && $("#app").contains(had);
  $("#app").replaceChildren(h("div.shell", {}, sidebar, main), h("div.capsule", { id: "capsule" }));
  if (navHref) { const a = sidebar.querySelector(`a[href="${navHref}"]`); if (a) a.focus(); }
  else if (inApp && !main.contains(document.activeElement)) main.focus({ preventScroll: true });
  for (const k of Object.keys(keys)) delete keys[k];
  updateLive();
}

// ---------- player view ----------

// Now Playing: artwork and controls on the left (sticky on wide screens), Up next on the right.
// Phones show one pane at a time (Now playing or Up next), switched by two icons on top.
let npPane = "now";
function viewPlayer(main) {
  const layout = h("div.np-layout" + (npPane === "queue" ? ".pane-queue" : ""));
  const seg = h("div.np-seg", {}, h("div.np-seg-pill", { role: "tablist", "aria-label": "View" },
    [["now", "nowPlaying", "Now playing"], ["queue", "queue", "Up next"]].map(([k, ic, label]) =>
      h("button.seg", { type: "button", role: "tab", id: "seg-" + k, "aria-label": label, title: label, "aria-selected": String(npPane === k), on: { click: () => showPane(k) } },
        icon(ic), k === "queue" ? h("span.count", { id: "seg-count" }) : null))));
  // Once rows scroll under it, the bar gets a solid backdrop and a hairline.
  const stuck = () => { if (!seg.isConnected) return window.removeEventListener("scroll", stuck); seg.classList.toggle("stuck", window.scrollY > 4); };
  window.addEventListener("scroll", stuck, { passive: true });
  layout.append(seg,
    h("section.np", { id: "np", "aria-label": "Now playing" }),
    h("section.upnext", { "aria-labelledby": "qhead" },
      h("button.qnow.hidden", { type: "button", id: "qnow", title: "Now playing", on: { click: () => showPane("now") } }),
      h("div.section-head", {}, h("h2", { id: "qhead", text: "Up next" }), h("div.head-acts", { id: "qactions" })),
      h("div.list", { id: "queue" })));
  main.append(layout, toTop());
}

function showPane(k) {
  npPane = k;
  const layout = $(".np-layout");
  if (!layout) return;
  layout.classList.toggle("pane-queue", k === "queue");
  for (const b of layout.querySelectorAll(".np-seg .seg")) b.setAttribute("aria-selected", String(b.id === "seg-" + k));
  window.scrollTo(0, 0);
}

// A round button that appears once the page is scrolled a screen down and goes back to the top.
function toTop() {
  const b = iconBtn("chevronUp", "Back to top", () => window.scrollTo({ top: 0, behavior: "smooth" }), { cls: "to-top" });
  const sync = () => { if (!b.isConnected) return window.removeEventListener("scroll", sync); b.classList.toggle("show", window.scrollY > innerHeight * 0.8); };
  window.addEventListener("scroll", sync, { passive: true });
  return b;
}

// The cover on a square stage. A 16:9 video frame is shown whole (no cropped heads) over a
// blurred, enlarged copy of itself that fills the bars.
function npArt(now) {
  const img = art([now.artwork_large, now.artwork], "np-art", true);
  const wrap = h("div.np-art-wrap" + (isVideoArt(now.artwork) ? ".letterbox" : ""), {}, img);
  if (img.tagName !== "IMG") return wrap;
  const fillImg = h("img.np-art-fill", { alt: "", "aria-hidden": "true", referrerpolicy: "no-referrer", decoding: "async" });
  wrap.prepend(fillImg);
  const fit = () => {
    const wide = img.naturalWidth / (img.naturalHeight || 1) > 1.2;
    wrap.classList.toggle("letterbox", wide);
    if (wide) fillImg.src = img.currentSrc || img.src;
  };
  img.addEventListener("load", fit);
  if (img.complete && img.naturalWidth) fit();
  return wrap;
}

function loopButton(p, me) {
  const nextLoop = { off: "queue", queue: "track", track: "off" }[p.loop] || "off";
  const label = { off: "Loop off", queue: "Loop queue", track: "Loop song" }[p.loop] || "Loop";
  return iconBtn(p.loop === "track" ? "repeatOne" : "repeat", label, () => act("loop", nextLoop), { cls: p.loop !== "off" ? "on" : "", disabled: !me.dj, pressed: p.loop !== "off" });
}

function autoplayButton(p, me) {
  return iconBtn("infinity", p.autoplay ? "Autoplay on" : "Autoplay off", () => act("autoplay", !p.autoplay), { cls: p.autoplay ? "on" : "", disabled: !me.dj, pressed: p.autoplay });
}

function volumeControl(p, me) {
  const vol = h("input.vol", { type: "range", min: "0", max: "200", value: String(p.volume), disabled: !me.dj, "aria-label": "Volume", title: `Volume ${p.volume}%` });
  vol.addEventListener("change", () => act("volume", +vol.value));
  return h("span.vol-wrap", {}, icon("volume"), rangeFill(vol));
}

function playButton(p, me, cls = "") {
  const now = p.now, playing = now && !p.paused;
  if (!p.connected && !now) {
    return h("button.icon-btn.play" + cls, { type: "button", title: "Join my voice channel", "aria-label": "Join my voice channel", disabled: !me.can_add, on: { click: () => act("join") } }, icon("headset"));
  }
  return h("button.icon-btn.play" + cls, { type: "button", title: playing ? "Pause" : "Play", "aria-label": playing ? "Pause" : "Play", disabled: !me.dj || !now, on: { click: () => act(playing ? "pause" : "resume") } }, icon(playing ? "pause" : "play"));
}

// A listener's skip button is a vote; the count sits on it while a vote is open.
function skipButton(p, me, cls = "") {
  const b = iconBtn("next", me.dj ? "Skip" : "Vote to skip", () => act("skip"), { cls: (p.votes ? "voting " : "") + cls, disabled: !p.now });
  if (p.votes) b.append(h("span.badge", { text: `${p.votes}/${p.votes_needed}` }));
  return b;
}

// Loop and autoplay as small read-only marks, for people who can't change them.
function modeMarks(p) {
  return [
    p.loop !== "off" ? h("span.mark", { title: p.loop === "track" ? "Looping this song" : "Looping the queue" }, icon(p.loop === "track" ? "repeatOne" : "repeat")) : null,
    p.autoplay ? h("span.mark", { title: "Autoplay on" }, icon("infinity")) : null,
  ];
}

function renderNowPlaying() {
  const box = $("#np");
  if (!box) return;
  const d = S.data, p = d.player, now = p.now, me = d.me;
  const { position_ms, ...rest } = p;
  if (!changed("np", [rest, me, Math.round(position_ms / 5000)])) return;
  box.parentElement.classList.toggle("idle", !now);
  if (!now) return renderStart(box, p, me);
  const seek = h("input", { type: "range", min: "0", max: String(p.duration_ms || 0), value: String(position()), disabled: !me.dj || p.live || !p.duration_ms, "aria-label": "Position" });
  seek.addEventListener("change", () => act("seek", String(Math.floor(seek.value / 1000))));
  seek.addEventListener("input", () => { seek.dataset.drag = "1"; $("#np-pos").textContent = fmt(+seek.value); });
  seek.addEventListener("change", () => delete seek.dataset.drag);
  rangeFill(seek);
  const who = now.autoplay ? "Autoplay" : now.requester ? `Added by ${now.requester}` : null;
  // DJs get the full transport; listeners get a vote-skip and read-only modes.
  const transport = me.dj
    ? h("div.np-transport", {},
      loopButton(p, me),
      iconBtn("prev", "Previous", () => act("previous")),
      playButton(p, me, ".xl"),
      skipButton(p, me),
      autoplayButton(p, me))
    : h("div.np-transport.listener", {}, skipButton(p, me, "vote"), h("span.marks", {}, modeMarks(p)));
  fill(box,
    npArt(now),
    h("div.np-meta", {},
      h("div.np-titles", { title: who || "" },
        h("h1.np-title", { text: now.title }),
        now.artist ? h("div.np-artist", { text: now.artist }) : null),
      h("div.progress" + (seek.disabled ? ".ro" : ""), {},
        seek,
        h("div.times", {}, h("span", { id: "np-pos", text: fmt(position()) }), p.live ? h("span.live-tag", {}, icon("live"), "Live") : h("span", { text: fmt(p.duration_ms) }))),
      transport,
      h("div.np-foot", {},
        p.channel ? h("span.np-sub", { title: "Voice channel" }, icon("headset"), p.channel) : h("span"),
        me.dj ? volumeControl(p, me) : null,
        me.dj ? iconBtn("stop", "Stop", () => act("stop")) : null),
    ),
  );
  seek.id = "np-seek";
}

// Nothing playing: a way in (search, join) and shelves to start something with one tap.
function renderStart(box, p, me) {
  const head = h("div.start-head", {},
    h("a.start-search", { href: `/g/${S.guild}/search`, "data-nav": "" }, icon("search"), h("span", { text: "Search or paste a link" })),
    !p.connected && me.can_add ? h("button.btn.start-join", { type: "button", title: "Join my voice channel", on: { click: () => act("join") } }, icon("headset"), "Join") : null,
    p.connected && p.channel ? h("span.np-sub", { title: "Voice channel" }, icon("headset"), p.channel) : null);
  const shelves = h("div.start-shelves", {}, skeleton("shelf"));
  fill(box, head, shelves);
  Promise.all([
    recentItems().catch(() => []),
    api(`/api/g/${S.guild}/playlists`).then((r) => r.playlists).catch(() => []),
  ]).then(([recent, lists]) => {
    if (!shelves.isConnected) return;
    const first = recent.find((e) => e.artwork) || lists.find((l) => l.artwork);
    S.idleWash = first ? first.artwork : null;
    if (!S.data.player.now) setWash(S.idleWash);
    fill(shelves,
      recent.length ? shelf("Recently played", recent.slice(0, 24).map(songTile), mostlyVideo(recent) ? ".wide" : "") : null,
      lists.length ? shelf("Playlists", lists.map(playlistTile)) : null,
      !recent.length && !lists.length ? h("div.empty-state", {}, h("span.empty-icon", {}, icon("note"))) : null);
  });
}

function renderQueue() {
  const list = $("#queue");
  if (!list) return;
  const d = S.data, me = d.me;
  if (S.dragging) return; // redrawn when the drag ends
  const now = d.player.now;
  if (!changed("queue", [d.queue, me, d.player.autoplay, now && [now.title, now.artist, now.artwork]])) return;
  // Up next on phones starts with the current song, which leads back to Now playing.
  const qnow = $("#qnow");
  if (qnow) {
    qnow.classList.toggle("hidden", !now);
    if (now) fill(qnow, art(now.artwork, "thumb"), trackText({ ...now, requester: null, autoplay: false }), h("span.eq", { "aria-hidden": "true" }, h("i"), h("i"), h("i")));
  }
  const segCount = $("#seg-count");
  if (segCount) segCount.textContent = d.queue.length ? String(d.queue.length) : "";
  // With nothing playing and nothing queued, the start shelves take the whole page.
  list.closest(".upnext").classList.toggle("hidden", !d.player.now && !d.queue.length);
  const head = $("#qhead");
  if (head) fill(head, "Up next", d.queue.length ? h("span.count", { text: String(d.queue.length) }) : null);
  // Listeners may remove only their own songs; the server enforces the same rule.
  const mine = (e) => me.can_add && e.requester_id && e.requester_id === S.me.id;
  const anyMine = d.queue.some(mine);
  fill($("#qactions"),
    me.can_add && (d.queue.length || d.player.now) ? iconBtn("save", "Save as playlist", saveQueue) : null,
    me.dj && d.queue.length > 1 ? iconBtn("shuffle", "Shuffle", () => act("shuffle")) : null,
    me.dj && d.queue.length ? iconBtn("trash", "Clear queue", async () => {
      const n = S.data.queue.length;
      if (await dialog({ icon: "trash", title: n === 1 ? "Clear 1 song?" : `Clear ${n} songs?`, ok: "Clear", okIcon: "trash", danger: true })) act("clear", "upcoming");
    }) : null,
    !me.dj && anyMine ? iconBtn("trash", "Remove my songs", async () => {
      if (await dialog({ icon: "trash", title: "Remove your songs?", ok: "Remove", okIcon: "trash", danger: true })) act("clear", "mine");
    }) : null,
  );
  if (!d.queue.length) {
    fill(list, h("div.empty-note", {}, icon(d.player.autoplay ? "infinity" : "note"), d.player.autoplay ? "Autoplay picks the next song." : "Queue is empty."));
    return;
  }
  const rows = document.createDocumentFragment();
  for (const [i, e] of d.queue.entries()) {
    const handle = me.dj ? h("button.drag", { type: "button", title: "Drag to move", "aria-label": "Drag to move" }, icon("drag")) : null;
    const el = h("div.row" + (me.dj ? ".dj" : ""), { "data-pos": String(i) },
      handle,
      art(e.artwork, "thumb"),
      trackText(e),
      h("div.dur", { text: e.duration_ms ? fmt(e.duration_ms) : "" }),
      rowActions(e, [
        me.dj && i > 0 ? ["playNext", "Play next", () => act("move", [e.index, d.queue[0].index])] : null,
        me.dj || mine(e) ? ["close", "Remove", () => act("remove", e.index)] : null,
      ]),
    );
    if (handle) handle.addEventListener("pointerdown", (ev) => startDrag(ev, el, list, dropQueue));
    rows.append(el);
  }
  list.replaceChildren(rows);
}

// Title over artist. Who added it lives in the tooltip; autoplay picks get a small icon.
function trackText(e, sub) {
  const who = e.autoplay ? "Autoplay" : e.requester ? `Added by ${e.requester}` : "";
  return h("div.t", { title: who },
    h("div.t1", { text: e.title }),
    h("div.t2", {}, e.autoplay ? icon("infinity") : null, sub !== undefined ? sub : e.artist || ""));
}

// A queue row was dropped: the queue removes, then inserts at the target's position (1-based),
// which is where the row we dropped on was. Show the new order at once; the server's update follows.
function dropQueue(from, to) {
  const q = S.data.queue;
  if (to !== from && q[from] && q[to]) {
    const base = q[0].index, src = q[from].index, dest = q[to].index;
    const [moved] = q.splice(from, 1);
    q.splice(to, 0, moved);
    q.forEach((e, i) => { e.index = base + i; });
    act("move", [src, dest]);
  }
  delete keys.queue;
  renderQueue();
}

// Drag a row by its handle (mouse and touch). The other rows slide apart to show where it
// lands; dropping calls onDrop(from, to) with positions in the list.
function startDrag(ev, el, list, onDrop) {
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
    onDrop(from, to);
  };
  handle.addEventListener("pointermove", move);
  handle.addEventListener("pointerup", end);
  handle.addEventListener("pointercancel", end);
}

async function saveQueue() {
  const v = await dialog({ icon: "save", title: "Save queue", ok: "Save", okIcon: "save", fields: [NAME_FIELD()] });
  if (!v) return false;
  try {
    const r = await api(`/api/g/${S.guild}/playlists`, { json: { name: v.name, from: "queue" } });
    toast(r.text);
    return true;
  } catch (e) { toast(e.message, true); return false; }
}

// Saves a pasted playlist or album link as a playlist without queueing it. The server
// keeps the link, so the playlist can be refreshed from its source later.
async function saveLink(link) {
  const v = await dialog({ icon: "save", title: "Save for later", ok: "Save", okIcon: "save", fields: [NAME_FIELD()] });
  if (!v) return false;
  toast("Saving…");
  try {
    const r = await api(`/api/g/${S.guild}/playlists`, { json: { name: v.name, from: "link", link } });
    toast(r.text);
    return true;
  } catch (e) { toast(e.message, true); return false; }
}

const isWebLink = (u) => /^https?:\/\//.test(u || "");
const hostOf = (u) => { try { return new URL(u).hostname.replace(/^(www|open|music)\./, ""); } catch { return ""; } };

const NAME_FIELD = (value = "") => ({ name: "name", icon: "playlists", placeholder: "Playlist name", value, max: 60 });

// The one dialog: an icon and a title, optional fields, one confirm button and a close icon.
// A centred card on wide screens, a bottom sheet on phones. Escape and the backdrop cancel,
// Tab stays inside, and focus goes back to the button that opened it. Resolves to the field
// values ({ name: "…" }) or to {} for a plain confirmation, and to null when cancelled.
function dialog({ icon: ic, title, fields = [], ok = "OK", okIcon = "check", danger = false }) {
  return new Promise((resolve) => {
    const opener = document.activeElement;
    const inputs = fields.map((f) => h("input", { type: "text", name: f.name, placeholder: f.placeholder, value: f.value || "", maxlength: String(f.max || 500), "aria-label": f.placeholder, autocomplete: "off", spellcheck: "false", enterkeyhint: "done" }));
    let done = false;
    const close = (result) => {
      if (done) return;
      done = true;
      window.removeEventListener("popstate", onBack);
      if (vv) { vv.removeEventListener("resize", fit); vv.removeEventListener("scroll", fit); }
      bg.classList.add("out");
      setTimeout(() => bg.remove(), 160);
      if (opener && opener.isConnected && opener.focus) opener.focus();
      else { const m = $("main.view"); if (m) m.focus({ preventScroll: true }); }
      resolve(result);
    };
    // Browser Back closes the dialog instead of leaving it over the next page.
    const onBack = () => close(null);
    window.addEventListener("popstate", onBack);
    // The on-screen keyboard shrinks the visual viewport, not the layout one: the backdrop
    // follows the visual viewport so the sheet and its fields stay above the keyboard.
    const vv = window.visualViewport;
    const fit = () => {
      bg.style.setProperty("--vv-top", vv.offsetTop + "px");
      bg.style.setProperty("--vv-h", vv.height + "px");
      if (form.contains(document.activeElement)) document.activeElement.scrollIntoView({ block: "nearest" });
    };
    const submit = (e) => {
      e.preventDefault();
      const out = {};
      for (const input of inputs) out[input.name] = input.value.trim();
      const empty = inputs.find((input) => !out[input.name]);
      if (empty) { empty.focus(); empty.closest(".dlg-field").classList.add("shake"); setTimeout(() => empty.closest(".dlg-field").classList.remove("shake"), 400); return; }
      close(out);
    };
    const form = h("form.dlg" + (danger ? ".danger" : ""), { role: "dialog", "aria-modal": "true", "aria-labelledby": "dlg-title", novalidate: true, on: { submit } },
      h("div.dlg-head", {},
        h("span.dlg-icon", {}, icon(ic)),
        h("h3", { id: "dlg-title", text: title }),
        iconBtn("close", "Close", () => close(null), { cls: "dlg-close" })),
      fields.length ? h("div.dlg-fields", {}, fields.map((f, i) => h("label.dlg-field", {}, icon(f.icon || "edit"), inputs[i]))) : null,
      h("button.btn.primary.dlg-ok", { type: "submit" }, icon(okIcon), ok));
    const bg = h("div.dlg-bg", { on: { click: (e) => { if (e.target === bg) close(null); } } }, form);
    bg.addEventListener("keydown", (e) => {
      if (e.key === "Escape") { e.preventDefault(); close(null); return; }
      if (e.key !== "Tab") return;
      const stops = [...form.querySelectorAll("button, input")].filter((el) => !el.disabled);
      const first = stops[0], last = stops[stops.length - 1];
      if (e.shiftKey && document.activeElement === first) { e.preventDefault(); last.focus(); }
      else if (!e.shiftKey && document.activeElement === last) { e.preventDefault(); first.focus(); }
    });
    document.body.append(bg);
    if (vv) { vv.addEventListener("resize", fit); vv.addEventListener("scroll", fit); fit(); }
    (inputs[0] || form.querySelector(".dlg-ok")).focus();
  });
}

// ---------- capsule ----------

function renderCapsule() {
  const box = $("#capsule");
  if (!box) return;
  const d = S.data, p = d.player, me = d.me, now = p.now;
  const { position_ms, ...rest } = p;
  if (!changed("capsule", [rest, me, S.tab])) return;
  const open = () => go(tabHref("player"));
  const mini = h("button.mini", { type: "button", title: "Open Now playing", "aria-label": "Open Now playing", on: { click: open } },
    now ? art([now.artwork], "cap-art", true) : h("div.cap-art.ph", {}, icon("note")),
    h("div.t", {}, h("div.t1", { text: now ? now.title : p.connected ? "Ready" : "Not in voice" }), h("div.t2", { text: now ? now.artist || "" : p.channel || me.voice || "" })));
  // Listeners see only what they can use: a vote-skip (and Join when the bot is idle).
  const canJoin = !p.connected && !now && me.can_add;
  fill(box,
    h("div.pbar", {}, h("div", { id: "cap-bar" })),
    mini,
    h("div.ctrl", {},
      me.dj ? iconBtn("prev", "Previous", () => act("previous"), { disabled: !now, cls: "wide-only" }) : null,
      me.dj || canJoin ? playButton(p, me) : null,
      now ? skipButton(p, me) : null,
    ),
    h("div.right", {},
      me.dj ? loopButton(p, me) : modeMarks(p),
      me.dj ? autoplayButton(p, me) : null,
      me.dj ? volumeControl(p, me) : null,
      iconBtn("chevronUp", "Open Now playing", open, { cls: "expand" }),
    ),
  );
  box.classList.toggle("idle", !now);
}

function updateLive() {
  if (!S.data) return;
  const now = S.data.player.now;
  // An open playlist tints the page with its own cover instead.
  if (!(S.tab === "playlists" && S.openPlaylist)) setWash(now ? now.artwork_large || now.artwork : S.tab === "player" ? S.idleWash : null);
  document.title = now ? `${now.title} · Vidcue` : "Vidcue";
  announceChanges(S.data.player);
  renderCapsule();
  if (S.tab === "player") { renderNowPlaying(); renderQueue(); }
  tick();
}

function tick() {
  if (!S.data) return;
  const p = S.data.player;
  const pos = position();
  const bar = $("#cap-bar");
  if (bar) bar.style.transform = `scaleX(${p.duration_ms && !p.live ? Math.min(1, pos / p.duration_ms) : 0})`;
  const seek = $("#np-seek");
  if (seek && !seek.dataset.drag) {
    seek.value = String(pos);
    seek.style.setProperty("--fill", p.duration_ms ? `${(100 * pos) / p.duration_ms}%` : "0%");
  }
  const label = $("#np-pos");
  if (label && !(seek && seek.dataset.drag)) label.textContent = fmt(pos);
}
setInterval(tick, 500);

// ---------- search ----------

const SOURCES = [["auto", "All"], ["ytmusic", "Songs"], ["youtube", "Videos"], ["library", "Library"]];
let searchSource = "auto";
let lastQuery = "";
function viewSearch(main) {
  const input = h("input", { type: "search", placeholder: "Search or paste a link", title: "Songs, or a YouTube, Spotify, Apple Music or Deezer link", value: lastQuery, "aria-label": "Search", autocomplete: "off" });
  const results = h("div.results", { id: "results" });
  let seq = 0;
  const run = async () => {
    const q = input.value.trim();
    const mine = ++seq;
    lastQuery = q;
    if (!q) return recent(results);
    if (/^https?:\/\//.test(q)) {
      fill(results, h("div.list", {}, row({ title: q, kind: "link", ref: q }, true)));
      return;
    }
    fill(results, skeleton("rows"));
    try {
      const r = await api(`/api/g/${S.guild}/search?q=${encodeURIComponent(q)}&source=${searchSource}`);
      if (mine !== seq) return;
      fill(results, r.results.length ? resultsView(r.results) : noResults(q, pick));
    } catch (e) { if (mine === seq) fill(results, h("div.empty-note", { text: e.message })); }
  };
  const pick = (k) => {
    searchSource = k;
    tabs.querySelectorAll(".tab").forEach((t) => { const on = t.dataset.source === k; t.classList.toggle("active", on); t.setAttribute("aria-pressed", String(on)); });
    run();
  };
  const tabs = h("div.tabs", { role: "group", "aria-label": "Source" }, ...SOURCES.map(([k, label]) =>
    h("button.tab" + (searchSource === k ? ".active" : ""), { type: "button", "data-source": k, "aria-pressed": String(searchSource === k), on: { click: () => pick(k) } }, label)));
  let timer = 0;
  input.addEventListener("input", () => { clearTimeout(timer); timer = setTimeout(run, 450); });
  input.addEventListener("keydown", (e) => { if (e.key === "Enter") { clearTimeout(timer); run(); } });
  main.append(h("div.searchbar", {}, icon("search"), input), h("div.chips-row", {}, tabs), results);
  setTimeout(() => input.focus(), 0);
  run();
}

// The best match as a big card next to the next few songs; the rest below as rows.
function resultsView(items) {
  const [top, ...more] = items;
  const can = S.data.me.can_add, playing = !!S.data.player.now;
  const isLib = searchSource === "library";
  const add = (pos) => enqueue(top.ref, pos, isLib ? "library" : undefined);
  const addQ = addBtn("addQueue", "Add to queue", () => add("end"), { disabled: !can });
  const card = h("div.top-result" + (can ? ".clickable" : "") + (isVideoArt(top.artwork) ? ".wide" : ""), { on: { click: async (ev) => { if (can && !ev.target.closest("button") && await add("end")) confirmed(addQ); } } },
    cover(top, "tr-art", true, true),
    h("div.tr-meta", {},
      h("div.tr-title", { text: top.title }),
      h("div.tr-sub", { text: top.artist || "" }),
      h("div.tr-acts", {},
        h("button.icon-btn.play", { type: "button", title: playing ? "Play next" : "Play", "aria-label": playing ? "Play next" : "Play", disabled: !can, on: { click: async (ev) => { const b = ev.currentTarget; if (await add(playing ? "next" : "end")) confirmed(b); } } }, icon("play")),
        addQ)));
  // "All" mixes songs and videos: songs as rows beside the top result, videos as a 16:9 shelf.
  // The rows beside the card and the rows below it share one heading style.
  const section = (cls, title, items, wide = "") => h("section." + cls, {},
    h("div.section-head", {}, h("h2", { text: title })),
    h("div.list" + wide, {}, items.map((e) => row(e))));
  const songs = more.filter((e) => e.kind !== "youtube"), videos = more.filter((e) => e.kind === "youtube");
  if (searchSource === "auto" && songs.length && videos.length) {
    return [
      h("div.results-top", {}, card, section("side", "Songs", songs.slice(0, 4))),
      songs.length > 4 ? section("results-more.more-songs", "More songs", songs.slice(4)) : null,
      shelf("Videos", videos.map(songTile), ".wide.videos"),
    ];
  }
  const wide = mostlyVideo(more) ? ".wide-thumbs" : "";
  const noun = { youtube: "videos", library: "files" }[searchSource] || (wide ? "videos" : "songs");
  const title = noun.charAt(0).toUpperCase() + noun.slice(1);
  return [
    h("div.results-top", {}, card, more.length ? section("side", title, more.slice(0, 4), wide) : null),
    more.length > 4 ? section("results-more", "More " + noun, more.slice(4), wide) : null,
  ];
}

function noResults(q, pick) {
  return h("div.empty-state", {},
    h("span.empty-icon", {}, icon("search")),
    h("h3", {}, "No results for ", h("q", { text: q })),
    h("div.tabs", {}, SOURCES.filter(([k]) => k !== searchSource).map(([k, label]) => h("button.tab", { type: "button", on: { click: () => pick(k) } }, label))));
}

// Empty search: recently played as an artwork shelf.
async function recent(box) {
  try {
    const items = await recentItems();
    if ($("#results") !== box || lastQuery) return;
    fill(box, items.length ? shelf("Recently played", items.slice(0, 30).map(songTile), mostlyVideo(items) ? ".wide" : "") : null);
  } catch { if (!lastQuery) box.replaceChildren(); }
}

function row(e, isLink) {
  const can = S.data.me.can_add;
  const local = e.kind === "local";
  const add = () => enqueue(e.ref, "end", isLink || local ? undefined : searchSource === "library" ? "library" : undefined);
  const acts = rowActions(e, [
    can ? ["playNext", "Play next", () => enqueue(e.ref, "next"), { add: true }] : null,
    can ? ["addQueue", "Add to queue", add, { add: true, cls: "keep" }] : null,
    // Anyone may save a link as a playlist, even outside a voice channel.
    isLink ? ["save", "Save for later", () => saveLink(e.ref)] : null,
  ]);
  return h("div.row" + (can ? ".clickable" : ""), { on: { click: async (ev) => { if (can && !ev.target.closest("button") && await add()) confirmed(acts.querySelector(".keep")); } } },
    cover(e, "thumb"),
    trackText(e, e.kind === "link" ? "" : e.artist || ""),
    h("div.dur", { text: e.duration_ms ? fmt(e.duration_ms) : "" }),
    acts,
  );
}

// Loading placeholders shaped like what is coming: rows, a shelf of cards, a playlist
// header, or settings groups.
function skeleton(kind = "rows", n = 6) {
  const line = (cls = "") => h("i.sk.sk-line" + cls);
  const rows = () => h("div.sk-rows", {}, Array.from({ length: n }, () => h("div.sk-row", {}, h("i.sk.sk-thumb"), h("div.sk-lines", {}, line(), line(".short")))));
  const cards = () => Array.from({ length: n }, () => h("div.sk-tile", {}, h("i.sk.sk-art"), line(), line(".short")));
  const parts = {
    rows,
    shelf: () => [line(".head"), h("div.sk-tiles", {}, cards())],
    cards,
    playlist: () => [h("i.sk.sk-hero"), rows()],
    form: () => [line(".head"), h("div.sk-blocks", {}, Array.from({ length: 4 }, () => h("i.sk.sk-block")))],
    stats: () => [h("i.sk.sk-hero.st-sk-hero"), h("i.sk.sk-block.st-sk-chart"), h("div.sk-blocks", {}, rows(), rows())],
  }[kind]();
  return kind === "cards" ? parts : h("div.skel.skel-" + kind, { role: "status", "aria-label": "Loading" }, parts);
}

// ---------- playlists ----------

function viewPlaylists(main) {
  if (S.openPlaylist) return viewPlaylist(main, S.openPlaylist);
  const grid = h("div.cards", {}, skeleton("cards"));
  const create = async (from) => {
    if (from === "queue") { if (await saveQueue()) load(); return; }
    const v = from === "link"
      ? await dialog({ icon: "link", title: "Import playlist", ok: "Import", okIcon: "add", fields: [{ name: "link", icon: "link", placeholder: "Spotify, Apple Music, Deezer or YouTube link" }, NAME_FIELD()] })
      : await dialog({ icon: "playlists", title: "New playlist", ok: "Create", okIcon: "add", fields: [NAME_FIELD()] });
    if (!v) return;
    toast(from === "link" ? "Importing…" : "Saving…");
    try {
      const r = await api(`/api/g/${S.guild}/playlists`, { json: { name: v.name, from, link: v.link } });
      toast(r.text);
      load();
    } catch (e) { toast(e.message, true); }
  };
  const load = async () => {
    try {
      const r = await api(`/api/g/${S.guild}/playlists`);
      if (!r.playlists.length) {
        fill(grid, h("div.empty-state", {}, h("span.empty-icon", {}, icon("playlists")),
          h("div.head-acts", {}, iconBtn("link", "Import a playlist link", () => create("link")), iconBtn("add", "New playlist", () => create("empty"), { cls: "filled" }))));
        return;
      }
      fill(grid, ...r.playlists.map(playlistTile));
    } catch (e) { fill(grid, h("div.empty-note", { text: e.message })); }
  };
  main.append(
    h("div.page-head", {}, h("h1", { text: "Playlists" }),
      h("div.head-acts", {},
        iconBtn("link", "Import a playlist link", () => create("link")),
        iconBtn("save", "Save queue as playlist", () => create("queue")),
        iconBtn("add", "New playlist", () => create("empty"), { cls: "filled" }))),
    grid);
  load();
}

async function viewPlaylist(main, id) {
  const back = () => { S.openPlaylist = null; renderShell(); };
  main.append(iconBtn("back", "Playlists", back, { cls: "back" }));
  const body = h("div", {}, skeleton("playlist"));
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
    // Editors drag rows to reorder; everyone can queue a single song from here.
    const list = h("div.list.pl-list");
    // Rows are addressed by item id: positions drift when the playlist holds songs this
    // build cannot read (the server leaves them out of the list).
    const drop = (from, to) => {
      if (from === to) return;
      const rowsNow = [...list.children], el = rowsNow[from];
      list.insertBefore(el, to > from ? rowsNow[to].nextSibling : rowsNow[to]);
      const next = el.nextElementSibling;
      post("move", { item: Number(el.dataset.item), before: next ? Number(next.dataset.item) : null });
    };
    const rows = r.items.map((e, i) => {
      const handle = p.can_edit && r.items.length > 1 ? h("button.drag", { type: "button", title: "Drag to move", "aria-label": "Drag to move" }, icon("drag")) : null;
      const el = h("div.row" + (handle ? ".dj" : ""), { "data-item": e.item },
        handle,
        art(e.artwork, "thumb"),
        trackText({ ...e, requester: null, autoplay: false }),
        h("div.dur", { text: e.duration_ms ? fmt(e.duration_ms) : "" }),
        rowActions(e, [
          can && e.link ? ["playNext", "Play next", () => enqueue(e.link, "next"), { add: true }] : null,
          can && e.link ? ["addQueue", "Add to queue", () => enqueue(e.link, "end"), { add: true }] : null,
          p.can_edit ? ["close", "Remove from playlist", () => post("remove", { item: e.item })] : null,
        ]));
      if (handle) handle.addEventListener("pointerdown", (ev) => startDrag(ev, el, list, drop));
      return el;
    });
    fill(list, rows);
    const lead = (p.covers && p.covers[0]) || p.artwork;
    setWash(lead);
    fill(body,
      h("section.pl-head", {},
        h("div.pl-band", { "aria-hidden": "true" }, lead ? art(lead, "pl-band-art", true) : genTile(p.name, "pl-band-art")),
        collage(p, "pl-art", true),
        h("div.pl-meta", {},
          h("h1.pl-title", { text: p.name }),
          h("div.pl-stats", {},
            h("span.stat", { title: `${p.tracks} songs` }, icon("note"), String(p.tracks)),
            p.duration_ms ? h("span.stat", { title: "Length" }, icon("clock"), dur(p.duration_ms)) : null,
            isWebLink(p.source_url) ? h("a.stat.pl-source", { href: p.source_url, target: "_blank", rel: "noopener noreferrer", title: "Saved from this link" }, icon("link"), hostOf(p.source_url) || "Source") : null),
          h("div.np-actions", {},
            h("button.icon-btn.play.xl", { type: "button", title: "Play", "aria-label": "Play", disabled: !can || !p.tracks, on: { click: () => play({}) } }, icon("play")),
            iconBtn("shuffle", "Shuffle", () => play({ shuffle: true }), { disabled: !can || !p.tracks }),
            iconBtn("playNext", "Play next", () => play({ position: "next" }), { disabled: !can || !p.tracks }),
            p.can_edit ? iconBtn("add", "Add songs", async () => { const v = await dialog({ icon: "add", title: "Add songs", ok: "Add", okIcon: "add", fields: [{ name: "query", icon: "search", placeholder: "Song or link" }] }); if (v) { toast("Adding…"); post("add", v); } }) : null,
            p.can_edit && isWebLink(p.source_url) ? iconBtn("refresh", "Update from the link", async () => {
              if (!(await dialog({ icon: "refresh", title: "Update from the link? This replaces edits made here.", ok: "Update", okIcon: "refresh", fields: [] }))) return;
              toast("Updating…"); post("refresh", {});
            }) : null,
            p.can_edit ? iconBtn("edit", "Rename", async () => { const v = await dialog({ icon: "edit", title: "Rename", ok: "Save", fields: [NAME_FIELD(p.name)] }); if (v) post("rename", v); }) : null,
            p.can_edit ? iconBtn("trash", "Delete playlist", async () => {
              if (!(await dialog({ icon: "trash", title: `Delete “${p.name}”?`, ok: "Delete", okIcon: "trash", danger: true }))) return;
              try { const x = await api(`/api/g/${S.guild}/playlists/${id}`, { method: "DELETE" }); toast(x.text); back(); }
              catch (e) { toast(e.message, true); }
            }) : null),
          can ? null : h("div.hint", {}, icon("headset"), "Join a voice channel to play it."))),
      rows.length ? list : h("div.empty-state", {}, h("span.empty-icon", {}, icon("playlists"))));
  };
  load();
}

// ---------- library ----------

// "Albums/Artist/01 Song.flac" -> title "Song", artist from "Artist - Song" or the folder.
function libraryMeta(e) {
  const path = String(e.ref || "").replace(/^local:/, "");
  const parts = path.split("/");
  const file = parts.pop() || e.title;
  const ext = (file.match(/\.(\w+)$/) || [, ""])[1].toUpperCase();
  let title = String(e.title).split("/").pop().replace(/^\d{1,3}[\s._-]+/, "");
  let artist = "";
  const dash = title.match(/^(.+?)\s+[-–]\s+(.+)$/);
  if (dash) [, artist, title] = dash;
  else if (parts.length) artist = parts[parts.length - 1];
  return { ...e, title, artist, ext };
}

let librarySort = "title";
function viewLibrary(main) {
  const input = h("input", { type: "search", placeholder: "Filter", "aria-label": "Filter library", autocomplete: "off" });
  const list = h("div.lib-list", {}, skeleton("rows", 8));
  const count = h("span.count");
  const acts = h("div.head-acts");
  let items = [];
  const draw = () => {
    if (!items.length) {
      fill(list, h("div.empty-state", {}, h("span.empty-icon", {}, icon("library")), input.value.trim() ? h("h3", {}, "No files match ", h("q", { text: input.value.trim() })) : null));
      return;
    }
    const key = librarySort === "artist" ? (e) => e.artist || "" : (e) => e.title;
    // Files without an artist go last in the artist view.
    const sorted = [...items].sort((a, b) => (librarySort === "artist" && !a.artist !== !b.artist ? (a.artist ? -1 : 1) : 0)
      || key(a).localeCompare(key(b), undefined, { sensitivity: "base", numeric: true }) || a.title.localeCompare(b.title));
    const groups = new Map();
    for (const e of sorted) {
      const g = librarySort === "artist" ? e.artist || "Other" : (/[\p{L}]/u.test(e.title.charAt(0)) ? e.title.charAt(0).toLocaleUpperCase() : "#");
      if (!groups.has(g)) groups.set(g, []);
      groups.get(g).push(e);
    }
    fill(list, [...groups].map(([g, rows]) => h("section.lib-group", {},
      h("div.lib-group-head", {},
        librarySort === "artist" ? genTile(g, "lib-avatar") : null,
        h("h2", { text: g }),
        librarySort === "artist" ? h("span.count", { text: String(rows.length) }) : null),
      h("div.list", {}, rows.map((e) => libraryRow(e))))));
  };
  const load = async () => {
    try {
      const r = await api(`/api/g/${S.guild}/library?q=${encodeURIComponent(input.value.trim())}`);
      items = r.results.map(libraryMeta);
      count.textContent = items.length ? String(items.length) : "";
      if (r.can_upload && !acts.firstChild) {
        const up = uploader(load, main);
        fill(acts, up.button);
        main.append(up.overlay, up.tray);
      }
      draw();
    } catch (e) { fill(list, h("div.empty-note", { text: e.message })); }
  };
  const sorts = h("div.tabs", { role: "group", "aria-label": "Sort" }, ...[["title", "A–Z"], ["artist", "Artist"]].map(([k, label]) =>
    h("button.tab" + (librarySort === k ? ".active" : ""), { type: "button", "aria-pressed": String(librarySort === k), on: { click: (e) => {
      librarySort = k;
      sorts.querySelectorAll(".tab").forEach((t) => { t.classList.toggle("active", t === e.currentTarget); t.setAttribute("aria-pressed", String(t === e.currentTarget)); });
      draw();
    } } }, label)));
  let timer = 0;
  input.addEventListener("input", () => { clearTimeout(timer); timer = setTimeout(load, 300); });
  main.append(
    h("div.page-head", {}, h("h1", {}, "Library", count), acts),
    h("div.lib-tools", {}, h("div.searchbar.sm", {}, icon("search"), input), sorts),
    list);
  load();
}

function libraryRow(e) {
  const r = row(e);
  // The tile follows the artist in A–Z (so one artist's files match) and the title otherwise.
  r.querySelector(".thumb").replaceWith(genTile(librarySort === "artist" ? e.title : e.artist || e.title, "thumb"));
  const t2 = r.querySelector(".t2");
  fill(t2, e.ext ? h("span.fmt", { text: e.ext }) : null, e.artist && librarySort !== "artist" ? h("span", { text: e.artist }) : null);
  return r;
}

// Upload: a button in the header, a drop overlay over the whole view while files are dragged
// in, and a small tray with the current file and its progress.
function uploader(reload, main) {
  const file = h("input.hidden", { type: "file", accept: "audio/*,.mp3,.flac,.ogg,.opus,.m4a,.wav,.aac", multiple: true });
  const button = h("span.upload-wrap", {}, iconBtn("upload", "Upload audio", () => file.click(), { cls: "filled" }), file);
  const overlay = h("div.drop-overlay", { "aria-hidden": "true" }, h("div.drop-card", {}, h("span.empty-icon", {}, icon("upload"))));
  const name = h("div.t1"), step = h("div.t2"), bar = h("div.bar", {}, h("div"));
  const tray = h("div.upload-tray", { role: "status", "aria-live": "polite" }, h("span.tray-icon", {}, icon("upload")), h("div.t", {}, name, step), bar);
  let busy = false;
  const send = async (files) => {
    files = files.filter((f) => f && f.name);
    if (!files.length || busy) return;
    busy = true;
    tray.classList.add("show");
    let done = 0;
    for (const [i, f] of files.entries()) {
      name.textContent = f.name;
      step.textContent = files.length > 1 ? `${i + 1}/${files.length}` : "";
      bar.firstChild.style.width = "0";
      try { await uploadOne(f, (pct) => (bar.firstChild.style.width = pct + "%")); done += 1; }
      catch (e) { toast(`${f.name}: ${e.message}`, true); }
    }
    if (done) toast(done === 1 ? "Uploaded " + files[0].name : `Uploaded ${done} files`);
    tray.classList.remove("show");
    busy = false;
    reload();
  };
  file.addEventListener("change", () => { send([...file.files]); file.value = ""; });
  const hasFiles = (e) => e.dataTransfer && [...e.dataTransfer.types].includes("Files");
  let depth = 0;
  main.addEventListener("dragenter", (e) => { if (!hasFiles(e)) return; e.preventDefault(); depth += 1; overlay.classList.add("show"); });
  main.addEventListener("dragover", (e) => { if (hasFiles(e)) e.preventDefault(); });
  main.addEventListener("dragleave", () => { depth = Math.max(0, depth - 1); if (!depth) overlay.classList.remove("show"); });
  main.addEventListener("drop", (e) => {
    if (!hasFiles(e)) return;
    e.preventDefault(); depth = 0; overlay.classList.remove("show");
    send([...e.dataTransfer.files]);
  });
  return { button, overlay, tray };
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
const SOURCE_ICONS = { local: "library", url: "link", radio: "live" };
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
const dayName = (ms) => new Date(ms).toLocaleDateString(undefined, { day: "numeric", month: "short", year: "numeric" });
// A small pill with the change against the period before, or null without one.
function change(now, before) {
  if (before == null || !before) return null;
  const pct = Math.round(((now - before) / before) * 100);
  const title = "Compared with the period before";
  if (pct === 0) return h("span.st-delta", { title, text: "±0%" });
  return h("span.st-delta" + (pct > 0 ? ".up" : ".down"), { title, "aria-label": `${pct > 0 ? "Up" : "Down"} ${Math.abs(pct)}%` },
    icon(pct > 0 ? "chevronUp" : "chevronDown"), h("span", { text: `${Math.abs(pct)}%` }));
}
// Widths and heights go through CSSOM: the CSP has no 'unsafe-inline', so style attributes are dropped.
function sized(el, props) {
  for (const [k, v] of Object.entries(props)) el.style.setProperty(k, v);
  return el;
}

function viewStats(main) {
  const body = h("div.stats", {}, skeleton("stats"));
  const tabs = h("div.tabs", { role: "tablist", "aria-label": "Period" }, ...RANGES.map(([k, label]) =>
    h("button.tab" + (statsRange === k ? ".active" : ""), { type: "button", role: "tab", "aria-selected": String(statsRange === k), on: { click: () => {
      statsRange = k;
      try { localStorage.setItem("statsRange", k); } catch { /* storage blocked */ }
      tabs.querySelectorAll(".tab").forEach((t, i) => { const on = RANGES[i][0] === k; t.classList.toggle("active", on); t.setAttribute("aria-selected", String(on)); });
      load();
    } } }, label)));
  main.append(h("div.page-head", {}, h("h1", { text: "Stats" })), h("div.chips-row", {}, tabs), body);
  let seq = 0;
  const load = async () => {
    const mine = ++seq;
    body.classList.add("loading");
    body.setAttribute("aria-busy", "true");
    try {
      const r = await api(`/api/g/${S.guild}/stats?range=${statsRange}&tz=${-new Date().getTimezoneOffset()}`);
      if (mine !== seq || !body.isConnected) return;
      renderStats(body, r);
    } catch (e) {
      if (mine === seq) fill(body, h("div.empty-note", { text: e.message }));
    }
    if (mine === seq) { body.classList.remove("loading"); body.removeAttribute("aria-busy"); }
  };
  load();
}

function renderStats(body, r) {
  const t = r.totals, p = r.previous;
  if (!t.plays) {
    return fill(body, h("div.empty-state.st-empty", {}, h("span.empty-icon", {}, icon("stats")), h("h3", { text: "Nothing played yet" })));
  }
  // Artwork for an artist: the cover of their best-placed song, if it made the list.
  const artFor = (name) => (r.top_songs.find((s) => s.artist === name && s.artwork) || {}).artwork;
  const lead = r.top_songs.find((s) => s.artwork);
  const skipRate = Math.round((100 * t.skipped) / t.plays);
  const tile = (ic, value, label, delta) => h("div.st-tile", {},
    h("span.st-tile-i", {}, icon(ic)),
    h("div.st-tile-v", { text: value }),
    h("div.st-tile-l", {}, h("span", { text: label }), delta));
  // Listening time is only recorded from schema 3 on; older plays have none. When the period
  // reaches back before that, say so next to the number and drop the comparison, which would
  // compare against a period with no listening time at all.
  const since = r.listened_since_ms;
  const partial = since == null || since > r.from_ms;
  const sinceText = since == null ? "not recorded yet" : `since ${dayName(since)}`;
  const hero = h("section.st-hero", {},
    lead && h("div.pl-band", { "aria-hidden": "true" }, art(lead.artwork, "pl-band-art")),
    h("div.st-big", {},
      h("div.st-hours", { text: hours(t.listened_ms), "aria-label": `${hours(t.listened_ms)} listened${partial ? `, ${sinceText}` : ""}` }),
      h("div.st-sub", {}, icon("headset"), h("span", { text: "listened" }),
        partial
          ? h("span.st-since", { title: "Listening time is recorded from this date on. Earlier plays count as plays only." }, icon("clock"), h("span", { text: sinceText }))
          : change(t.listened_ms, p && p.listened_ms))),
    h("div.st-tiles", {},
      tile("nowPlaying", num(t.plays), "plays", change(t.plays, p && p.plays)),
      tile("library", num(t.unique_songs), "songs", change(t.unique_songs, p && p.unique_songs)),
      tile("people", num(t.listeners), t.listeners === 1 ? "listener" : "listeners", change(t.listeners, p && p.listeners)),
      tile("next", `${skipRate}%`, "skipped", null)));
  fill(body,
    hero,
    timelineChart(r),
    h("div.st-grid", {},
      h("section.st-songs", {}, h("div.section-head", {}, h("h2", { text: "Top songs" })), topSongs(r.top_songs)),
      h("section", {}, h("div.section-head", {}, h("h2", { text: "Top artists" })),
        barList(r.top_artists.map((a) => ({ name: a.name, plays: a.plays, ms: a.listened_ms, lead: artFor(a.name) ? art(artFor(a.name), "st-ava") : genTile(a.name, "st-ava") }))))),
    heatmap(r.heatmap),
    h("div.st-grid.even", {},
      h("section", {}, h("div.section-head", {}, h("h2", { text: "Added by" })),
        barList(r.listeners.map((l) => ({ name: l.autoplay ? "Autoplay" : l.name, plays: l.plays, ms: l.listened_ms, muted: l.autoplay,
          lead: l.autoplay ? h("span.st-ava.ic", {}, icon("infinity")) : genTile(l.name, "st-ava") })))),
      h("section", {}, h("div.section-head", {}, h("h2", { text: "Sources" })),
        barList(r.sources.map((s) => ({ name: SOURCE_NAMES[s.name] || s.name, plays: s.plays, ms: s.listened_ms,
          lead: h("span.st-ava.ic", {}, icon(SOURCE_ICONS[s.name] || "note")) }))))),
  );
}

// Bars per day/week/month on a card: a recessive grid, a hover tooltip and a table view.
function timelineChart(r) {
  const pts = r.timeline.map(([start, plays, ms]) => ({ start, plays, ms }));
  const wrap = h("section.st-card.st-timeline");
  let asTable = false;
  const draw = () => {
    const metric = statsMetric;
    const val = (q) => (metric === "time" ? q.ms / 3600000 : q.plays);
    const show = (q) => (metric === "time" ? hours(q.ms) : `${num(q.plays)} ${q.plays === 1 ? "song" : "songs"}`);
    const max = Math.max(...pts.map(val), 0);
    const step = niceStep(max / 3);
    const top = step * 3;
    const toggle = h("div.tabs.sm", { role: "group", "aria-label": "Measure" }, ...[["time", "Hours"], ["plays", "Songs"]].map(([k, label]) =>
      h("button.tab" + (metric === k ? ".active" : ""), { type: "button", "aria-pressed": String(metric === k), on: { click: () => {
        statsMetric = k;
        try { localStorage.setItem("statsMetric", k); } catch { /* storage blocked */ }
        draw();
      } } }, label)));
    const tableBtn = iconBtn(asTable ? "stats" : "table", asTable ? "Show chart" : "Show table", () => { asTable = !asTable; draw(); }, { pressed: asTable });
    const grid = h("div.st-gridlines", { "aria-hidden": "true" }, ...[3, 2, 1, 0].map((i) =>
      h("div", {}, h("span", { text: metric === "time" ? `${fmtNum(step * i)} h` : fmtNum(step * i) }))));
    const tip = h("div.st-tip", { role: "status" });
    const bars = sized(h("div.st-bars"), { "grid-template-columns": `repeat(${pts.length}, minmax(0, 1fr))`, gap: `${pts.length > 60 ? 1 : pts.length > 31 ? 2 : 4}px` });
    bars.append(...pts.map((q) => {
      const pct = top ? (100 * val(q)) / top : 0;
      return h("div.col", { tabindex: "0", "aria-label": `${bucketLabel(q.start, r.bucket, true)}: ${show(q)}` },
        sized(h("div.bar" + (pct > 0 ? "" : ".zero")), { height: `${pct > 0 ? Math.max(pct, 1.5) : 0}%` }));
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
      const x = c.left + c.width / 2 - box.left + bars.offsetLeft;
      tip.style.left = `${Math.min(Math.max(x, 80), bars.offsetLeft + box.width - 80)}px`;
    };
    const hide = () => { tip.classList.remove("show"); bars.querySelectorAll(".col.hot").forEach((c) => c.classList.remove("hot")); };
    bars.addEventListener("pointermove", (e) => { const col = e.target.closest(".col"); if (col) showTip(col); });
    bars.addEventListener("pointerleave", hide);
    bars.addEventListener("focusin", (e) => { const col = e.target.closest(".col"); if (col) showTip(col); });
    bars.addEventListener("focusout", hide);
    const mid = pts[Math.floor((pts.length - 1) / 2)];
    const axis = h("div.st-axis", { "aria-hidden": "true" },
      h("span", { text: bucketLabel(pts[0].start, r.bucket) }),
      pts.length > 2 && h("span", { text: bucketLabel(mid.start, r.bucket) }),
      pts.length > 1 && h("span", { text: bucketLabel(pts[pts.length - 1].start, r.bucket) }));
    const table = h("div.st-table", {}, h("table", {},
      h("thead", {}, h("tr", {}, h("th", { text: r.bucket === "month" ? "Month" : r.bucket === "week" ? "Week of" : "Day" }), h("th", { text: "Listened" }), h("th", { text: "Songs" }))),
      h("tbody", {}, ...pts.slice().reverse().map((q) => h("tr", {}, h("td", { text: bucketLabel(q.start, r.bucket, true) }), h("td", { text: hours(q.ms) }), h("td", { text: num(q.plays) }))))));
    fill(wrap, h("div.st-card-head", {}, toggle, tableBtn),
      asTable ? table : [h("div.st-plot", {}, grid, bars, tip), axis]);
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

// Ranked rows with artwork; a click queues the song for people who may add.
function topSongs(songs) {
  if (!songs.length) return h("div.empty-note", { text: "—" });
  const can = S.data.me.can_add;
  const list = h("ol.list.st-ranked");
  sized(list, { "--rows": String(Math.ceil(songs.length / 2)) });
  list.append(...songs.map((s, i) => h("li.row.st-rank-row" + (can && s.ref ? ".clickable" : ""), {
    title: `${s.title}: ${num(s.plays)} ${s.plays === 1 ? "play" : "plays"}, ${hours(s.listened_ms)}`,
    on: { click: (ev) => { if (can && s.ref && !ev.target.closest("button")) enqueue(s.ref); } } },
    h("span.st-rank", { text: String(i + 1) }),
    art(s.artwork, "thumb"),
    h("div.t", {}, h("div.t1", { text: s.title }), h("div.t2", { text: s.artist || "" })),
    h("div.st-count", { text: num(s.plays) }),
  )));
  return list;
}

// Artwork or icon, the name, a proportional bar and the figure (a share of the leader).
function barList(items) {
  if (!items.length) return h("div.empty-note", { text: "—" });
  const max = Math.max(...items.map((x) => x.plays));
  return h("ol.st-bars-list", {}, ...items.map((x) => h("li" + (x.muted ? ".muted" : ""), { title: `${x.name}: ${num(x.plays)} plays, ${hours(x.ms)}` },
    x.lead,
    h("div.st-bl", {},
      h("div.st-bl-top", {}, h("span.st-bl-name", { text: x.name }), h("span.st-bl-val", { text: num(x.plays) })),
      h("div.st-bl-track", {}, sized(h("div"), { width: `${Math.max((100 * x.plays) / max, 1.5)}%` }))))));
}

// Weekday × hour of plays on a card, five white steps (zero is its own empty step).
function heatmap(grid) {
  const max = Math.max(...grid.flat());
  const level = (v) => (v === 0 ? 0 : Math.min(5, 1 + Math.floor((4 * v) / Math.max(max, 1))));
  let best = [0, 0, -1];
  grid.forEach((row, d) => row.forEach((v, hr) => { if (v > best[2]) best = [d, hr, v]; }));
  const hourName = (hr) => new Date(2000, 0, 1, hr).toLocaleTimeString(undefined, { hour: "numeric" });
  const table = h("div.st-heat", { role: "table", "aria-label": "Songs played by weekday and hour" },
    h("div.st-heat-row.st-heat-hours", { role: "row", "aria-hidden": "true" }, h("span"), ...Array.from({ length: 24 }, (_, hr) => h("span", { text: hr % 6 === 0 ? hourName(hr) : "" }))),
    ...grid.map((row, d) => h("div.st-heat-row", { role: "row" },
      h("span.st-heat-day", { role: "rowheader", text: WEEKDAYS[d] }),
      ...row.map((v, hr) => h("span.cell.l" + level(v) + (best[2] > 0 && d === best[0] && hr === best[1] ? ".peak" : ""), { role: "cell", title: `${WEEKDAYS[d]} ${hourName(hr)}: ${num(v)} ${v === 1 ? "song" : "songs"}`, "aria-label": `${WEEKDAYS[d]} ${hourName(hr)}: ${num(v)}` })))));
  const legend = h("div.st-legend", { "aria-hidden": "true" }, ...[0, 1, 2, 3, 4, 5].map((l) => h("span.cell.l" + l)));
  const peak = best[2] > 0 ? h("div.st-peak", { title: "Busiest hour" }, icon("live"), h("span", { text: `${WEEKDAYS[best[0]]} · ${hourName(best[1])}` })) : null;
  return h("section.st-card.st-heatcard", {},
    h("div.st-card-head", {}, h("h2", { text: "By hour" }), h("div.st-card-acts", {}, peak, legend)),
    h("div.st-heat-scroll", {}, table));
}

// ---------- settings ----------

const IDLE_STEPS = [0, 60, 120, 300, 600, 900, 1800, 3600, 7200, 21600, 86400];
function idleLabel(sec) {
  if (!sec) return "Never";
  if (sec % 3600 === 0) return `${sec / 3600} h`;
  if (sec >= 60 && sec % 60 === 0) return `${sec / 60} min`;
  return `${sec} s`;
}

// Settings in four groups (who can control it, playback, voting, voice). Editors get custom
// controls; everyone else reads the same rows as plain values. Save appears once something changed.
async function viewSettings(main) {
  main.append(skeleton("form"));
  let r;
  try { r = await api(`/api/g/${S.guild}/settings`); } catch (e) { main.replaceChildren(h("div.empty-note", { text: e.message })); return; }
  const s = r.settings, ro = !r.editable;
  let saved = JSON.stringify(s);
  const bar = h("div.save-bar.hidden");
  const dirty = () => {
    const clean = JSON.stringify(s) === saved;
    bar.classList.toggle("hidden", clean);
    main.classList.toggle("has-save", !clean);
  };
  const set = (key, v) => { s[key] = v; dirty(); };

  const toggle = (key) => h("label.switch", {}, h("input", { type: "checkbox", checked: !!s[key], on: { change: (e) => set(key, e.target.checked) } }), h("span"));
  const select = (key, options, label) => h("span.select", {},
    h("select", { "aria-label": label, on: { change: (e) => set(key, e.target.value === "" ? null : options.find((o) => String(o[0]) === e.target.value)[0]) } },
      options.map(([v, text]) => h("option", { value: v === null ? "" : String(v), text, selected: s[key] === v || (v === null && !s[key]) }))),
    icon("chevronDown"));
  const stepper = (key, min, max, label) => {
    const input = h("input", { type: "number", inputmode: "numeric", min: String(min), max: String(max), step: "1", value: String(s[key]), "aria-label": label });
    const clamp = (v) => Math.min(max, Math.max(min, Math.round(v) || min));
    const put = (v) => { input.value = String(clamp(v)); set(key, clamp(v)); sync(); };
    const down = iconBtn("minus", "Less", () => put(+input.value - 1));
    const up = iconBtn("add", "More", () => put(+input.value + 1));
    const sync = () => { down.disabled = +input.value <= min; up.disabled = +input.value >= max; };
    input.addEventListener("change", () => put(+input.value));
    sync();
    return h("span.stepper", {}, down, input, up);
  };
  const slider = (label, value, min, max, step, show, onInput) => {
    const out = h("output", { text: show(value) });
    const input = rangeFill(h("input", { type: "range", min: String(min), max: String(max), step: String(step), value: String(value), "aria-label": label, on: { input: (e) => { out.textContent = show(+e.target.value); onInput(+e.target.value); } } }));
    return h("span.slider", {}, input, out);
  };
  const idleOptions = [...new Set([...IDLE_STEPS, s.idle_leave_seconds])].sort((a, b) => a - b).map((v) => [v, idleLabel(v)]);

  // Read-only values.
  const name = (items, id, none) => (items.find((i) => i.id === id) || {}).name || none;
  const onOff = (key) => h("span.val" + (s[key] ? ".on" : ""), {}, s[key] ? icon("check") : icon("minus"));
  const roleName = name(r.roles, s.dj_role_id, "Everyone");
  const channelName = s.text_channel_id ? "#" + name(r.channels, s.text_channel_id, "?") : "Any";

  const field = (label, hint, control) => h("div.field" + (ro ? ".ro" : ""), { title: hint || null },
    h("label", { text: label }), typeof control === "string" ? h("span.val", { text: control }) : control);
  const group = (ic, title, ...fields) => h("section.set-group", {},
    h("h2.set-head", {}, h("span.set-icon", {}, icon(ic)), title),
    h("div.form", {}, fields));

  const groups = [
    group("shield", "Access",
      field("DJ role", "Without one, everyone can control playback", ro ? roleName : select("dj_role_id", [[null, "Everyone"], ...r.roles.map((x) => [x.id, x.name])], "DJ role")),
      field("Music channel", "Commands work only here", ro ? channelName : select("text_channel_id", [[null, "Any"], ...r.channels.map((x) => [x.id, "#" + x.name])], "Music channel"))),
    group("nowPlaying", "Playback",
      field("Default volume", null, ro ? `${s.default_volume}%` : slider("Default volume", s.default_volume, 0, 200, 5, (v) => `${v}%`, (v) => set("default_volume", v))),
      field("Autoplay", "Similar songs when the queue ends", ro ? onOff("autoplay") : toggle("autoplay")),
      field("Skip sponsors", "SponsorBlock on YouTube", ro ? onOff("sponsorblock") : toggle("sponsorblock"))),
    group("vote", "Voting",
      field("Votes to skip", "Share of listeners needed", ro ? `${Math.round(s.vote_skip_ratio * 100)}%` : slider("Votes to skip", Math.round(s.vote_skip_ratio * 100), 10, 100, 5, (v) => `${v}%`, (v) => set("vote_skip_ratio", v / 100))),
      field("Minimum votes", null, ro ? String(s.vote_skip_min) : stepper("vote_skip_min", 1, 100, "Minimum votes"))),
    group("headset", "Voice",
      field("Stay in voice", "Don't leave when idle", ro ? onOff("stay_24_7") : toggle("stay_24_7")),
      field("Leave after idle", null, ro ? idleLabel(s.idle_leave_seconds) : select("idle_leave_seconds", idleOptions, "Leave after idle"))),
  ];

  const save = h("button.btn.primary", { type: "button", on: { click: async () => {
    save.disabled = true;
    try { const x = await api(`/api/g/${S.guild}/settings`, { json: s }); toast(x.text || "Saved."); saved = JSON.stringify(s); dirty(); }
    catch (e) { toast(e.message, true); }
    save.disabled = false;
  } } }, icon("check"), "Save");
  fill(bar, iconBtn("close", "Discard changes", () => renderShell()), save);
  const g = S.data.guild;
  fill(main,
    h("div.page-head", {}, h("h1", { text: "Settings" }),
      ro ? h("span.lock", { title: "Only server managers can change these.", "aria-label": "Read only" }, icon("lock")) : null),
    h("div.account", {},
      avatar(S.me), h("span.who", { text: S.me.name }),
      S.guilds && S.guilds.length > 1 ? h("a.btn", { href: "/", "data-nav": "", title: "Switch server" }, guildIcon(g, "guild-icon xs"), h("span.guild-name", { text: g.name })) : null,
      logoutButton(false)),
    h("div.set-groups", {}, groups),
    ro ? null : bar);
}

route();
