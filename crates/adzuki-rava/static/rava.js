// Folds accounts, applies the filters as they change, and draws the charts from the page's own tables. The pages work
// without it, with every account open and the figures as tables. The numbers it shows are the tables' texts; it reads
// `data-n` only for where to draw.
"use strict";

// What the browser keeps between pages. Storage turned off or full, or a value spoiled, costs only the memory of
// choices: the page still works with its defaults.
const recall = (key, fallback) => {
  try { return JSON.parse(localStorage.getItem(key) ?? fallback); } catch { return JSON.parse(fallback); }
};
const remembered = (key) => {
  try { return localStorage.getItem(key); } catch { return null; }
};
const keep = (key, value) => {
  try { localStorage.setItem(key, value); } catch { /* remembered for this page only */ }
};

// the accounts opened or folded by hand; the others are folded
const KEY = "rava-open";
const chosen = new Map(recall(KEY, "[]"));
const keyOf = (row) => row.dataset.account ?? (row.dataset.wide ? `=${row.dataset.wide}` : `:${row.dataset.other}`);
const isOpen = (row) => chosen.get(keyOf(row)) ?? "open" in row.dataset;

// hides the rows under a folded account
function show(tbody) {
  let under = Infinity;
  for (const row of tbody.rows) {
    const depth = Number(row.dataset.depth);
    if (depth <= under) under = Infinity;
    row.hidden = depth > under;
    if (!row.hidden && "parent" in row.dataset && !isOpen(row)) under = depth;
  }
}

for (const row of document.querySelectorAll("tr[data-parent]")) {
  const key = keyOf(row);
  const button = document.createElement("button");
  button.type = "button";
  button.setAttribute("aria-label", row.cells[0].textContent);
  button.setAttribute("aria-expanded", String(isOpen(row)));
  button.addEventListener("click", () => {
    chosen.set(key, !isOpen(row));
    keep(KEY, JSON.stringify([...chosen]));
    button.setAttribute("aria-expanded", String(isOpen(row)));
    show(row.parentElement);
  });
  row.cells[0].prepend(button);
}
document.querySelectorAll(".tree tbody, .others tbody, .wide tbody").forEach(show);
// every account of the wide table at once
for (const table of document.querySelectorAll(".tree[data-fold]")) {
  const rows = [...table.querySelectorAll("tr[data-parent]")], button = document.createElement("button");
  if (!rows.length) continue;
  const name = () => { button.textContent = rows.some(isOpen) ? table.dataset.fold : table.dataset.unfold; };
  button.type = "button";
  button.className = "every-row";
  button.addEventListener("click", () => {
    const open = !rows.some(isOpen);
    for (const row of rows) {
      chosen.set(keyOf(row), open);
      row.querySelector("button").setAttribute("aria-expanded", String(open));
    }
    keep(KEY, JSON.stringify([...chosen]));
    for (const body of table.tBodies) show(body);
    name();
  });
  table.addEventListener("click", name);
  name();
  table.tHead.rows[0].cells[0].append(button);
}

const form = document.querySelector(".bar");
form.querySelector(".apply").classList.add("quiet");
// the interval stands by its chart, and is the form's all the same
document.addEventListener("change", (e) => { if (e.target.form === form) form.requestSubmit(); });

// where there is little room the pages and the filters open on a button
const opens = (b, on) => b.setAttribute("aria-expanded", String(on));
for (const b of document.querySelectorAll(".menu, .filters")) {
  b.addEventListener("click", () => opens(b, b.getAttribute("aria-expanded") !== "true"));
}
document.addEventListener("keydown", (e) => {
  const b = e.key === "Escape" && !e.isComposing && (e.target.closest?.("header") ? document.querySelector(".menu") : e.target.closest?.(".bar")?.querySelector(".filters"));
  if (!b || b.getAttribute("aria-expanded") !== "true") return;
  opens(b, false);
  b.focus();
});
new ResizeObserver(() => document.documentElement.style.setProperty("--bar", `${form.offsetHeight}px`)).observe(form);
document.querySelector(".versions [aria-current]")?.scrollIntoView({ block: "nearest" });
// A key an input method takes for itself: Safari sends the Enter that ends a composition after its end, as 229.
const composing = (e) => e.isComposing || e.keyCode === 229;
// Whether the arrows are in a field's list of suggestions: Enter takes one then, and is the browser's
let picking = false;
document.addEventListener("keydown", (e) => { if (e.target.list && /^Arrow(Up|Down)$/.test(e.key)) picking = true; }, true);
for (const over of ["input", "focusout"]) document.addEventListener(over, () => { picking = false; }, true);
// Enter sends the filters: in Safari the open list of suggestions would only close
form.addEventListener("keydown", (e) => {
  if (e.key !== "Enter" || composing(e) || picking || e.target.type !== "text") return;
  e.preventDefault();
  form.requestSubmit();
});

// Fava's keys: `g` and a letter goes to a page, `f` and a letter to a filter
const PAGES = {
  "income-statement": "i", "balance-sheet": "b", "trial-balance": "t", journal: "j", query: "q", holdings: "h",
  prices: "c", documents: "d", events: "e", statistics: "s", options: "o", errors: "x", editor: "E", import: "n",
};
const FIELDS = { t: "time", a: "account", f: "filter" };
const places = new Map();
for (const a of document.querySelectorAll("nav a")) {
  const key = PAGES[a.pathname.split("/").at(-2)];
  if (!key || places.has(key) || a.origin !== location.origin) continue;
  places.set(key, a);
  a.title = `g ${key}`;
}
for (const [key, name] of Object.entries(FIELDS)) {
  if (form.elements[name]?.type === "text") form.elements[name].title ||= `f ${key}`;
}
let before = "";
// what the keys do, said when ? is pressed, and what may follow a g or an f while one is waiting
const zh = document.documentElement.lang.startsWith("zh");
const choices = (first) => first === "g"
  ? [...places].map(([key, a]) => `${key} ${a.textContent.replace(/\d+$/, "").trim()}`)
  : Object.entries(FIELDS).filter(([, name]) => form.elements[name]).map(([key, name]) => `${key} ${form.elements[name].getAttribute("aria-label") || name}`);
const hint = document.createElement("div");
hint.className = "key-hint";
hint.setAttribute("role", "status");
hint.hidden = true;
document.body.append(hint);
let help;
const showHelp = () => {
  if (!help) {
    help = document.createElement("dialog");
    help.className = "put key-help";
    help.setAttribute("aria-label", zh ? "快捷键" : "Keyboard shortcuts");
    const rows = [["n", zh ? "记一笔" : "New entry"], ["g …", zh ? "转到页面" : "Go to a page"], ...choices("g").map((c) => [`g ${c.split(" ")[0]}`, c.slice(2)]),
      ["f …", zh ? "转到筛选框" : "Go to a filter"], ...choices("f").map((c) => [`f ${c.split(" ")[0]}`, c.slice(2)]), ["?", zh ? "显示这张表" : "Show this list"]];
    const table = document.createElement("table");
    for (const [k, v] of rows) {
      const tr = table.insertRow();
      const th = document.createElement("th");
      th.scope = "row";
      th.append(Object.assign(document.createElement("kbd"), { textContent: k }));
      tr.append(th);
      tr.insertCell().textContent = v;
    }
    const close = Object.assign(document.createElement("button"), { type: "button", textContent: zh ? "关闭" : "Close" });
    close.addEventListener("click", () => help.close());
    help.append(Object.assign(document.createElement("h2"), { textContent: zh ? "快捷键" : "Keyboard shortcuts" }), table, close);
    document.body.append(help);
  }
  help.showModal();
};
document.addEventListener("keydown", (e) => {
  const first = before;
  before = "";
  hint.hidden = true;
  if (e.ctrlKey || e.metaKey || e.altKey || e.target.closest?.("input, textarea, select")) return;
  if (document.querySelector("dialog[open]")) return;
  if (e.key === "?" && !first) showHelp();
  else if (e.key === "n" && !first) document.querySelector(".add")?.click();
  else if (first === "g") places.get(e.key)?.click();
  else if (first === "f" && form.elements[FIELDS[e.key]]) {
    e.preventDefault();
    const field = form.elements[FIELDS[e.key]];
    if (field.closest(".more")) opens(form.querySelector(".filters"), true);
    field.focus();
  } else {
    before = e.key;
    if ((e.key === "g" || e.key === "f") && !first) {
      hint.textContent = `${e.key} → ${choices(e.key).join(" · ")}`;
      hint.hidden = false;
    }
  }
});

// a ledger changed on disk is shown when asked, or by itself if it says so
const { base, changed } = document.body.dataset;
// the version this page shows, or the one its own changes made (edit.js), and how many of those are under way
let { version } = document.body.dataset, busy = 0;
const unsaved = () => document.querySelector("[data-dirty]") !== null;
// anything changed in a field and not yet applied, such as a filter typed and not run
const typed = () => [...document.querySelectorAll("input, textarea, select")].some((f) => {
  if (f.disabled || f.type === "hidden") return false;
  if (f.type === "checkbox" || f.type === "radio") return f.checked !== f.defaultChecked;
  if (f.tagName === "SELECT") return [...f.options].some((o) => o.selected !== o.defaultSelected);
  return f.value !== f.defaultValue;
}) || document.activeElement?.matches?.("input:not([type=checkbox], [type=radio]), textarea") === true;
let looking = false;
const look = setInterval(async () => {
  // one question at a time: a slow answer isn't asked again over itself
  if (document.hidden || busy || looking) return;
  looking = true;
  const now = await fetch(`${base}/version`).then((r) => (r.ok ? r.text() : version), () => version).finally(() => { looking = false; });
  if (now === version || busy) return;
  clearInterval(look);
  // what is typed and not saved isn't lost to it
  if ("reload" in document.body.dataset && !unsaved() && !typed() && !document.querySelector("iframe.entry-window") && !window.frameElement) return location.reload();
  const button = html("button", "changed", changed);
  button.type = "button";
  button.addEventListener("click", () => location.reload());
  document.body.append(button);
}, 3000);

// In the browser version the pages come from a worker, which keeps the version it was installed with. A phone's app is
// often brought back without being loaded again, so a new version is looked for whenever the page is shown, and once a
// new one has taken over the page says so, with the one press that shows it.
const sw = navigator.serviceWorker;
if (sw?.controller && !window.frameElement) {
  const update = () => sw.getRegistration().then((r) => r?.update()).catch(() => {});
  document.addEventListener("visibilitychange", () => { if (!document.hidden) update(); });
  update();
  sw.addEventListener("controllerchange", () => {
    if (document.querySelector(".changed.new-version")) return;
    const button = html("button", "changed new-version", zh ? "Rava 已更新，点此刷新" : "Rava was updated: reload");
    button.type = "button";
    button.addEventListener("click", () => location.reload());
    document.body.append(button);
  }, { once: true });
}

// ── the journal ──

const html = (tag, cls = "", ...kids) => {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  e.append(...kids);
  return e;
};

