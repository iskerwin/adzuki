// Folds accounts, applies the filters as they change, and draws the charts from the page's own tables. The pages work
// without it, with every account open and the figures as tables. The numbers it shows are the tables' texts; it reads
// `data-n` only for where to draw.
"use strict";

// the accounts opened or folded by hand; the others are folded
const KEY = "rava-open";
const chosen = new Map(JSON.parse(localStorage.getItem(KEY) ?? "[]"));
const keyOf = (row) => row.dataset.account ?? `:${row.dataset.other}`;
const isOpen = (row) => chosen.get(keyOf(row)) ?? false;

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
    localStorage.setItem(KEY, JSON.stringify([...chosen]));
    button.setAttribute("aria-expanded", String(isOpen(row)));
    show(row.parentElement);
  });
  row.cells[0].prepend(button);
}
document.querySelectorAll(".tree tbody, .others tbody").forEach(show);

const form = document.querySelector("form");
form.querySelector("button").classList.add("quiet");
form.addEventListener("change", () => form.requestSubmit());

// ── drawing ──

const html = (tag, cls = "", ...kids) => {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  e.append(...kids);
  return e;
};
const svg = (tag, at = {}, ...kids) => {
  const e = document.createElementNS("http://www.w3.org/2000/svg", tag);
  for (const [k, v] of Object.entries(at)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
};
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

const PAD = { l: 52, r: 8, t: 12, b: 26 };
// the axes of a plot, and where its places are
function frame(w, h, lo, hi, names) {
  if (!(hi > lo)) hi = lo + 1;
  const root = svg("svg", { width: w, height: h, viewBox: `0 0 ${w} ${h}` });
  const y = (v) => PAD.t + ((hi - v) / (hi - lo)) * (h - PAD.t - PAD.b);
  for (const t of ticks(lo, hi)) {
    root.append(svg("line", { x1: PAD.l, x2: w - PAD.r, y1: y(t), y2: y(t), class: t === 0 ? "zero" : "grid-line" }));
    root.append(svg("text", { x: PAD.l - 8, y: y(t) + 4, "text-anchor": "end" }, short(t)));
  }
  const band = (w - PAD.l - PAD.r) / names.length;
  const x = (i) => PAD.l + band * (i + 0.5);
  const every = Math.ceil(names.length / Math.max(1, (w - PAD.l) / 68));
  names.forEach((s, i) => {
    if (i % every === 0) root.append(svg("text", { x: x(i), y: h - 6, "text-anchor": "middle" }, s));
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
  const columns = [...table.tHead.rows[0].cells].slice(1).map((th) => ({
    key: th.dataset.key, name: th.textContent, cls: th.dataset.key === "category" ? th.className : th.dataset.key,
  }));
  const points = [...table.tBodies[0].rows].map((tr) => ({
    name: tr.dataset.point, href: tr.querySelector("a").href, cells: [...tr.cells].slice(1).map(cell),
  }));
  const sums = table.tFoot ? [...table.tFoot.rows[0].cells].slice(4).map(cell) : [];
  // income as a positive number, whichever way the ledger shows it
  return { columns, points, sums, up: "booked" in table.dataset ? -1 : 1, kind: table.dataset.kind, currency: table.dataset.currency };
}

const label = (name) => (name.length > 10 ? name.slice(5, 10) : name);
const lineOf = (points, f, at) => points.map((p, i) => `${i ? "L" : "M"}${f.x(i)},${f.y(at(p))}`).join("");

// income above the line, expenses below it, the net profit across
function drawFlow(d, w, h, picked, pick) {
  const [income, expenses, net] = [0, 1, 2].map((k) => (p) => p.cells[k].n * (k === 1 ? 1 : d.up));
  const all = d.points.flatMap((p) => [income(p), -expenses(p), net(p), 0]);
  const f = frame(w, h, Math.min(...all) * 1.05, Math.max(...all) * 1.05, d.points.map((p) => label(p.name)));
  const width = Math.min(28, f.band * 0.5);
  d.points.forEach((p, i) => {
    const faint = picked !== null && picked !== i ? " faint" : "";
    for (const [v, cls] of [[income(p), "income"], [-expenses(p), "expenses"]]) {
      if (v) f.root.append(svg("path", { d: bar(f.x(i) - width / 2, width, f.y(0) - Math.sign(v), f.y(v)), class: `fill ${cls}${faint}` }));
    }
  });
  f.root.append(svg("path", { d: lineOf(d.points, f, net), class: "line net" }));
  if (d.points.length <= 40) d.points.forEach((p, i) => f.root.append(svg("circle", { cx: f.x(i), cy: f.y(net(p)), r: 4, class: "dot net" })));
  targets(f, d.points, (p) => [p.name, d.columns.slice(0, 3).map((c, k) => [c.cls, c.name, p.cells[k].text])], { pick });
  return f.root;
}

// the categories' expenses on each other, in the same order and color everywhere; what was given back is below the line
function drawStack(d, w, h, picked, pick) {
  const cats = d.columns.slice(3);
  const sum = (p, s) => p.cells.slice(3).reduce((a, c) => a + Math.max(0, c.n * s), 0);
  const lo = -Math.max(0, ...d.points.map((p) => sum(p, -1))), hi = Math.max(0, ...d.points.map((p) => sum(p, 1)));
  const f = frame(w, h, lo * 1.05, hi * 1.05, d.points.map((p) => label(p.name)));
  const width = Math.min(36, f.band * 0.56);
  d.points.forEach((p, i) => {
    const at = { 1: 0, "-1": 0 };
    cats.forEach((c, k) => {
      const v = p.cells[3 + k].n;
      if (!v) return;
      const s = Math.sign(v), from = f.y(at[s]) - s, to = f.y((at[s] += v));
      if ((from - to) * s < 1) return;
      const faint = picked !== null && picked !== i ? " faint" : "";
      const last = !p.cells.slice(4 + k).some((x) => x.n * s > 0);
      const left = f.x(i) - width / 2;
      f.root.append(svg("path", { d: last ? bar(left, width, from, to) : `M${left},${from}V${to}h${width}V${from}Z`, class: `fill ${c.cls}${faint}` }));
    });
  });
  targets(f, d.points, (p) => [p.name, [...cats.map((c, k) => [c.cls, c.name, p.cells[3 + k]]).filter((l) => l[2].n).reverse().map(([a, b, c]) => [a, b, c.text]), ["", d.columns[1].name, p.cells[1].text]]], { pick });
  return f.root;
}

function drawLine(d, w, h) {
  const v = (p) => p.cells[0].n, vs = d.points.map(v);
  const lo = Math.min(0, ...vs), hi = Math.max(0, ...vs);
  const f = frame(w, h, lo * 1.05, hi * 1.05, d.points.map((p) => p.name.slice(0, 7)));
  const last = d.points.length - 1, path = lineOf(d.points, f, v);
  const cross = svg("line", { y1: PAD.t, y2: h - PAD.b, class: "cross", visibility: "hidden" });
  const dot = svg("circle", { r: 4, class: "dot worth" });
  const put = (i) => { dot.setAttribute("cx", f.x(i)); dot.setAttribute("cy", f.y(vs[i])); };
  put(last);
  f.root.append(svg("path", { d: `${path}V${f.y(0)}H${f.x(0)}Z`, class: "under worth" }), svg("path", { d: path, class: "line worth" }), cross, dot);
  targets(f, d.points, (p) => [p.name, [["worth", d.columns[0].name, p.cells[0].text]]], {
    seen: (i) => { put(i); cross.setAttribute("x1", f.x(i)); cross.setAttribute("x2", f.x(i)); cross.setAttribute("visibility", "visible"); },
  });
  f.root.addEventListener("pointerleave", () => { put(last); cross.setAttribute("visibility", "hidden"); });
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
// the accounts of a section that hold something themselves, under the top ones
function leaves(root, currency) {
  const tops = [];
  for (const row of document.querySelectorAll(`.tree[data-root="${CSS.escape(root)}"] tbody tr`)) {
    if (row.dataset.depth === "0") tops.push({ n: 0, items: [] });
    const n = [...row.querySelectorAll(".n")].find((e) => e.dataset.currency === currency);
    if ("parent" in row.dataset || !n || !(Number(n.dataset.n) > 0)) continue;
    const top = tops.at(-1), item = { n: Number(n.dataset.n), text: n.textContent, account: row.dataset.account, cls: row.querySelector("rect").getAttribute("class") };
    top.items.push(item);
    top.n += item.n;
  }
  return tops;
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
      const wide = [...name].reduce((s, ch) => s + (ch > "\u2e7f" ? 12 : 7.5), 18);
      if (c.w > wide && c.h > 24) root.append(svg("text", { x: c.x + 9, y: c.y + 19, class: "on-tile" }, name));
      if (c.w > Math.max(wide, text.length * 7 + 18) && c.h > 44) root.append(svg("text", { x: c.x + 9, y: c.y + 36, class: "on-tile" }, text));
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
    box.replaceChildren(draw(w, 272));
  };
  new ResizeObserver(() => go(false)).observe(box);
  return { box, again: () => go(true) };
}

const card = document.getElementById("chart");
const side = document.getElementById("side");
if (card) {
  const all = [...card.querySelectorAll(".points")].map(read).filter((d) => d.points.length);
  if (all.length) start(all);
}

function start(all) {
  let d = all[0], view = 0, picked = null;
  const text = card.dataset, tools = html("div", "tools"), legend = html("div", "legend");
  const flow = d.kind === "flow";
  const pick = (i) => { picked = picked === i ? null : i; again(); };
  const chart = plot((w, h) => {
    if (!flow) return drawLine(d, w, h);
    if (view === 2) return drawTiles(leaves(expensesRoot(), d.currency), w, h);
    return (view ? drawStack : drawFlow)(d, w, h, picked, pick);
  });
  const makeup = plot((w, h) => drawTiles(leaves(document.querySelector(".tree").dataset.root, d.currency), w, h));

  function again() {
    legend.replaceChildren(...(flow ? (view === 0 ? d.columns.slice(0, 3) : d.columns.slice(3)).map((c) => html("span", "", swatch(c.cls), c.name)) : []));
    chart.again();
    if (flow) rank();
    else makeup.again();
  }
  // the categories of the interval picked, or of them all
  function rank() {
    const p = picked === null ? null : d.points[picked];
    const cells = p ? p.cells.slice(3) : d.sums;
    const items = d.columns.slice(3).map((c, i) => ({ ...c, ...cells[i] })).filter((i) => i.n).sort((a, b) => b.n - a.n);
    const most = Math.max(...items.map((i) => Math.abs(i.n)), 0);
    const head = html("div", "tools", html("h2", "", p ? `${p.name} ${side.dataset.expenses}` : side.dataset.expenses));
    if (p) {
      const open = html("a", "", side.dataset.open), whole = html("button", "", side.dataset.whole);
      open.href = p.href;
      whole.type = "button";
      whole.addEventListener("click", () => pick(picked));
      head.append(html("div", "tabs", whole, open));
    }
    side.replaceChildren(head, html("div", "rank", ...items.flatMap((i) => [
      html("span", "", i.name),
      svg("svg", { viewBox: "0 0 100 8", preserveAspectRatio: "none", "aria-hidden": "true" }, svg("rect", { width: (Math.abs(i.n) / most) * 100, height: 8, class: i.cls })),
      html("span", "", i.text),
    ])));
    side.hidden = !items.length && !p;
  }

  if (flow) tools.append(tabs([text.flow, text.category, text.makeup], 0, (i) => { view = i; if (i === 2) picked = null; again(); }));
  else tools.append(html("h2", "", text.worth));
  if (all.length > 1) tools.append(tabs(all.map((x) => x.currency), 0, (i) => { d = all[i]; picked = null; again(); }));
  tools.append(legend);
  if (!flow) {
    side.append(html("div", "tools", html("h2", "", side.dataset.makeup)), makeup.box);
    side.hidden = !leaves(document.querySelector(".tree")?.dataset.root ?? "", d.currency).some((t) => t.n);
  }
  card.prepend(tools, chart.box);
  again();
}
function expensesRoot() {
  return document.querySelector(".tree").dataset.root;
}