// Browser downloads may bypass the worker and go to the static host.
// Read the worker's attachment here and hand the browser a local URL.
if (document.body.dataset.exportError) {
  for (const link of document.querySelectorAll("a[download]")) {
    link.addEventListener("click", async (event) => {
      event.preventDefault();
      if (link.hasAttribute("aria-busy")) return;
      link.setAttribute("aria-busy", "true");
      if (link.nextElementSibling?.matches(".export-error")) link.nextElementSibling.remove();
      try {
        const r = await fetch(link.href, { redirect: "error" });
        const filename = /^attachment; filename\*=UTF-8''(.+)$/i.exec(r.headers.get("Content-Disposition") ?? "");
        if (!r.ok || !filename || /text\/html/i.test(r.headers.get("Content-Type"))) throw new Error();
        const a = html("a");
        a.download = decodeURIComponent(filename[1]);
        a.href = URL.createObjectURL(await r.blob());
        document.body.append(a);
        a.click();
        a.remove();
        setTimeout(() => URL.revokeObjectURL(a.href), 60000);
      } catch {
        const alert = html("span", "bad export-error", document.body.dataset.exportError);
        alert.setAttribute("role", "alert");
        link.after(alert);
      } finally {
        link.removeAttribute("aria-busy");
      }
    });
  }
}
document.querySelector(".clear-filters")?.addEventListener("click", () => {
  form.elements.account.value = form.elements.filter.value = "";
  form.requestSubmit();
});

const journal = document.querySelector(".journal");
if (journal) {
  const bar = document.querySelector(".show"), words = bar.dataset;
  const entries = [...journal.tBodies], inside = entries.filter((b) => b.rows.length > 1);
  const open = (body, on) => {
    body.rows[1].hidden = !on;
    body.querySelector("th button").setAttribute("aria-expanded", String(on));
  };
  for (const body of inside) {
    const button = document.createElement("button");
    button.type = "button";
    button.setAttribute("aria-label", words.details);
    body.rows[0].querySelector("th").prepend(button);
    body.rows[0].addEventListener("click", (e) => {
      if (!e.target.closest("a,input") && !String(getSelection())) open(body, body.rows[1].hidden);
    });
  }
  // what is chosen here stays chosen: the kinds of entries hidden, and whether each shows its postings
  const kept = recall("rava-journal", '{"hidden":["opened"],"details":false}');
  const keepIt = () => keep("rava-journal", JSON.stringify(kept));
  const box = html("div", "tabs");
  const toggle = (name, on, go) => {
    const b = html("button", "", name);
    b.type = "button";
    b.setAttribute("aria-pressed", String(on));
    b.addEventListener("click", () => {
      const now = b.getAttribute("aria-pressed") !== "true";
      b.setAttribute("aria-pressed", String(now));
      go(now);
      keepIt();
    });
    return b;
  };
  const groups = ["transactions", "pending", "flagged", "checks", "notes", "documents", "other", "opened"]
    .filter((g) => entries.some((b) => b.dataset.group === g));
  const filter = () => entries.forEach((b) => { b.hidden = groups.length > 1 && kept.hidden.includes(b.dataset.group); });
  if (groups.length > 1) {
    box.append(...groups.map((g) => toggle(words[g], !kept.hidden.includes(g), (on) => {
      kept.hidden = kept.hidden.filter((x) => x !== g).concat(on ? [] : [g]);
      filter();
    })));
  }
  for (const [i, button] of [...box.children].entries()) {
    if (entries.some(b => b.dataset.group === groups[i] && b.dataset.id && b.dataset.kind === "transaction")) button.dataset.eligible = "";
  }
  const all = (on) => { kept.details = on; inside.forEach((b) => open(b, on)); };
  // showing every entry's postings is a setting, not one more kind: it is drawn as a switch, apart from the kinds
  if (inside.length) {
    const details = toggle(words.details, kept.details, all);
    details.classList.add("switch");
    bar.prepend(details);
  }
  bar.prepend(box);
  filter();
  all(kept.details);
}

// ── drawing ──

const svg = (tag, at = {}, ...kids) => {
  const e = document.createElementNS("http://www.w3.org/2000/svg", tag);
  for (const [k, v] of Object.entries(at)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
};
// Routes, not translated labels, identify the pages across ledgers.
const pageIcons = {
  open: "M4 5h6l2 3h8v12H4zM4 11h16",
  overview: "M3 10 12 3l9 7v10H3z M8 16h8",
  "income-statement": "M3 20h18 M5 16v-5 M12 16V4 M19 16V8",
  "balance-sheet": "M12 3v17 M8 20h8 M4 6h16 M6 6l-4 8h8z M18 6l-4 8h8z",
  "trial-balance": "M4 4h16v16H4z M4 10h16 M11 10v10",
  payees: "M4 5h16v14H4z M8 10a2 2 0 1 0 4 0 2 2 0 1 0-4 0 M7 16q3-4 6 0 M15 10h2",
  statistics: "M10 3a9 9 0 1 0 11 11H10z M14 3v7h7a8 8 0 0 0-7-7z",
  journal: "M5 20V4h15v16z M9 4v16 M12 9h5 M12 13h4",
  accounts: "M3 5h18v14H3z M3 10h18 M6 15h4",
  planning: "M3 6h18v14H3z M3 10h18 M8 3v5 M16 3v5 M7 15l3 2 5-5",
  documents: "M3 5h7l2 3h9v12H3z M3 11h18",
  events: "M3 12h4l3-8 4 16 3-8h4",
  claims: "M5 3h14v18l-4-2-3 2-3-2-4 2z M9 8h6 M9 12h4",
  people: "M3 20a7 6 0 0 1 14 0 M6 8a4 4 0 1 0 8 0 4 4 0 1 0-8 0 M17 5q6 3 0 6 M18 14q4 1 4 6",
  import: "M12 3v12 M7 10l5 5 5-5 M4 15v5h16v-5",
  holdings: "M3 19h18 M3 15l7-7 4 4 7-8 M15 4h6v6",
  prices: "M3 3h9l9 9-9 9-9-9z M8 8h1",
  editor: "M4 16 16 4l4 4L8 20H4z M13 7l4 4",
  query: "M3 10a7 7 0 1 0 14 0 7 7 0 1 0-14 0 M15 15l6 6",
  history: "M3 4v6h6 M3 10a9 9 0 1 1 2 8 M12 7v5l3 2",
  sync: "M4 9a9 9 0 0 1 16 0 M20 4v5h-5 M20 15a9 9 0 0 1-16 0 M4 20v-5h5",
  options: "M3 7h6m4 0h8 M3 17h10m4 0h4 M9 5h4v4H9z M13 15h4v4h-4z",
  errors: "M12 3 2 20h20z M12 9v4 M12 16v.2",
};
for (const nav of document.querySelectorAll(".pages nav")) {
  const title = nav.querySelector("p");
  const toggle = html("button", "group-toggle", title.textContent);
  toggle.type = "button";
  opens(toggle, true);
  toggle.addEventListener("click", () => opens(toggle, toggle.getAttribute("aria-expanded") !== "true"));
  title.replaceWith(toggle);
  for (const link of nav.querySelectorAll("a")) {
    const d = pageIcons[link.pathname.split("/").at(-2)];
    if (d) link.prepend(svg("svg", { viewBox: "0 0 24 24", "aria-hidden": true }, svg("path", { d })));
  }
}
const swatch = (cls) => html("i", `swatch ${cls}`);

const tip = html("div", "tip");
tip.hidden = true;
document.body.append(tip);
const hideTip = () => { tip.hidden = true; };
function showTip(title, lines, x, y) {
  tip.replaceChildren(html("strong", "", title), ...lines.map(([cls, name, text]) =>
    html("div", "", ...(cls ? [swatch(cls)] : []), html("span", "", name), html("b", "", text))));
  tip.hidden = false;
  tip.style.left = `${Math.max(8, Math.min(innerWidth - tip.offsetWidth - 8, x + 14))}px`;
  tip.style.top = `${Math.max(8, y - tip.offsetHeight - 14)}px`;
}

// 1500 → 1.5k: for the axis alone
function short(n) {
  const a = Math.abs(n);
  const [d, unit] = a >= 1e9 ? [1e9, "B"] : a >= 1e6 ? [1e6, "M"] : a >= 1e3 ? [1e3, "k"] : [1, ""];
  return (n < 0 ? "\u2212" : "") + Number((a / d).toPrecision(4)) + unit;
}
function ticks(lo, hi) {
  const raw = (hi - lo) / 4;
  const p = 10 ** Math.floor(Math.log10(raw));
  const step = [1, 2, 2.5, 5, 10].map((m) => m * p).find((s) => s >= raw * 0.999);
  const out = [];
  for (let i = Math.ceil(lo / step - 1e-9); i * step <= hi + step * 1e-9; i++) out.push(i * step);
  return out;
}

// larger text makes the room around it larger too
const K = parseFloat(getComputedStyle(document.documentElement).fontSize) / 16;
const PAD = { l: 52 * K, r: 8, t: 12, b: 26 * K };
// the axes of a plot, and where its places are
function frame(w, h, lo, hi, names) {
  if (!(hi > lo)) hi = lo + 1;
  const root = svg("svg", { width: w, height: h, viewBox: `0 0 ${w} ${h}` });
  const y = (v) => PAD.t + ((hi - v) / (hi - lo)) * (h - PAD.t - PAD.b);
  for (const t of ticks(lo, hi)) {
    root.append(svg("line", { x1: PAD.l, x2: w - PAD.r, y1: y(t), y2: y(t), class: t === 0 ? "zero" : "grid-line" }));
    root.append(svg("text", { x: PAD.l - 8, y: y(t) + 4 * K, "text-anchor": "end" }, short(t)));
  }
  const band = (w - PAD.l - PAD.r) / Math.max(1, names.length);
  const x = (i) => PAD.l + band * (i + 0.5);
  // a place with no name gets no label; of the named, as many as fit side by side, none over another or cut at an edge
  const named = names.map((s, i) => [s, i]).filter(([s]) => s);
  const wide = (s) => s.length * 7.4 * K, gap = 10 * K;
  const widest = Math.max(0, ...named.map(([s]) => wide(s)));
  const apart = named.length > 1 ? (x(named.at(-1)[1]) - x(named[0][1])) / (named.length - 1) : Infinity;
  const every = Math.max(1, Math.ceil((widest + gap) / apart));
  let from = Infinity;
  // counted from the last, which is always said
  named.reverse().forEach(([s, i], n) => {
    if (n % every) return;
    const half = wide(s) / 2, at = Math.min(Math.max(x(i), PAD.l - 8 + half), w - 2 - half);
    if (at + half > from - gap) return;
    from = at - half;
    root.append(svg("text", { x: at, y: h - 6 * K, "text-anchor": "middle" }, s));
  });
  return { root, x, y, band, w, h };
}
// a place to point at for each interval, with the mouse or the keyboard
function targets(f, points, say, { pick, seen } = {}) {
  points.forEach((p, i) => {
    const [title, lines] = say(p);
    const r = svg("rect", {
      x: f.x(i) - f.band / 2, y: 0, width: f.band, height: f.h - PAD.b, class: "hit",
      tabindex: 0, role: pick ? "button" : "img",
      "aria-label": `${title} ${lines.map(([, n, t]) => `${n} ${t}`).join(" ")}`,
    });
    const at = (e) => {
      const b = r.getBoundingClientRect();
      seen?.(i);
      showTip(title, lines, e.clientX ?? b.left + b.width / 2, e.clientY ?? b.top + 60);
    };
    r.addEventListener("pointermove", at);
    r.addEventListener("focus", at);
    r.addEventListener("pointerleave", hideTip);
    r.addEventListener("blur", hideTip);
    if (pick) {
      r.addEventListener("click", () => pick(i));
      r.addEventListener("keydown", (e) => {
        if (e.key !== "Enter" && e.key !== " ") return;
        e.preventDefault();
        pick(i);
      });
    }
    f.root.append(r);
  });
}
// rounded at the value's end, flat where it stands
function bar(x, w, from, to) {
  const s = to < from ? 1 : -1;
  const r = Math.min(3, w / 2, Math.abs(to - from));
  return `M${x},${from}V${to + s * r}Q${x},${to} ${x + r},${to}H${x + w - r}Q${x + w},${to} ${x + w},${to + s * r}V${from}Z`;
}

const cell = (td) => ({ n: Number(td.dataset.n), text: td.textContent });
function read(table) {
  const heads = [...table.tHead.rows[0].cells].slice(1);
  const plain = (th) => th.dataset.key !== "budget" && !("budget" in th.dataset);
  const columns = heads.filter(plain).map((th) => ({
    key: th.dataset.key, name: th.textContent, cls: { category: th.className, source: th.className, "other-income": "rest" }[th.dataset.key] ?? th.dataset.key,
  }));
  const points = [...table.tBodies[0].rows].map((tr) => ({
    name: tr.dataset.point, href: tr.querySelector("a")?.href, cells: [...tr.cells].slice(1).filter((_, i) => plain(heads[i])).map(cell),
    // by currency on an account's page, of all the expenses on the income statement
    budgets: new Map([...tr.cells].slice(1).flatMap((td, i) => (plain(heads[i]) ? []
      : [[heads[i].dataset.budget ?? "", { n: Number(td.dataset.budget ?? td.dataset.n), text: td.textContent, name: heads[i].textContent }]]))),
  }));
  const sums = table.tFoot ? [...table.tFoot.rows[0].cells].slice(4).map(cell) : [];
  // income as a positive number, whichever way the ledger shows it
  return { columns, points, sums, up: "booked" in table.dataset ? -1 : 1, kind: table.dataset.kind, currency: table.dataset.currency };
}

// a day is named by its month and day, as a week's or a longer interval's first day is; a month or a year as it is
const label = (name) => (name.length > 10 || /^\d{4}-\d\d-\d\d$/.test(name) ? name.slice(5, 10) : name);
const lineOf = (points, f, at) => points.map((p, i) => `${i ? "L" : "M"}${f.x(i)},${f.y(at(p))}`).join("");

// what the budget allows, across the bar it is for
const limit = (f, i, width, v) => svg("path", { d: `M${f.x(i) - width / 2 - 4},${f.y(v)}h${width + 8}`, class: "limit" });
const budgetLine = (b) => (b ? [["limit", b.name, b.text]] : []);

// income above the line, expenses below it, the net profit across
function drawFlow(d, w, h, picked, pick) {
  const [income, expenses, net] = [0, 1, 2].map((k) => (p) => p.cells[k].n * (k === 1 ? 1 : d.up));
  const all = d.points.flatMap((p) => [income(p), -expenses(p), net(p), -(p.budgets.get("")?.n ?? 0), 0]);
  const f = frame(w, h, Math.min(...all) * 1.05, Math.max(...all) * 1.05, d.points.map((p) => label(p.name)));
  const width = Math.min(28, f.band * 0.5);
  d.points.forEach((p, i) => {
    const faint = picked !== null && picked !== i ? " faint" : "";
    for (const [v, cls] of [[income(p), "income"], [-expenses(p), "expenses"]]) {
      if (v) f.root.append(svg("path", { d: bar(f.x(i) - width / 2, width, f.y(0) - Math.sign(v), f.y(v)), class: `fill ${cls}${faint}` }));
    }
    const b = p.budgets.get("");
    if (b?.n) f.root.append(limit(f, i, width, -b.n));
  });
  f.root.append(svg("path", { d: lineOf(d.points, f, net), class: "line net" }));
  if (d.points.length <= 40) d.points.forEach((p, i) => f.root.append(svg("circle", { cx: f.x(i), cy: f.y(net(p)), r: 4, class: "dot net" })));
  targets(f, d.points, (p) => [p.name, [...d.columns.slice(0, 3).map((c, k) => [c.cls, c.name, p.cells[k].text]), ...budgetLine(p.budgets.get(""))]], { pick });
  return f.root;
}

// the columns of the expenses' categories, or of the income's sources: which each is, and its sign
function parts(d, income) {
  const keys = income ? ["source", "other-income"] : ["category", "rest"];
  return d.columns.map((c, k) => ({ ...c, k, up: income ? d.up : 1 })).filter((c) => keys.includes(c.key));
}
// each category's share of them all, as a ring: from the top, the largest first
function shareRing(items) {
  const gap = items.length > 1 ? 0.6 : 0;
  let at = 0;
  return svg("svg", { viewBox: "0 0 100 100", "aria-hidden": "true" }, ...items.map(({ cls, part }) => {
    const long = Math.max(part * 100 - gap, 0.4);
    const arc = svg("circle", { cx: 50, cy: 50, r: 43, pathLength: 100, class: cls, transform: "rotate(-90 50 50)",
      "stroke-dasharray": `${long} ${100 - long}`, "stroke-dashoffset": -at });
    at += part * 100;
    return arc;
  }));
}
// those on each other, in the same order and color everywhere; what was given back is below the line
function drawStack(d, income, w, h, picked, pick) {
  const cats = parts(d, income), all = income ? 0 : 1;
  const budget = (p) => (income ? undefined : p.budgets.get(""));
  const sum = (p, s) => cats.reduce((a, c) => a + Math.max(0, p.cells[c.k].n * c.up * s), 0);
  const lo = -Math.max(0, ...d.points.map((p) => sum(p, -1))), hi = Math.max(0, ...d.points.map((p) => Math.max(sum(p, 1), budget(p)?.n ?? 0)));
  const f = frame(w, h, lo * 1.05, hi * 1.05, d.points.map((p) => label(p.name)));
  const width = Math.min(36, f.band * 0.56);
  d.points.forEach((p, i) => {
    const at = { 1: 0, "-1": 0 };
    cats.forEach((c, k) => {
      const v = p.cells[c.k].n * c.up;
      if (!v) return;
      const s = Math.sign(v), from = f.y(at[s]) - s, to = f.y((at[s] += v));
      if ((from - to) * s < 1) return;
      const faint = picked !== null && picked !== i ? " faint" : "";
      const last = !cats.slice(k + 1).some((x) => p.cells[x.k].n * x.up * s > 0);
      const left = f.x(i) - width / 2;
      f.root.append(svg("path", { d: last ? bar(left, width, from, to) : `M${left},${from}V${to}h${width}V${from}Z`, class: `fill ${c.cls}${faint}` }));
    });
    const b = budget(p);
    if (b?.n) f.root.append(limit(f, i, width, b.n));
  });
  targets(f, d.points, (p) => [p.name, [...cats.map((c) => [c.cls, c.name, p.cells[c.k]]).filter((l) => l[2].n).reverse().map(([a, b, c]) => [a, b, c.text]), ["", d.columns[all].name, p.cells[all].text], ...budgetLine(budget(p))]], { pick });
  return f.root;
}

let shadeIndex = 0;
function shaded(root, path) {
  const id = "balance-dots-" + (++shadeIndex);
  root.append(svg("defs", {}, svg("pattern", { id, patternUnits: "userSpaceOnUse", width: 6, height: 6 },
    svg("circle", { cx: 3, cy: 3, r: 1, fill: "currentColor" }))));
  return svg("path", { d: path, fill: "url(#" + id + ")", opacity: 0.18 });
}

function drawLine(d, w, h) {
  const v = (p) => p.cells[0].n, vs = d.points.map(v);
  const lo = Math.min(0, ...vs), hi = Math.max(0, ...vs);
  // days over a few months are named by day; over longer, each month once, where it begins
  const days = d.points.map((p) => p.name), months = new Set(days.map((s) => s.slice(0, 7))).size;
  const names = days.length > months && months <= 3
    ? days.map((s) => (s.length > 7 ? s.slice(5, 10) : s))
    : days.map((s, i) => (i && s.slice(0, 7) === days[i - 1].slice(0, 7) ? "" : s.slice(0, 7)));
  const f = frame(w, h, lo * 1.05, hi * 1.05, names);
  const last = d.points.length - 1, path = lineOf(d.points, f, v);
  const cross = svg("line", { y1: PAD.t, y2: h - PAD.b, class: "cross", visibility: "hidden" });
  const dot = svg("circle", { r: 4, class: "dot worth" });
  const put = (i) => { dot.setAttribute("cx", f.x(i)); dot.setAttribute("cy", f.y(vs[i])); };
  put(last);
  f.root.append(shaded(f.root, `${path}V${f.y(0)}H${f.x(0)}Z`), svg("path", { d: path, class: "line worth" }), cross, dot);
  targets(f, d.points, (p) => [p.name, [["worth", d.columns[0].name, p.cells[0].text]]], {
    seen: (i) => { put(i); cross.setAttribute("x1", f.x(i)); cross.setAttribute("x2", f.x(i)); cross.setAttribute("visibility", "visible"); },
  });
  f.root.addEventListener("pointerleave", () => { put(last); cross.setAttribute("visibility", "hidden"); });
  // one point is no line: its value is written by it
  if (d.points.length === 1) f.root.append(svg("text", { x: f.x(0), y: f.y(vs[0]) - 10, "text-anchor": "middle", class: "point-value" }, d.points[0].cells[0].text));
  return f.root;
}

// rectangles as square as they get, their areas the numbers (squarified)
function lay(items, x, y, w, h) {
  const out = [];
  const left = items.filter((i) => i.n > 0).sort((a, b) => b.n - a.n);
  let sum = left.reduce((s, i) => s + i.n, 0);
  while (left.length && w > 0 && h > 0) {
    const side = Math.min(w, h), scale = (w * h) / sum;
    let n = 0, worst = Infinity, held = 0;
    while (n < left.length) {
      const s = (held + left[n].n) * scale;
      const r = Math.max(side * side * left[0].n * scale / (s * s), (s * s) / (side * side * left[n].n * scale));
      if (r > worst) break;
      worst = r;
      held += left[n++].n;
    }
    const thick = (held * scale) / side;
    let at = 0;
    for (const i of left.splice(0, n)) {
      const long = (i.n / held) * side;
      out.push(w >= h ? { i, x, y: y + at, w: thick, h: long } : { i, x: x + at, y, w: long, h: thick });
      at += long;
    }
    if (w >= h) { x += thick; w -= thick; } else { y += thick; h -= thick; }
    sum -= held;
  }
  return out;
}
// "1,384.75 CNY" as the amount and its currency, which stands back
function unitApart(text) {
  const at = text.lastIndexOf(" ");
  return at < 0 ? [text] : [text.slice(0, at + 1), html("i", "unit", text.slice(at + 1))];
}
// the accounts of a section that hold something themselves, under the top ones
function leaves(root, currency) {
  const tops = [];
  for (const row of document.querySelectorAll(`[data-root="${CSS.escape(root)}"] tr[data-depth]`)) {
    if (row.dataset.depth === "0") tops.push({ n: 0, items: [] });
    const n = [...row.querySelectorAll(".n")].find((e) => e.dataset.currency === currency);
    if ("parent" in row.dataset || !n || !(Number(n.dataset.n) > 0)) continue;
    const top = tops.at(-1), item = { n: Number(n.dataset.n), text: n.textContent, account: row.dataset.account, cls: row.querySelector("rect").getAttribute("class") };
    top.items.push(item);
    top.n += item.n;
  }
  return tops;
}
// the same accounts as rings, those at the top innermost, each arc as long as what it holds
function drawRings(root, currency, w, h) {
  const top = { n: 0, kids: [], account: root }, path = [top];
  for (const row of document.querySelectorAll(`[data-root="${CSS.escape(root)}"] tr[data-depth]`)) {
    const depth = Number(row.dataset.depth), n = [...row.querySelectorAll(".n")].find((e) => e.dataset.currency === currency);
    const parent = "parent" in row.dataset;
    const held = !parent && n ? Math.max(0, Number(n.dataset.n)) : 0;
    const node = { n: held, kids: [], account: row.dataset.account, text: n?.textContent ?? "", cls: row.querySelector("rect").getAttribute("class"), href: row.querySelector("a")?.href, name: row.querySelector("th > span:last-of-type")?.textContent.trim().split(":").at(-1) || row.dataset.account.split(":").at(-1) };
    path.length = depth + 1;
    path[depth]?.kids.push(node);
    path.forEach((p) => { p.n += held; });
    path.push(node);
  }
  const out = svg("svg", { width: w, height: h, viewBox: `${-w / 2} ${-h / 2} ${w} ${h}` });
  const deep = (n) => 1 + Math.max(0, ...n.kids.filter((k) => k.n > 0).map(deep));
  const rings = deep(top) - 1, size = Math.min(w, h) / 2 - 2, hole = size * 0.32, thick = (size - hole) / Math.max(1, rings);
  const at = (r, a) => `${r * Math.sin(a)},${-r * Math.cos(a)}`;
  const draw = (node, from, to, ring) => {
    let a = from, nth = 0;
    for (const k of node.kids.filter((x) => x.n > 0).sort((x, y) => y.n - x.n)) {
      // what has no colors of its own is told apart by shades of the one
      if (ring === 0) k.shade = Math.max(28, 80 - 18 * nth++); else k.shade = node.shade;
      // a whole circle has no two ends to draw an arc between
      const b = a + Math.min((k.n / node.n) * (to - from), Math.PI * 2 - 1e-4), big = b - a > Math.PI ? 1 : 0;
      const r = hole + ring * thick, s = r + thick - 1;
      const arc = svg("path", { d: `M${at(r, a)}L${at(s, a)}A${s},${s} 0 ${big} 1 ${at(s, b)}L${at(r, b)}A${r},${r} 0 ${big} 0 ${at(r, a)}Z`, class: `tile ring ${k.cls}`, role: "img", "aria-label": `${k.account} ${k.text}` });
      if (!/\bc[1-9]\b/.test(k.cls)) arc.style.setProperty("--shade", `${k.shade}%`);
      arc.addEventListener("pointermove", (e) => showTip(k.account, [["", "", k.text]], e.clientX, e.clientY));
      arc.addEventListener("pointerleave", hideTip);
      if (k.href) arc.addEventListener("click", () => { location.href = k.href; });
      out.append(arc);
      const name = k.name, middle = (a + b) / 2, c = r + thick / 2;
      const long = [...name].reduce((n, x) => n + (x > "\u2e80" ? 12 : 7), 0);
      if ((b - a) * c > long + 24 && thick > 18) {
        // along the ring where that is long enough, and never upside down
        const deg = (middle * 180) / Math.PI, low = deg > 90 && deg < 270;
        out.append(svg("text", { transform: `rotate(${deg}) translate(0,${-c})${low ? " rotate(180)" : ""}`, y: 4, "text-anchor": "middle", class: "on-tile" }, name));
      } else if ((b - a) * c > 16 && thick > long + 6) {
        const turn = (middle * 180) / Math.PI - 90;
        out.append(svg("text", { transform: `rotate(${turn}) translate(${c},0)${turn > 90 ? " rotate(180)" : ""}`, y: 4, "text-anchor": "middle", class: "on-tile" }, name));
      }
      draw(k, a, b, ring + 1);
      a = b;
    }
  };
  draw(top, 0, Math.PI * 2, 0);
  return out;
}
function drawTiles(tops, w, h) {
  const root = svg("svg", { width: w, height: h, viewBox: `0 0 ${w} ${h}` });
  for (const g of lay(tops, 0, 0, w, h)) {
    for (const c of lay(g.i.items, g.x, g.y, g.w, g.h)) {
      const { account, text, cls } = c.i, name = account.split(":").at(-1);
      const r = svg("rect", { x: c.x + 1, y: c.y + 1, width: Math.max(0, c.w - 2), height: Math.max(0, c.h - 2), rx: 2, class: `tile ${cls}`, role: "img", "aria-label": `${account} ${text}` });
      r.addEventListener("pointermove", (e) => showTip(account, [["", "", text]], e.clientX, e.clientY));
      r.addEventListener("pointerleave", hideTip);
      root.append(r);
      const wide = [...name].reduce((s, ch) => s + (ch > "\u2e7f" ? 12 : 7.5) * K, 18);
      if (c.w > wide && c.h > 24 * K) root.append(svg("text", { x: c.x + 9, y: c.y + 19 * K, class: "on-tile" }, name));
      if (c.w > Math.max(wide, text.length * 7 * K + 18) && c.h > 44 * K) root.append(svg("text", { x: c.x + 9, y: c.y + 36 * K, class: "on-tile" }, text));
    }
  }
  return root;
}

// ── the chart's card and the one beside it ──

function tabs(names, first, go) {
  const box = html("div", "tabs");
  names.forEach((name, i) => {
    const b = html("button", "", name);
    b.type = "button";
    b.setAttribute("aria-pressed", String(i === first));
    b.addEventListener("click", () => {
      [...box.children].forEach((x) => x.setAttribute("aria-pressed", String(x === b)));
      go(i);
    });
    box.append(b);
  });
  return box;
}

// draws again when its box gets another width
function plot(draw) {
  const box = html("div", "plot");
  let width = 0;
  const go = (again) => {
    const w = box.clientWidth;
    if (!w || (w === width && !again)) return;
    width = w;
    hideTip();
    box.replaceChildren(draw(w, 272 * K));
  };
  new ResizeObserver(() => go(false)).observe(box);
  return { box, again: () => go(true) };
}

// a dot for each event, a line for each kind of them
function drawEvents(kinds, w) {
  const row = 36 * K, h = kinds.length * row + PAD.b, left = Math.min(140 * K, w * 0.3);
  const root = svg("svg", { width: w, height: h, viewBox: `0 0 ${w} ${h}` });
  const days = kinds.flatMap((k) => k.items.map((i) => dayOf(i.day)));
  const from = Math.min(...days), span = Math.max(1, Math.max(...days) - from), wide = w - left - 24;
  const x = (day) => left + 12 + ((day - from) / span) * wide;
  const marks = Math.max(2, Math.min(7, Math.floor(wide / (90 * K))));
  for (let i = 0; i < marks; i++) {
    const day = from + (span * i) / (marks - 1);
    root.append(svg("text", { x: x(day), y: h - 6 * K, "text-anchor": i === 0 ? "start" : i === marks - 1 ? "end" : "middle" }, new Date(Math.round(day) * 864e5).toISOString().slice(0, span > 200 ? 7 : 10)));
  }
  kinds.forEach((k, at) => {
    const y = at * row + row / 2;
    root.append(svg("line", { x1: left, x2: w, y1: y, y2: y, class: "grid-line" }));
    root.append(svg("text", { x: 0, y: y + 4 }, k.name.length > 18 ? `${k.name.slice(0, 17)}…` : k.name));
    for (const i of k.items) {
      const dot = svg("circle", { cx: x(dayOf(i.day)), cy: y, r: 5, class: "dot worth", tabindex: 0, role: "img", "aria-label": `${i.day} ${k.name} ${i.text}` });
      const say = (e) => { const b = dot.getBoundingClientRect(); showTip(i.day, [["", i.text, ""]], e.clientX ?? b.left, e.clientY ?? b.top); };
      for (const on of ["pointermove", "focus"]) dot.addEventListener(on, say);
      for (const off of ["pointerleave", "blur"]) dot.addEventListener(off, hideTip);
      root.append(dot);
    }
  });
  return { root, h };
}

// the charts of plain tables: holdings, prices, events and a query's result
function drawList(kind) {
  const table = document.querySelector(".list"), rows = [...(table?.tBodies[0].rows ?? [])];
  if (kind === "events") {
    const kinds = [...document.querySelectorAll("[data-event]")].map((c) => ({
      name: c.dataset.event,
      items: [...c.querySelectorAll("tbody tr")].map((r) => ({ day: r.dataset.name, text: r.cells[1].textContent })),
    }));
    if (kinds.length === 1 && kinds[0].items.length === 1) return;
    card.hidden = false;
    const box = html("div", "plot");
    box.style.minHeight = `${kinds.length * 36 * K + PAD.b}px`;
    card.append(box);
    new ResizeObserver(() => { if (box.clientWidth) box.replaceChildren(drawEvents(kinds, box.clientWidth).root); }).observe(box);
    return;
  }
  if (kind === "prices") {
    const points = [...card.querySelectorAll("tr[data-point]")].map((r) => ({ name: r.dataset.point, cells: [cell(r.cells[1])] }));
    const chart = plot((w, h) => drawSteps(points, card.dataset.pair, w, h, true));
    card.querySelector(".tools").after(chart.box);
    const b = card.querySelector("button.candles");
    b?.addEventListener("click", async () => {
      const said = card.querySelector(".said");
      b.disabled = true;
      const r = await send("/edit/candles", { base: b.dataset.base, quote: b.dataset.quote });
      b.disabled = false;
      said.classList.toggle("bad", r.status !== 200);
      said.textContent = r.status === 200 ? "" : r.error;
      if (r.status === 200) candles(b, chart.box, r.days);
    });
    return;
  }
  const column = kind === "holdings" ? [...table.tHead.rows[0].cells].findIndex((c) => c.dataset.key === "market_value") : 1;
  const amount = (row, at, currency) => {
    const n = [...row.cells[at].querySelectorAll(".n")].find((e) => e.dataset.currency === currency);
    return n && { n: Number(n.dataset.n), text: n.textContent };
  };
  const counts = new Map();
  for (const row of rows) for (const n of row.cells[column].querySelectorAll(".n")) counts.set(n.dataset.currency, (counts.get(n.dataset.currency) ?? 0) + 1);
  const first = document.querySelector('[data-stat="value"] .n')?.dataset.currency;
  const currencies = [...counts.keys()].sort((a, b) => (b === first) - (a === first) || counts.get(b) - counts.get(a)).slice(0, 6);
  if (!currencies.length) return;
  let currency = currencies[0], tiles = false, owed = false;
  const both = kind === "holdings" && rows.some((r) => amount(r, column, currency)?.n > 0) && rows.some((r) => amount(r, column, currency)?.n < 0);
  const side_of = (list) => (both ? list.filter((i) => (i.n < 0) === owed) : list);
  // what the table calls it
  const called = (r) => r.querySelector("td [title]")?.textContent ?? r.dataset.name;
  const items = (at) => rows.map((r) => ({ account: called(r), cls: "c0", ...amount(r, at, currency) })).filter((i) => i.n);
  const chart = plot((w, h) => {
    if (kind === "holdings" && !tiles) {
      const list = side_of(items(column)).sort((a, b) => Math.abs(b.n) - Math.abs(a.n));
      const largest = Math.abs(list[0]?.n ?? 0);
      const rank = html("div", "rank allocation");
      for (const item of list) {
        // a long name breaks after a colon, not inside a word
        const name = html("span", "", ...item.account.split(/(?<=:)/).flatMap((part, i) => (i ? [document.createElement("wbr"), part] : [part])));
        rank.append(name, svg("svg", { viewBox: "0 0 100 8", preserveAspectRatio: "none", "aria-hidden": true },
          svg("rect", { width: Math.abs(item.n) / largest * 100, height: 8, class: item.n < 0 ? "expenses" : "income" })),
          html("span", "", ...unitApart(item.text)));
      }
      return rank;
    }
    if (kind === "steps") return drawSteps(items(column).map((i) => ({ name: i.account, cells: [i] })).sort((a, b) => (a.name < b.name ? -1 : 1)), currency, w, h);
    const all = side_of(items(column)), turned = all.every((i) => i.n < 0);
    return drawTiles(all.map((i) => ({ ...i, n: turned ? -i.n : i.n })).map((i) => ({ n: i.n, items: [i] })), w, h);
  });
  const again = () => {
    chart.again();
    if (kind !== "holdings") return;
    const gains = items(column + 1).sort((a, b) => b.n - a.n), most = Math.max(...gains.map((i) => Math.abs(i.n)), 0);
    side.hidden = !gains.length;
    card.classList.toggle("beside", gains.length > 0);
    side.replaceChildren(html("div", "tools", html("h2", "", side.dataset.gain)), html("div", "rank", ...gains.flatMap((i) => [
      html("span", "", i.account.split(":").at(-1)),
      svg("svg", { viewBox: "0 0 100 8", preserveAspectRatio: "none", "aria-hidden": "true" }, svg("rect", { width: (Math.abs(i.n) / most) * 100, height: 8, class: i.n > 0 ? "up" : "down" })),
      html("span", "", ...unitApart(i.text)),
    ])));
  };
  const tools = html("div", "tools");
  if (card.dataset.makeup) tools.append(html("h2", "", card.dataset.makeup));
  if (both) tools.append(tabs(document.documentElement.lang.startsWith("zh") ? ["资产", "负债"] : ["Assets", "Debts"], 0, (i) => { owed = i === 1; chart.again(); }));
  if (kind === "holdings") {
    tools.append(tabs(document.documentElement.lang.startsWith("zh") ? ["排行", "方块"] : ["Rank", "Tiles"], 0, i => {
      tiles = i === 1;
      chart.again();
    }));
  }
  if (currencies.length > 1) tools.append(tabs(currencies, 0, (i) => { currency = currencies[i]; again(); }));
  card.hidden = false;
  card.append(...(tools.childNodes.length ? [tools] : []), chart.box);
  again();
}

// a week's days as one: its first, highest, lowest and last price, under its last day
function weeks(days) {
  const out = [];
  let of = null;
  for (const [day, [first, high, low, last]] of days) {
    // the days since a Monday
    const week = Math.floor((dayOf(day) + 3) / 7), w = out.at(-1);
    if (week === of) { w[0] = day; w[1] = [w[1][0], Math.max(w[1][1], high), Math.min(w[1][2], low), last]; } else out.push([day, [first, high, low, last]]);
    of = week;
  }
  return out;
}
function drawCandles(days, words, w, h) {
  // as many as there is room for, the last ones
  const shown = days.slice(-Math.max(10, Math.floor((w - PAD.l - PAD.r) / (7 * K))));
  const low = Math.min(...shown.map((d) => d[1][2])), high = Math.max(...shown.map((d) => d[1][1])), room = (high - low) * 0.06 || high * 0.06;
  const f = frame(w, h, low - room, high + room, shown.map((d) => d[0].slice(2)));
  const wide = Math.max(2, Math.min(14, f.band * 0.64));
  shown.forEach(([, [first, top, bottom, last]], i) => {
    const up = last >= first, x = f.x(i), a = f.y(Math.max(first, last)), b = f.y(Math.min(first, last));
    // hollow when it rose, full when it fell: not by colour alone
    f.root.append(svg("path", { d: `M${x},${f.y(top)}V${a}M${x},${b}V${f.y(bottom)}`, class: `wick ${up ? "rose" : "fell"}` }),
      svg("rect", { x: x - wide / 2, y: a, width: wide, height: Math.max(1, b - a), class: `candle ${up ? "rose" : "fell"}` }));
  });
  const text = (n) => String(Number(n.toPrecision(6)));
  targets(f, shown.map(([name, prices]) => ({ name, prices })), (p) => [p.name, p.prices.map((n, k) => ["", words[3 + k], text(n)])]);
  return f.root;
}
// the prices the ledger has, or a year's days as they were at the market; those aren't kept
function candles(button, line, days) {
  const words = button.dataset.words.split("|"), legend = html("div", "legend", html("span", "", swatch("rose"), words[7]), html("span", "", swatch("fell"), words[8]));
  let view = 1;
  const chart = plot((w, h) => drawCandles(view === 2 ? weeks(days) : days, words, w, h));
  const go = (i) => {
    view = i;
    line.hidden = i !== 0;
    chart.box.hidden = legend.hidden = i !== 1 && i !== 2;
    chart.again();
  };
  line.after(chart.box);
  button.replaceWith(tabs(words.slice(0, 3), 1, go), legend);
  go(1);
}

// a click on a column's name sorts by it
for (const table of document.querySelectorAll(".list")) {
  const body = table.tBodies[0];
  if (table.matches(".payees")) {
    for (const row of body.rows) {
      if (!row.cells[1].textContent && !row.cells[2].textContent) row.cells[1].textContent = table.dataset.none;
    }
  }
  if (body.rows.length < 2) continue;
  if (table.dataset.sort) {
    const sort = html("select"), order = html("button", "", "↓");
    const heads = [...table.tHead.rows[0].cells];
    sort.setAttribute("aria-label", table.dataset.sort);
    sort.add(new Option(table.dataset.sort, ""));
    heads.forEach((th, i) => sort.add(new Option(th.textContent, String(i))));
    order.type = "button";
    order.hidden = true;
    const run = () => {
      if (!sort.value) { order.hidden = true; return; }
      const head = heads[Number(sort.value)];
      head.querySelector("button").click();
      order.hidden = false;
      order.textContent = head.getAttribute("aria-sort") === "ascending" ? "↑" : "↓";
      order.setAttribute("aria-label", head.textContent + " " + order.textContent);
    };
    sort.addEventListener("change", run);
    order.addEventListener("click", run);
    table.before(html("div", "sort-list", sort, order));
  }
  [...table.tHead.rows[0].cells].forEach((th, at) => {
    const button = html("button", "", th.textContent);
    button.type = "button";
    th.replaceChildren(button);
    button.addEventListener("click", () => {
      const number = th.classList.contains("num");
      const down = th.ariaSort ? th.ariaSort === "ascending" : number;
      for (const other of table.tHead.rows[0].cells) other.removeAttribute("aria-sort");
      th.setAttribute("aria-sort", down ? "descending" : "ascending");
      const key = (row) => {
        const n = row.cells[at].querySelector("[data-n]");
        return number ? (n ? Number(n.dataset.n) : null) : row.cells[at].textContent;
      };
      const total = [...body.rows].filter((r) => r.dataset.name === "total" && table.classList.contains("types"));
      const rows = [...body.rows].filter((r) => !total.includes(r)).map((r) => [key(r), r]);
      // what has no number stays last
      rows.sort(([a], [b]) => (a === null) - (b === null) || (a < b ? -1 : a > b ? 1 : 0) * (down ? -1 : 1));
      body.append(...rows.map((r) => r[1]), ...total);
    });
  });
}

// on the prices page the pair drawn above is marked in the list of pairs
const drawn = document.querySelector('#chart[data-draw="prices"]')?.dataset.pair;
if (drawn) {
  for (const a of document.querySelectorAll('.card.below a[href*="pair="]')) {
    if (new URL(a.href).searchParams.get("pair") === drawn) a.closest("tr")?.setAttribute("aria-current", "true");
  }
}

const ask = document.querySelector(".ask");
if (ask) {
  const field = ask.elements.query_string;
  field.addEventListener("keydown", (e) => {
    if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) { e.preventDefault(); ask.requestSubmit(); }
  });
  // the queries run in this browser, the last first
  const KEPT = "rava-queries", now = field.defaultValue.trim();
  let recent = recall(KEPT, "[]");
  if (now && !document.querySelector(".wrong")) {
    recent = [now, ...recent.filter((q) => q !== now)].slice(0, 20);
    keep(KEPT, JSON.stringify(recent));
  }
  const others = recent.filter((q) => q !== now);
  if (others.length) {
    ask.parentElement.append(html("details", "recent", html("summary", "", ask.dataset.recent), ...others.map((q) => {
      const a = html("a", "", q), to = new URL(location.href);
      to.searchParams.set("query_string", q);
      a.href = to;
      return a;
    })));
  }
}

// without amounts there is nothing to draw
if ("veiled" in document.body.dataset) document.getElementById("chart")?.remove();
const card = document.getElementById("chart");
const side = document.getElementById("side");
// an account: its balance as it changed, day by day, and its change in each interval
function track([balance, change]) {
  let c = 0, view = 0;
  const tools = html("div", "tools");
  // the points there is a number at
  const of = (d) => d.points.map((p) => ({ ...p, cells: [p.cells[c]], budget: p.budgets.get(d.columns[c].name) }));
  const chart = plot((w, h) => (view ? drawBars(of(change), change.columns[c].name, w, h)
    : drawSteps(of(balance).filter((p) => p.cells[0].text), balance.columns[c].name, w, h)));
  tools.append(tabs([card.dataset.balance, card.dataset.change], 0, (i) => { view = i; chart.again(); }));
  if (balance.columns.length > 1) tools.append(tabs(balance.columns.map((x) => x.name), 0, (i) => { c = i; chart.again(); }));
  tools.append(...card.querySelectorAll(".every"));
  card.prepend(tools, chart.box);
  chart.again();
}

const dayOf = (s) => Date.parse(`${s}T00:00:00Z`) / 864e5;
// the axis starts at nothing unless it is `near`: a price is read against itself
function drawSteps(points, name, w, h, near = false) {
  const root = () => svg("svg", { width: w, height: h });
  if (!points.length) return root();
  const v = points.map((p) => p.cells[0].n), t = points.map((p) => dayOf(p.name));
  const low = Math.min(...v), high = Math.max(...v), room = (high - low) * 0.08 || Math.abs(high) * 0.08;
  const f = near ? frame(w, h, low - room, high + room, []) : frame(w, h, Math.min(0, low) * 1.05, Math.max(0, high) * 1.05, []);
  const floor = near ? h - PAD.b : f.y(0);
  const from = t[0], span = Math.max(1, t.at(-1) - from), wide = w - PAD.l - PAD.r - 8;
  const x = (day) => PAD.l + ((day - from) / span) * wide;
  const marks = Math.max(2, Math.min(7, Math.floor(wide / (90 * K))));
  if (t.length > 1) {
    for (let i = 0; i < marks; i++) {
      const day = from + (span * i) / (marks - 1), s = new Date(Math.round(day) * 864e5).toISOString();
      f.root.append(svg("text", { x: x(day), y: h - 6 * K, "text-anchor": i === 0 ? "start" : i === marks - 1 ? "end" : "middle" }, s.slice(0, span > 200 ? 7 : 10)));
    }
  }
  const path = points.map((p, i) => (i ? `H${x(t[i])}V${f.y(v[i])}` : `M${x(t[0])},${f.y(v[0])}`)).join("");
  const cross = svg("line", { y1: PAD.t, y2: h - PAD.b, class: "cross", visibility: "hidden" });
  const dot = svg("circle", { r: 4, class: "dot worth" });
  const last = points.length - 1;
  let at = last;
  const put = (i) => {
    at = i;
    dot.setAttribute("cx", x(t[i]));
    dot.setAttribute("cy", f.y(v[i]));
    cross.setAttribute("x1", x(t[i]));
    cross.setAttribute("x2", x(t[i]));
  };
  put(last);
  f.root.append(shaded(f.root, `${path}V${floor}H${x(from)}Z`), svg("path", { d: path, class: "line worth" }), cross, dot);
  // one place to point at: the day before the pointer that changed it, or the arrow keys
  const hit = svg("rect", { x: PAD.l, y: 0, width: wide + 8, height: h - PAD.b, class: "hit", tabindex: 0, role: "slider", "aria-label": name, "aria-valuemin": 0, "aria-valuemax": last });
  const say = (i, px, py) => {
    put(i);
    cross.setAttribute("visibility", "visible");
    const text = points[i].cells[0].text;
    hit.setAttribute("aria-valuenow", i);
    hit.setAttribute("aria-valuetext", `${points[i].name} ${text}`);
    const b = f.root.getBoundingClientRect();
    showTip(points[i].name, [["worth", name, text]], px ?? b.left + x(t[i]), py ?? b.top + f.y(v[i]));
  };
  const leave = () => { hideTip(); put(last); cross.setAttribute("visibility", "hidden"); };
  hit.addEventListener("pointermove", (e) => {
    const day = from + ((e.clientX - f.root.getBoundingClientRect().left - PAD.l) / wide) * span;
    let lo = 0, hi = last;
    while (lo < hi) { const m = (lo + hi + 1) >> 1; if (t[m] <= day) lo = m; else hi = m - 1; }
    say(lo, e.clientX, e.clientY);
  });
  hit.addEventListener("pointerleave", leave);
  hit.addEventListener("focus", () => say(at));
  hit.addEventListener("blur", leave);
  hit.addEventListener("keydown", (e) => {
    const to = { ArrowLeft: at - 1, ArrowRight: at + 1, Home: 0, End: last }[e.key];
    if (to === undefined) return;
    e.preventDefault();
    say(Math.max(0, Math.min(last, to)));
  });
  f.root.append(hit);
  return f.root;
}

// a bar for each interval; one leads to that interval's page
function drawBars(points, name, w, h) {
  const v = points.map((p) => p.cells[0].n || 0);
  const all = [0, ...v, ...points.map((p) => p.budget?.n ?? 0)];
  const f = frame(w, h, Math.min(...all) * 1.05, Math.max(...all) * 1.05, points.map((p) => label(p.name)));
  const width = Math.min(36, f.band * 0.56);
  v.forEach((n, i) => {
    if (n) f.root.append(svg("path", { d: bar(f.x(i) - width / 2, width, f.y(0) - Math.sign(n), f.y(n)), class: `fill ${n > 0 ? "income" : "expenses"}` }));
    if (points[i].budget?.n) f.root.append(limit(f, i, width, points[i].budget.n));
  });
  targets(f, points, (p) => [p.name, [["", name, p.cells[0].text || "0"], ...budgetLine(p.budget)]], { pick: (i) => { location.href = points[i].href; } });
  return f.root;
}

function start(all) {
  let d = all[0], view = 0, picked = null;
  const text = card.dataset, tools = html("div", "tools"), legend = html("div", "legend");
  const flow = d.kind === "flow";
  const pick = (i) => { picked = picked === i ? null : i; again(); };
  const chart = plot((w, h) => {
    if (!flow) return drawLine(d, w, h);
    if (view === 3) return shape(w, h);
    return view ? drawStack(d, view === 2, w, h, picked, pick) : drawFlow(d, w, h, picked, pick);
  });
  // the makeup of the first section, as tiles or as rings, whichever was chosen last
  let rings = remembered("rava-makeup") !== "tiles";
  const shape = (w, h) => (rings ? drawRings(expensesRoot(), d.currency, w, h) : drawTiles(leaves(expensesRoot(), d.currency), w, h));
  const shapes = tabs([text.tiles, text.rings], Number(rings), (i) => {
    rings = i === 1;
    keep("rava-makeup", rings ? "rings" : "tiles");
    again();
  });
  const makeup = plot(shape);

  function again() {
    legend.replaceChildren(...(flow ? (view === 0 ? d.columns.slice(0, 3) : parts(d, view === 2)).map((c) => html("span", "", swatch(c.cls), c.name)) : []),
      ...(flow && view < 2 && d.points.some((p) => p.budgets.get("")?.n) ? [html("span", "", swatch("limit"), d.points[0].budgets.get("").name)] : []));
    if (flow) mode.classList.toggle("show-shapes", view === 3);
    chart.again();
    if (flow) rank();
    else makeup.again();
  }
  // the categories of the interval picked, or of them all; beside the income, its sources
  function rank() {
    const p = picked === null ? null : d.points[picked];
    const items = parts(d, view === 2).map((c) => ({ ...c, ...(p ? p.cells[c.k] : d.sums[c.k - 3]) })).filter((i) => i.n).sort((a, b) => b.n * b.up - a.n * a.up);
    const title = view === 2 ? side.dataset.income : side.dataset.expenses;
    const head = html("div", "tools", html("h2", "", p ? `${p.name} ${title}` : title));
    if (p) {
      const open = html("a", "", side.dataset.open), whole = html("button", "", side.dataset.whole);
      open.href = p.href;
      whole.type = "button";
      whole.addEventListener("click", () => pick(picked));
      head.append(html("div", "tabs", whole, open));
    }
    // a share is of what was spent or earned; a category given back more than it took has none
    const size = (i) => Math.max(0, i.n * i.up), whole = items.reduce((a, i) => a + size(i), 0);
    const said = p ? p.cells[view === 2 ? 0 : 1].text
      : document.querySelector(`[data-stat="${view === 2 ? "income" : "expenses"}"] b > .n[data-currency="${CSS.escape(d.currency)}"]`)?.firstChild.textContent.trim();
    side.replaceChildren(head, html("div", "shares",
      ...(whole ? [html("div", "share-ring", shareRing(items.filter(size).map((i) => ({ cls: i.cls, part: size(i) / whole }))), html("b", "", said ?? ""))] : []),
      html("div", "share-list", ...items.flatMap((i) => [
        html("span", "", swatch(i.cls), i.name),
        html("small", "", size(i) ? `${((size(i) / whole) * 100).toFixed(1)}%` : ""),
        html("span", "", i.text),
      ]))));
    // the chart keeps its width where only this currency has nothing
    side.hidden = !p && !all.some((x) => x.sums.some((s) => s.n));
  }

  if (flow) tools.append(tabs([text.flow, text.category, text.source, text.makeup], 0, (i) => { view = i; if (i === 3) picked = null; again(); }));
  else tools.append(html("h2", "", text.worth));
  if (all.length > 1) {
    const units = tabs(all.map((x) => x.currency), 0, (i) => { d = all[i]; picked = null; again(); });
    units.classList.add("chart-units");
    tools.append(units);
  }
  // Both controls size the same slot. Switching views cannot reflow the toolbar.
  const intervals = [...card.querySelectorAll(".every")];
  const mode = html("div", "chart-mode");
  if (flow) {
    mode.append(...intervals, shapes);
    tools.append(mode);
  } else tools.append(...intervals);
  const keys = flow ? [html("div", "tools keys", legend)] : [];
  if (!flow) {
    side.append(html("div", "tools", html("h2", "", side.dataset.makeup), shapes), makeup.box);
    side.hidden = !leaves(document.querySelector("[data-root]")?.dataset.root ?? "", d.currency).some((t) => t.n);
  }
  card.prepend(tools, ...keys, chart.box);
  again();
}
function expensesRoot() {
  return document.querySelector("[data-root]").dataset.root;
}

// the balance at the end of each month to come: as planned, and with the budgets spent too
function ahead(all) {
  let d = all[0];
  const tools = html("div", "tools", html("h2", "", card.dataset.title)), legend = html("div", "legend");
  const chart = plot((w, h) => {
    const v = d.points.flatMap((p) => p.cells.map((c) => c.n));
    const f = frame(w, h, Math.min(0, ...v) * 1.05, Math.max(0, ...v) * 1.05, d.points.map((p, i) => (i ? p.name.slice(2, 7) : p.name.slice(5))));
    d.columns.forEach((c, k) => f.root.append(svg("path", { d: lineOf(d.points, f, (p) => p.cells[k].n), class: `line ${c.cls}` })));
    d.columns.forEach((c, k) => d.points.forEach((p, i) => f.root.append(svg("circle", { cx: f.x(i), cy: f.y(p.cells[k].n), r: 4, class: `dot ${c.cls}` }))));
    targets(f, d.points, (p) => [p.name, d.columns.map((c, k) => [c.cls, c.name, p.cells[k].text])]);
    return f.root;
  });
  const again = () => {
    legend.replaceChildren(...(d.columns.length > 1 ? d.columns.map((c) => html("span", "", swatch(c.cls), c.name)) : []));
    chart.again();
  };
  if (all.length > 1) tools.append(tabs(all.map((x) => x.currency), 0, (i) => { d = all[i]; again(); }));
  tools.append(legend);
  card.prepend(tools, chart.box);
  again();
}

// Keep inline previews restricted to the same formats as Response::document.
function previewName(link) {
  if (link.origin !== location.origin || link.pathname !== base + "/document/") return;
  const name = new URL(link.href).searchParams.get("name")?.split("/").pop();
  if (/\.(pdf|png|jpe?g|gif|webp|txt|csv|md|bean|beancount)$/i.test(name)) return name;
}

document.addEventListener("click", e => {
  const link = e.target.closest('a[href*="/document/"]:not([download],.preview a,.paper-original)');
  if (!link || e.defaultPrevented || e.button || e.metaKey || e.ctrlKey || e.shiftKey || e.altKey ||
      !window.HTMLDialogElement?.prototype.showModal) return;
  const name = previewName(link);
  if (!name) return;
  e.preventDefault();
  const zh = document.documentElement.lang.startsWith("zh");
  const full = html("a", "", zh ? "打开原件" : "Open original");
  full.href = link.href;
  full.target = "_blank";
  full.rel = "noopener";
  const close = html("button", "", zh ? "关闭" : "Close");
  close.type = "button";
  const pane = html("dialog", "preview", html("div", "tools", html("strong", "", name), full, close));
  pane.setAttribute("aria-label", name);
  close.autofocus = true;
  close.addEventListener("click", () => pane.close());
  pane.addEventListener("close", () => pane.remove());
  pane.addEventListener("click", event => {
    if (event.target === pane) pane.close();
  });
  document.body.append(pane);
  pane.showModal();
  renderPaper(pane, link);
});

function renderPaper(pane, link) {
  const name = previewName(link);
  const zh = document.documentElement.lang.startsWith("zh");
  if (!name) {
    pane.append(html("p", "unavailable", zh ? "请打开原件查看此格式" : "Open the original to view this file."));
    return;
  }
  const image = /\.(png|jpe?g|gif|webp)$/i.test(name);
  const content = html(image ? "img" : "iframe");
  if (image) content.alt = name;
  content.title = name;
  pane.append(content);
  const failed = () => html("p", "unavailable", zh ? "无法预览，请打开原件。" : "Preview unavailable. Open the original file.");
  content.addEventListener("error", () => content.replaceWith(failed()));
  const inline = () => {
    if (!content.isConnected) return;
    if (/\.pdf$/i.test(name) && navigator.pdfViewerEnabled === false) content.replaceWith(failed());
    else if (/\.pdf$/i.test(name) && /Apple/.test(navigator.vendor) && navigator.maxTouchPoints > 1) fitPaper(content, link.href);
    else content.src = link.href;
  };
  // The native server can render PDF pages even when the embedded viewer cannot.
  if (!/\.pdf$/i.test(name) || document.body.dataset.exportError) return inline();
  const url = new URL(link.href);
  url.searchParams.set("page", "0");
  fetch(url).then(async response => {
    const count = response.ok && Number(await response.text());
    if (!Number.isSafeInteger(count) || count < 1) return inline();
    if (!content.isConnected) return;
    const pages = html("div", "preview-pages");
    for (let i = 1; i <= count; i++) {
      const img = html("img");
      img.loading = "lazy";
      img.alt = name + " (" + i + "/" + count + ")";
      img.addEventListener("error", () => img.replaceWith(failed()));
      url.searchParams.set("page", i);
      img.src = url.href;
      pages.append(img);
    }
    content.replaceWith(pages);
  }).catch(inline);
}

// Safari on a phone draws a PDF in a frame at its own size, a point to a pixel, on nothing. So the frame is made as wide as
// the file's first page, on white, and is scaled to the room there is.
async function fitPaper(frame, href) {
  const box = html("div", "paper-fit");
  frame.replaceWith(box);
  box.append(frame);
  let width = 595;
  try {
    const text = new TextDecoder("latin1").decode(await (await fetch(href)).arrayBuffer());
    const sides = text.match(/\/MediaBox\s*\[\s*(-?[\d.]+)\s+(-?[\d.]+)\s+(-?[\d.]+)\s+(-?[\d.]+)\s*\]/)?.slice(1).map(Number);
    const turned = /\/Rotate\s+(90|270)\b/.test(text);
    const across = sides && Math.abs(turned ? sides[3] - sides[1] : sides[2] - sides[0]);
    if (across >= 72 && across <= 5000) width = across;
  } catch { /* most are A4 */ }
  const fit = () => {
    const scale = box.clientWidth / width;
    if (!scale) return;
    frame.style.width = width + "px";
    frame.style.height = box.clientHeight / scale + "px";
    frame.style.transform = `scale(${scale})`;
  };
  fit();
  new ResizeObserver(fit).observe(box);
  frame.src = href;
}

// Keep the table's signs and precision in the tooltip. Plot spending and income on the same axis.
function trend(d, w, h, pick) {
  const values = [(p) => p.cells[0].n * d.up, (p) => p.cells[1].n];
  const numbers = [0, ...d.points.flatMap(p => values.map(at => at(p)))];
  const f = frame(w, h, Math.min(...numbers) * 1.08, Math.max(...numbers) * 1.08, d.points.map(p => label(p.name)));
  const dots = svg("pattern", { id: "trend-dots", patternUnits: "userSpaceOnUse", width: 6, height: 6 },
    svg("circle", { cx: 3, cy: 3, r: 1, fill: "currentColor" }));
  f.root.append(svg("defs", {}, dots));
  values.forEach((at, k) => {
    const line = lineOf(d.points, f, at);
    const cls = d.columns[k].cls;
    if (!k && line) f.root.append(svg("path", {
      d: line + "V" + f.y(0) + "H" + f.x(0) + "Z", fill: "url(#trend-dots)", opacity: 0.15,
    }));
    const open = d.points.length > 1 && d.points.at(-1).name === card.dataset.now;
    f.root.append(svg("path", { d: open ? lineOf(d.points.slice(0, -1), f, at) : line, class: "line " + cls }));
    if (open) {
      const n = d.points.length - 1, y = (i) => f.y(at(d.points[i]));
      f.root.append(svg("path", { d: `M${f.x(n - 1)},${y(n - 1)}L${f.x(n)},${y(n)}`, class: "line so-far " + cls }));
    }
    d.points.forEach((p, i) => f.root.append(svg("circle", {
      cx: f.x(i), cy: f.y(at(p)), r: p.name === card.dataset.now ? 5 : 3, class: "dot " + cls,
    })));
  });
  targets(f, d.points, p => [p.name, d.columns.map((c, k) => [k < 2 ? c.cls : "", c.name, p.cells[k].text])], { pick });
  return f.root;
}

function months(all) {
  let d = all[0], span = 12;
  const zh = document.documentElement.lang.startsWith("zh");
  const tools = html("div", "tools", html("h2", "", zh ? "收支趋势" : "Income and expenses"));
  const legend = html("div", "legend", ...d.columns.slice(0, 2).map(c => html("span", "", swatch(c.cls), c.name)));
  const chart = plot((w, h) => {
    const points = d.points.slice(-span);
    return trend({ ...d, points }, w, h, i => { location.href = points[i].href; });
  });
  if (all.length > 1) tools.append(tabs(all.map(x => x.currency), 0, i => { d = all[i]; chart.again(); }));
  if (all.some(x => x.points.length > 6)) tools.append(tabs(zh ? ["半年", "一年"] : ["6M", "1Y"], 1, i => {
    span = i ? 12 : 6;
    chart.again();
  }));
  tools.append(legend);
  card.prepend(tools, chart.box);
  chart.again();

  // A column of dots per month, only for a matching series and currency.
  for (const stat of document.querySelectorAll(".overview [data-stat]")) {
    const series = all.find(x => x.currency === stat.querySelector("b .n")?.dataset.currency);
    const k = series?.columns.findIndex(c => c.key === stat.dataset.stat);
    if (!series || k < 0) continue;
    const ns = series.points.map(p => p.cells[k].n * (k === 1 ? 1 : series.up));
    const scale = Math.max(...ns.map(Math.abs));
    if (!scale) continue;
    const strip = svg("svg", { class: "spark", viewBox: `0 0 ${series.points.length * 18} 48`, preserveAspectRatio: "xMinYMax meet", "aria-hidden": true });
    const signed = ns.some(n => n < 0);
    ns.forEach((n, i) => {
      const rows = Math.round(Math.abs(n) / scale * (signed ? 4 : 8));
      for (let j = 0; j < rows; j++) {
        const y = signed ? 24 - Math.sign(n) * (3 + 6 * j) : 45 - 6 * j;
        for (const dx of [3, 9, 15]) strip.append(svg("circle", { cx: i * 18 + dx, cy: y, r: 1.6 }));
      }
    });
    stat.append(strip);
  }
}

if (card?.dataset.draw === "months") {
  months([...card.querySelectorAll(".points")].map(read));
} else if (card?.dataset.draw) {
  drawList(card.dataset.draw);
} else if (card) {
  const all = [...card.querySelectorAll(".points")].map(read).filter((d) => d.points.length);
  if (all[0]?.kind === "forecast") ahead(all);
  else if (all[0]?.kind === "balance") track(all);
  else if (all.length) start(all);
}

// the form to open an account is asked for from the bar above the accounts, and not offered a second time under them
{
  const details = document.querySelector(".accounts .opening:not([open])");
  if (details && document.querySelector(".new-account")) details.hidden = true;
}
document.querySelector(".new-account")?.addEventListener("click", () => {
  const details = document.querySelector(".accounts .opening");
  details.hidden = false;
  details.open = true;
  details.scrollIntoView({ block: "center" });
  details.querySelector("input:not([type=hidden])")?.focus();
});
document.querySelector(".ask .example")?.addEventListener("click", () => {
  const q = document.querySelector(".ask textarea");
  // the example takes the box's place even after a run: what was there can be had back with undo
  q.select();
  if (!document.execCommand?.("insertText", false, q.placeholder)) q.value = q.placeholder;
  q.focus();
});

for (const box of document.querySelectorAll(".diagnostics")) {
  const field = box.querySelector("input");
  field.hidden = false;
  field.addEventListener("input", () => {
    const needle = field.value.trim().toLowerCase();
    for (const row of box.querySelectorAll("tbody tr")) row.hidden = !row.textContent.toLowerCase().includes(needle);
    box.querySelector("p").hidden = Boolean(box.querySelector("tbody tr:not([hidden])"));
  });
}

// Keep every amount in the server-rendered report. Pick one currency for
// the headline, and compare like with like in the rows beneath it.
for (const stats of document.querySelectorAll("[data-report-currency] > .stats")) {
  const columns = [...stats.children].map((box) => ({
    values: new Map([...box.querySelectorAll("b > .n")].map((n) => [n.dataset.currency, n])),
    changes: [...box.querySelectorAll("small > .n")],
    empty: html("b", "none", "—"),
    box,
  }));
  const units = new Set(columns.flatMap((c) => [...c.values.keys(), ...c.changes.map((n) => n.dataset.currency)]));
  if (units.size < 2) continue;
  // The chart and the card beside it follow the same choice. Their own one stays only where the two lists differ: a
  // currency of the last period alone has a change in the headline, and no points.
  const own = stats.parentElement.querySelector(".chart-units"), drawn = [...own?.children ?? []];
  if (own) own.hidden = drawn.length === units.size && drawn.every((b) => units.has(b.textContent));
  const select = (unit) => {
    for (const c of columns) {
      for (const [key, n] of c.values) n.parentElement.hidden = key !== unit;
      c.empty.hidden = c.values.has(unit);
      for (const n of c.changes) n.hidden = n.dataset.currency !== unit;
      if (c.changes.length) c.changes[0].parentElement.hidden = c.changes.every((n) => n.hidden);
    }
    for (const b of switches.children) b.setAttribute("aria-pressed", String(b.textContent === unit));
    drawn.find((b) => b.textContent === unit)?.click();
  };
  for (const c of columns) c.box.querySelector("p").after(c.empty);

  const switches = html("div", "tabs currencies");
  for (const unit of units) {
    const choice = html("button", "unit", unit);
    choice.type = "button";
    choice.addEventListener("click", () => select(unit));
    switches.append(choice);
  }
  stats.after(html("div", "whole currency-tools", switches));
  select(units.values().next().value);
  document.querySelector(".basis-units")?.setAttribute("hidden", "");
}

// The figures behind a chart open in a window of one size, which scrolls both ways: unfolded in place they would push
// the page down by a row for each day. A chart's currencies are switched in the window, so it has one button for them
// all. The tables themselves go there and back, so there is one of each. Without a script they unfold.
if (window.HTMLDialogElement?.prototype.showModal) for (const card of new Set([...document.querySelectorAll("details.figures")].map((f) => f.parentElement))) {
  const all = [...card.querySelectorAll(":scope > details.figures")].map((figures) => ({
    figures, table: figures.querySelector("table"), name: figures.querySelector("summary").textContent.trim(),
  })).filter((f) => f.table);
  if (!all.length) continue;
  const units = all.map((f) => f.table.dataset.currency ?? f.name.split(" ").at(-1));
  const summary = all[0].figures.querySelector("summary"), zh = document.documentElement.lang.startsWith("zh");
  if (all.length > 1) {
    summary.textContent = all[0].name.slice(0, -units[0].length).replace(/[\s·]+$/, "");
    for (const f of all.slice(1)) f.figures.hidden = true;
  }
  summary.setAttribute("aria-haspopup", "dialog");
  for (const f of all) for (const td of f.table.querySelectorAll("tbody td[data-n]")) td.classList.toggle("nil", Number(td.dataset.n) === 0);
  summary.addEventListener("click", (e) => {
    e.preventDefault();
    if (document.querySelector(".figures-window")) return;
    // it opens at the currency the chart shows
    const shown = [...card.querySelectorAll(".tabs [aria-pressed=true]")].map((b) => units.indexOf(b.textContent)).find((i) => i >= 0) ?? 0;
    const time = document.querySelector("main input[name=time]")?.value;
    const title = [document.querySelector("h1")?.textContent.trim(), time].filter(Boolean).join(" · ") || all[0].name;
    const close = html("button", "close", svg("svg", { viewBox: "0 0 24 24", "aria-hidden": "true" }, svg("path", { d: "M6 6l12 12M6 18 18 6" })));
    close.type = "button";
    close.setAttribute("aria-label", zh ? "关闭" : "Close");
    const body = html("div", "scroll");
    body.tabIndex = 0;
    // the arrow keys scroll it at once
    body.autofocus = true;
    body.setAttribute("role", "region");
    let now;
    const back = () => now?.figures.append(now.table);
    const show = (i) => {
      back();
      now = all[i];
      body.replaceChildren(now.table);
      body.scrollTo(0, 0);
      body.setAttribute("aria-label", now.name);
    };
    const pane = html("dialog", "figures-window", html("div", "tools", html("h2", "", title), ...(all.length > 1 ? [tabs(units, shown, show)] : []), close), body);
    pane.setAttribute("aria-label", title);
    show(shown);
    close.addEventListener("click", () => pane.close());
    pane.addEventListener("click", (event) => { if (event.target === pane) pane.close(); });
    pane.addEventListener("close", () => { back(); pane.remove(); });
    document.body.append(pane);
    pane.showModal();
  });
}

// Extra currencies should not move any of the rows below them.
for (const parts of document.querySelectorAll(".ranked .parts")) {
  const name = parts.previousElementSibling.textContent;
  const units = [...parts.querySelectorAll(".n")];
  const button = html("button", "more-units", "+" + units.length);
  button.type = "button";
  button.setAttribute("aria-label", name + " · " + parts.dataset.unit + " +" + units.length);
  button.setAttribute("aria-haspopup", "dialog");
  parts.hidden = true;
  parts.before(button);
  button.addEventListener("click", () => {
    const close = html("button", "", parts.dataset.close);
    const dialog = html("dialog", "put", html("div", "tools", html("h2", "", name), close),
      ...units.map((n) => n.cloneNode(true)));
    dialog.setAttribute("aria-label", name);
    close.addEventListener("click", () => dialog.close());
    dialog.addEventListener("close", () => dialog.remove());
    document.body.append(dialog);
    dialog.showModal();
  });
}

// A lot may have a cost, date and a quoted label containing commas.
// Only align plain unit balances. Leave everything else verbatim.
function plainUnits(text) {
  const values = new Map();
  if (text === "0") return values;
  for (const item of text.split(", ")) {
    const pair = /^(-?\d[\d,]*(?:\.\d+)?) (\S+)$/.exec(item);
    if (!pair || values.has(pair[2])) return null;
    values.set(pair[2], pair[1]);
  }
  return values;
}

function unitChange(before, after, sum = false) {
  // Subtract in integer minor units, retaining the ledger's precision.
  const grouped = /,/.test(before + after);
  before = before.replaceAll(",", "");
  after = after.replaceAll(",", "");
  const places = (s) => s.split(".")[1]?.length ?? 0;
  const scale = Math.max(places(before), places(after));
  const exact = (s) => BigInt(s.replace(".", "") + "0".repeat(scale - places(s)));
  const delta = exact(after) + (sum ? exact(before) : -exact(before));
  const digits = String(delta < 0n ? -delta : delta).padStart(scale + 1, "0");
  const sign = delta < 0n ? "−" : !sum && delta > 0n ? "+" : "";
  const whole = scale ? digits.slice(0, -scale) : digits;
  return sign + (grouped ? whole.replace(/\B(?=(\d{3})+$)/g, ",") : whole) + (scale ? "." + digits.slice(-scale) : "");
}

for (const table of document.querySelectorAll(".context[data-unit]")) {
  const groups = html("div", "balance-groups");
  const [, before, after] = table.tHead.rows[0].cells;
  for (const row of table.querySelectorAll("[data-context]")) {
    const [name, left, right] = row.cells;
    const a = plainUnits(left.textContent), b = plainUnits(right.textContent);
    const group = html("section", "", html("h2", "", ...name.childNodes));
    group.dataset.context = row.dataset.context;
    groups.append(group);
    if (!a || !b || !(a.size || b.size)) {
      group.append(html("dl", "", html("dt", "", before.textContent), html("dd", "", left.textContent),
        html("dt", "", after.textContent), html("dd", "", right.textContent)));
      continue;
    }
    const grid = html("table", "unit-table");
    const head = grid.createTHead().insertRow();
    for (const label of [table.dataset.unit, before.textContent, after.textContent, table.dataset.change]) {
      head.append(html("th", "", label));
    }
    const body = grid.createTBody();
    for (const unit of new Set([...a.keys(), ...b.keys()])) {
      const tr = body.insertRow(), from = a.get(unit) ?? "0", to = b.get(unit) ?? "0";
      const change = unitChange(from, to);
      tr.append(html("th", "", unit), html("td", "", from), html("td", "", to),
        html("td", change.startsWith("+") ? "good" : change.startsWith("−") ? "bad" : "", change));
    }
    group.append(grid);
  }
  table.replaceWith(groups);
}

// In the other currencies' columns of figures a currency shown without cents, such as JPY's 0, keeps its place by the others' decimal point:
// the missing ".00" is there, unseen.
for (const table of document.querySelectorAll(".others")) {
  const columns = new Map();
  for (const row of table.querySelectorAll("tr")) {
    [...row.cells].forEach((cell, at) => {
      for (const n of cell.querySelectorAll(".n")) {
        const text = n.firstChild;
        const m = text?.nodeType === Node.TEXT_NODE && /^[−\-+]?[\d,]+(?:\.(\d+))?$/.exec(text.data.trim());
        if (!m) continue;
        if (!columns.has(at)) columns.set(at, []);
        columns.get(at).push([text, m[1]?.length ?? 0]);
      }
    });
  }
  for (const figures of columns.values()) {
    const most = Math.max(...figures.map(([, d]) => d));
    for (const [text, d] of figures) {
      if (d >= most) continue;
      const pad = html("span", "pad", (d ? "" : ".") + "0".repeat(most - d));
      pad.setAttribute("aria-hidden", "true");
      text.after(pad);
    }
  }
}

// The bars of a report's sections start at one place in each column of cards: the figures after a shorter bar leave it
// as much room as the widest figures of the others.
{
  const trees = [...document.querySelectorAll(".stacks .tree:not(.piled)")];
  const figures = (t) => {
    const meter = t.tHead?.rows[0]?.querySelector(".meter");
    return meter?.offsetWidth ? t.getBoundingClientRect().right - meter.getBoundingClientRect().right : null;
  };
  const line = () => {
    for (const t of trees) t.style.removeProperty("--figures-room");
    const columns = new Map();
    for (const t of trees) {
      const w = figures(t);
      if (w === null) continue;
      const x = Math.round(t.getBoundingClientRect().right);
      columns.set(x, [...(columns.get(x) ?? []), [t, w]]);
    }
    for (const column of columns.values()) {
      const most = Math.max(...column.map(([, w]) => w));
      for (const [t, w] of column) if (most - w > 0.5) t.style.setProperty("--figures-room", `${most - w}px`);
    }
  };
  if (trees.length > 1) {
    let waiting = false;
    new ResizeObserver(() => {
      if (waiting) return;
      waiting = true;
      requestAnimationFrame(() => { waiting = false; line(); });
    }).observe(document.querySelector(".stacks"));
    document.fonts?.ready.then(line);
  }
}
