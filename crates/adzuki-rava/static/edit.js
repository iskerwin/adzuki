// What writes to the ledger: entries, the source editor, documents. Each change goes to the server, which checks it and
// refuses when the file isn't as this page read it; what was typed stays on the page then.
"use strict";

const site = document.body.dataset;
const [W_FILE, W_NAME, W_DATE, W_ACCOUNT, W_FOLDER, W_SAVE, W_CLOSE] = site.words.split("|");

// `work`, but not again while it is under way: a double click writes once
function once(work) {
  let under = false;
  return async (...args) => {
    if (under) return;
    under = true;
    try { await work(...args); } finally { under = false; }
  };
}

// One request at a time from a part of the page, whichever form asks, with its buttons off until the answer.
function turns(scope) {
  let under = false;
  return (work) => async (...args) => {
    if (under) return;
    under = true;
    const off = [...scope.querySelectorAll("button:not([disabled])")];
    off.forEach((b) => { b.disabled = true; });
    try { await work(...args); } finally {
      under = false;
      off.forEach((b) => { b.disabled = false; });
    }
  };
}

async function send(path, body, raw) {
  busy += 1;
  try {
    const r = await fetch(`${base}${path}`, {
      method: "POST", headers: { "X-Rava-Token": site.token }, body: raw ? body : JSON.stringify(body),
      // a file may take long to send; anything else that hangs gives the buttons back
      signal: raw ? undefined : AbortSignal.timeout(120_000),
    });
    const pending = document.querySelector(".pending"), count = r.headers.get("X-Rava-Pending");
    if (pending && count !== null) {
      pending.hidden = count === "0";
      pending.querySelector("b").textContent = count;
    }
    const text = await r.text();
    let v;
    try { v = JSON.parse(text); } catch { v = { error: text }; }
    if (v?.version) {
      version = v.version;
      if (r.status === 200 && UNDOABLE.test(path)) offer(version);
    }
    return { status: r.status, ...(v && !Array.isArray(v) ? v : { value: v }) };
  } catch (e) {
    if (e.name === "TimeoutError") return { status: 0, error: document.documentElement.lang.startsWith("zh")
      ? "两分钟没有回应，可能已经写入。请先刷新页面看看，再决定要不要重试。"
      : "No answer for two minutes. It may have been written: reload the page and look before trying again." };
    return { status: 0, error: String(e.message ?? e) };
  } finally {
    busy -= 1;
  }
}

// a change to entries can be taken back until the ledger is another; the source editor has its own way back, and a
// document's file isn't text
const UNDOABLE = /^\/edit\/(entry|delete|add|import|link|unlink|batch|claim|loan|wages|payslip|order|account|check|card|prices|subscription|budget)$/;
const [W_UNDO, W_UNDONE] = site.undo.split("|"), UNDO = `rava-undo${base}`;
function offer(now, text) {
  document.querySelector(".undo")?.remove();
  try {
    if (now) sessionStorage.setItem(UNDO, now); else sessionStorage.removeItem(UNDO);
  } catch { /* offered on this page only */ }
  if (!now && !text) return;
  // just after an entry is saved, the way back says so: "Saved · Undo"
  let saved = null;
  try { saved = sessionStorage.getItem("rava-saved"); sessionStorage.removeItem("rava-saved"); } catch { /* not said */ }
  const b = html("button", "undo", text ?? (saved ? `${saved} · ${W_UNDO}` : W_UNDO));
  b.type = "button";
  if (saved && !text) b.setAttribute("role", "status");
  if (text) { b.disabled = true; setTimeout(() => b.remove(), 4000); } else b.addEventListener("click", undo);
  document.querySelector(".bar").append(b);
}
const undo = once(async () => {
  const r = await send("/edit/undo", { version });
  offer(null, r.status === 200 ? W_UNDONE : r.error);
  if (r.status === 200 && !unsaved()) {
    sessionStorage.setItem(`${UNDO}-done`, "1");
    // an entry's page may be of one that is gone
    if (location.pathname.startsWith(`${base}/entry/`)) location.assign(document.querySelector(".entry-source")?.dataset.back ?? `${base}/journal/`);
    else location.reload();
  }
});
addEventListener("keydown", (e) => {
  if (e.key.toLowerCase() !== "z" || e.shiftKey || !(e.metaKey || e.ctrlKey) || e.target.closest("input, textarea, select, [contenteditable]")) return;
  if (document.querySelector(".undo:not(:disabled)")) { e.preventDefault(); undo(); }
});
if (sessionStorage.getItem(`${UNDO}-done`)) offer(null, W_UNDONE);
else if (sessionStorage.getItem(UNDO) === version) offer(version);
sessionStorage.removeItem(`${UNDO}-done`);

const load = (path) => fetch(`${base}${path}`, { signal: AbortSignal.timeout(30_000) }).then((r) => r.json());
const failed = (e) => ({ error: String(e.message ?? e) });

// what a request came to; errors it would add can be accepted
function say(box, r, words, again) {
  box.classList.toggle("bad", r.status !== 200);
  if (r.status === 200) return box.replaceChildren(r.file ? `${words.saved} ${r.file}` : words.saved);
  box.replaceChildren(r.error, ...(r.errors ? [html("ul", "", ...r.errors.map((e) => html("li", "", e)))] : []));
  if (r.status === 422 && again) {
    const b = html("button", "", words.anyway);
    b.type = "button";
    b.addEventListener("click", again);
    box.append(b);
  }
}
// back to a page the browser kept: it may be older than what was just written
addEventListener("pageshow", (e) => { if (e.persisted && !unsaved()) location.reload(); });
addEventListener("beforeunload", (e) => { if (unsaved()) e.preventDefault(); });

// ── one entry ──

// Bind only a plain pair with one inferred leg. Edit the captured tokens in
// place so spacing, flags, tags and the untouched source survive a round trip.
function simpleEntry(form, field) {
  const switcher = form.querySelector(".switch-entry"), panel = form.querySelector(".entry-fields");
  const header = /^(\d{4}-\d\d-\d\d)([ \t]+[*!][ \t]+)(?:"([^"\\\n]*)"([ \t]+))?"([^"\\\n]*)"((?:[ \t]+[#^][^ \t\n]+)*[ \t]*)$/;
  const leg = /^([ \t]+)([\p{L}\p{N}-]+(?::[\p{L}\p{N}-]+)+)([ \t]+)([-+]?[0-9][0-9,]*(?:\.\d+)?)([ \t]+)([A-Z][A-Z0-9._-]*)([ \t]*)$/u;
  const inferred = /^([ \t]+)([\p{L}\p{N}-]+(?::[\p{L}\p{N}-]+)+)([ \t]*)$/u;
  function parse() {
    const [first, second, third, ...rest] = field.value.split("\n");
    const h = header.exec(first), a = leg.exec(second), b = inferred.exec(third);
    return h && a && b && !rest.some(Boolean) ? { h, a, b, rest } : null;
  }
  // Only project amount edits on the original pair. A new date, account,
  // commodity or cost basis needs the ledger engine to recalculate balances.
  const original = parse(), balances = form.parentElement.querySelector(".balance-groups");
  if (original && balances) {
    const { h, a, b } = original;
    const legs = [a, b].map((leg) => {
      const account = [...balances.children].find((g) => g.dataset.context === leg[2]);
      return [...account?.querySelectorAll("tbody tr") ?? []].find((r) => r.cells[0].textContent === a[6]);
    });
    const initial = field.value;
    field.addEventListener("input", () => {
      const next = parse();
      const valid = next && next.h[1] === h[1] && next.a[2] === a[2] && next.b[2] === b[2]
        && next.a[6] === a[6] && legs.every(Boolean) && legs[0] !== legs[1];
      balances.parentElement.hidden = !valid && field.value !== initial;
      if (!valid) return;
      const value = next.a[4].replaceAll(",", "").replace(/^\+/, "");
      const opposite = value.startsWith("-") ? value.slice(1) : "-" + value;
      legs.forEach(({ cells }, i) => {
        const from = cells[1].textContent;
        const to = unitChange(from, i ? opposite : value, true);
        const delta = unitChange(from, to.replace("−", "-"));
        cells[2].textContent = to;
        cells[3].textContent = delta;
        cells[3].className = delta.startsWith("+") ? "good" : delta.startsWith("−") ? "bad" : "";
      });
    });
  }
  function show() {
    const parsed = parse();
    if (!parsed) return false;
    const { h, a, b, rest } = parsed;
    const input = (label, value, type = "text") => {
      const x = html("input");
      x.type = type;
      x.value = value;
      panel.append(html("label", "", label, x));
      return x;
    };
    panel.replaceChildren();
    const date = input(W_DATE, h[1], "date"), payee = input(panel.dataset.payee, h[3] ?? "");
    const note = input(panel.dataset.note, h[5]), account = input(W_ACCOUNT, a[2]);
    const amount = input(panel.dataset.amount + " · " + a[6], a[4]);
    const other = input(W_ACCOUNT + " · " + panel.dataset.auto, b[2]);
    for (const x of [account, other]) {
      x.setAttribute("list", "accounts");
      x.pattern = "[\\p{L}\\p{N}\\-]+(:[\\p{L}\\p{N}\\-]+)+";
    }
    date.required = account.required = other.required = amount.required = true;
    amount.pattern = "[+\\-]?[0-9][0-9,]*(?:\\.[0-9]+)?";
    const quote = (v) => '"' + v.replace(/["\\]/g, (c) => "\\" + c) + '"';
    panel.oninput = () => {
      const who = payee.value || h[3] !== undefined ? quote(payee.value) + (h[4] ?? " ") : "";
      field.value = [
        date.value + h[2] + who + quote(note.value) + h[6],
        a[1] + account.value + a[3] + amount.value + a[5] + a[6] + a[7],
        b[1] + other.value + b[3], ...rest,
      ].join("\n");
      field.dispatchEvent(new Event("input"));
    };
    panel.hidden = false;
    field.hidden = true;
    field.readOnly = true;
    switcher.hidden = false;
    switcher.textContent = field.getAttribute("aria-label");
    return true;
  }
  show();
  switcher.addEventListener("click", () => {
    if (panel.hidden) { show(); return; }
    if (!form.reportValidity()) return;
    panel.replaceChildren();
    panel.hidden = true;
    field.hidden = false;
    field.readOnly = false;
    switcher.textContent = panel.dataset.title;
    switcher.hidden = !parse();
    field.focus();
  });
  field.addEventListener("input", () => {
    if (!field.readOnly) {
      switcher.textContent = panel.dataset.title;
      switcher.hidden = !parse();
    }
  });
}

const source = document.querySelector(".entry-source");
if (source) {
  const attach = source.querySelector(".attach"), field = source.elements.text, said = source.querySelector(".said"), was = field.value;
  simpleEntry(source, field);
  const me = () => ({ id: source.dataset.id, was: source.dataset.was });
  const save = once(async (force) => {
    const r = await send("/edit/entry", { ...me(), text: field.value, force });
    if (r.status !== 200) return say(said, r, source.dataset, () => save(true));
    source.removeAttribute("data-dirty");
    // changed, it is another entry to the ledger: back to where it was opened from
    leave();
  });
  const leave = () => (history.length > 1 ? history.back() : location.assign(source.dataset.back));
  const remove = once(async (force) => {
    const r = await send("/edit/delete", { ...me(), force });
    if (r.status !== 200) return say(said, r, source.dataset, () => remove(true));
    source.removeAttribute("data-dirty");
    leave();
  });
  // a document named by the entry changes it: not while there is other text to save
  field.addEventListener("input", () => { attach.disabled = source.toggleAttribute("data-dirty", field.value !== was); });
  source.addEventListener("keydown", (e) => { if (e.key === "s" && (e.metaKey || e.ctrlKey)) { e.preventDefault(); source.requestSubmit(); } });
  source.addEventListener("submit", (e) => { e.preventDefault(); save(false); });
  // asked in the page's own words, with Keep first: no browser box, and no delete by a stray Enter
  const sure = document.querySelector(".sure-delete");
  source.querySelector(".delete").addEventListener("click", () => {
    if (!sure) { if (confirm(source.dataset.sure)) remove(false); return; }
    sure.returnValue = "";
    sure.showModal();
  });
  sure?.addEventListener("close", () => { if (sure.returnValue === "delete") remove(false); });
  attach.hidden = !site.folders;
  attach.addEventListener("click", () => document_dialog({
    entry: me(), account: document.querySelector("[data-context]")?.dataset.context, date: was.slice(0, 10).replaceAll("/", "-"),
    then: (r) => (r.id ? location.replace(`${base}/entry/${r.id}/`) : leave()),
  }));
}

// ── a day's order ──

const day = document.querySelector(".day-order");
if (day) {
  const list = day.querySelector("ol"), go = day.querySelector("button.main"), said = day.querySelector(".said");
  const ids = () => [...list.children].map((x) => x.dataset.id).join(), was = ids();
  const show = () => {
    const rows = [...list.children];
    rows.forEach((x, i) => { x.querySelector(".up").disabled = i === 0; x.querySelector(".down").disabled = i === rows.length - 1; });
    go.hidden = !day.toggleAttribute("data-dirty", ids() !== was);
  };
  list.addEventListener("click", (e) => {
    const b = e.target.closest("button"), row = b?.closest("li");
    if (!row) return;
    const up = b.classList.contains("up");
    if (up && row.previousElementSibling) row.previousElementSibling.before(row);
    else if (!up && row.nextElementSibling) row.nextElementSibling.after(row);
    else return;
    show();
    // the focus stays on the row, on whichever of its buttons can still move it
    (b.disabled ? row.querySelector(up ? ".down" : ".up") : b).focus();
  });
  const save = once(async (force) => {
    const r = await send("/edit/order", { entries: [...list.children].map((x) => ({ id: x.dataset.id, was: x.dataset.was })), force });
    if (r.status !== 200) return say(said, r, day.dataset, () => save(true));
    day.removeAttribute("data-dirty");
    if (!unsaved()) location.assign(day.dataset.back);
  });
  day.addEventListener("submit", (e) => { e.preventDefault(); save(false); });
  show();
}

// ── documents ──

// asks where a document goes: a new one, or `from`, one there already
function document_dialog({ file, from, entry, account, date, dated, then }) {
  const d = html("dialog", "put"), f = html("form"), said = html("div", "said");
  const field = (name, input) => { const l = html("label", "", name, input); f.append(l); return input; };
  const input = (type, value) => { const i = html("input"); i.type = type; i.value = value ?? ""; return i; };
  const name = input("text", from?.split("/").at(-1) ?? file?.name);
  let pick;
  if (!from && !file) {
    pick = field(W_FILE, input("file"));
    pick.addEventListener("change", () => { name.value = pick.files[0]?.name ?? ""; });
  }
  field(W_NAME, name);
  const day = input("date", date ?? new Date().toLocaleDateString("sv"));
  // a statement moved to the documents is dated by its name, or here
  const undated = dated && !/^\d{4}-\d\d-\d\d/.test(name.value);
  if (!from || undated) field(W_DATE, day);
  if (pick) {
    const datedName = () => {
      const match = /^(\d{4}-\d\d-\d\d)/.exec(name.value);
      if (match) day.value = match[1];
    };
    pick.addEventListener("change", datedName);
    name.addEventListener("change", datedName);
  }
  const of = field(W_ACCOUNT, input("text", account));
  of.setAttribute("list", "accounts");
  const folders = site.folders.split("\n"), folder = html("select", "", ...folders.map((x) => html("option", "", x)));
  if (folders.length > 1) field(W_FOLDER, folder);
  // where it is already, so that a new name alone doesn't move it
  const here = (x) => from?.includes(`/${x.replace(/^(\.?\/)+|\/+$/g, "")}/${account.replaceAll(":", "/")}/`);
  folder.value = folders.find(here) ?? folders[0];
  const save = html("button", "main", W_SAVE), close = html("button", "", W_CLOSE);
  close.type = "button";
  close.addEventListener("click", () => d.close());
  d.addEventListener("close", () => d.remove());
  f.append(said, html("div", "tools", save, close));
  const put = once(async () => {
    const to = { name: name.value, account: of.value, folder: folders.length > 1 ? folder.value : folders[0] };
    let r;
    if (from) r = await send("/edit/move", { ...to, file: from, date: undated ? day.value : "" });
    else {
      const body = file ?? pick.files[0];
      if (!body) return pick.focus();
      save.disabled = true;
      r = await send(`/edit/document?${new URLSearchParams({ ...to, date: day.value, ...entry })}`, body, true);
      save.disabled = false;
    }
    if (r.status !== 200) return say(said, r, {});
    d.close();
    if (then) then(r);
    else if (!unsaved()) location.reload();
  });
  f.addEventListener("submit", (e) => { e.preventDefault(); put(); });
  d.append(f);
  document.body.append(d);
  d.showModal();
}

// a document taken out of its entries, or away with its file
function taking(card) {
  if (!card?.dataset?.remove) return;
  const [W_DELETE, W_UNLINK, W_DELETE_FILE, W_KEPT] = card.dataset.remove.split("|"), bin = "bin" in card.dataset;
  for (const row of card.querySelectorAll("table.documents tbody tr")) {
    if (!bin && !("named" in row.dataset)) continue;
    const b = html("button", "move", bin ? W_DELETE : W_UNLINK);
    b.type = "button";
    b.addEventListener("click", () => {
      const d = html("dialog", "put"), said = html("div", "said"), close = html("button", "", W_CLOSE);
      const does = (word, path, first) => {
        const x = html("button", first ? "main" : "", word);
        x.type = "button";
        x.addEventListener("click", once(async () => {
          const r = await send(path, { file: row.dataset.name });
          if (r.status !== 200) return say(said, r, {});
          location.reload();
        }));
        return x;
      };
      close.type = "button";
      close.addEventListener("click", () => d.close());
      d.addEventListener("close", () => d.remove());
      const ways = [...(bin ? [does(W_DELETE_FILE, "/edit/discard", true)] : []), ...("named" in row.dataset ? [does(W_UNLINK, "/edit/unlink", !bin)] : [])];
      d.append(html("p", "", row.querySelector("a").textContent), ...(bin ? [html("p", "hint", W_KEPT)] : []), said, html("div", "tools", ...ways, close));
      document.body.append(d);
      d.showModal();
    });
    row.cells[3].append(b);
  }
  for (const b of card.querySelectorAll(".gone button")) {
    b.addEventListener("click", once(async () => {
      const r = await send("/edit/restore", { id: b.dataset.id });
      if (r.status !== 200) return void b.after(html("span", "bad", ` ${r.error}`));
      if (r.said) sessionStorage.setItem("told", r.said);
      location.reload();
    }));
  }
  const told = sessionStorage.getItem("told");
  sessionStorage.removeItem("told");
  if (told) card.prepend(html("p", "said", told));
}

if (site.folders) {
  const documents = document.querySelector("[data-preview]") ?? (location.pathname === `${base}/documents/` ? document.querySelector("main") : null);
  if (location.pathname === `${base}/documents/`) {
    const b = html("button", "", site.attach);
    b.type = "button";
    b.addEventListener("click", () => document_dialog({}));
    form.append(b);
  }
  for (const row of documents?.querySelectorAll?.("table.documents tbody tr") ?? []) {
    const b = html("button", "move", site.move);
    b.type = "button";
    b.addEventListener("click", () => document_dialog({ from: row.dataset.name, account: row.cells[2].textContent.trim() }));
    row.cells[3].append(b);
  }
  // a file dropped on an account goes in its folder, on an entry it is named there too
  const target = (e) => e.target.closest?.("tr[data-account], tbody[data-id]");
  const files = (e) => [...(e.dataTransfer?.types ?? [])].includes("Files");
  let over = null;
  const mark = (t) => { over?.classList.remove("drop"); over = t; over?.classList.add("drop"); };
  document.addEventListener("dragover", (e) => { if (files(e)) { e.preventDefault(); mark(target(e)); } });
  document.addEventListener("dragleave", (e) => { if (!e.relatedTarget) mark(null); });
  document.addEventListener("drop", async (e) => {
    if (!files(e)) return;
    e.preventDefault();
    const t = target(e), [file, ...rest] = e.dataTransfer.files;
    mark(null);
    if (!t || !file) return;
    // of several, each is asked about in turn
    const next = (put) => (r) => (rest.length ? put(rest.shift(), r) : unsaved() || location.reload());
    if (t.dataset.account) {
      const put = (f) => document_dialog({ file: f, account: t.dataset.account, then: next(put) });
      return put(file);
    }
    const { was } = await load(`/was?id=${t.dataset.id}`).catch(failed);
    const account = t.querySelector(".posting a, .of a")?.textContent.trim();
    const date = t.querySelector(".date").textContent.trim();
    const put = (f, entry) => document_dialog({ file: f, account, date, entry: { id: entry.id, was: entry.was }, then: next(put) });
    put(file, { id: t.dataset.id, was });
  });
}
taking(document.querySelector("[data-remove]"));

// ── the source ──

const editor = document.querySelector(".editor");
if (editor) {
  const LINE = parseFloat(getComputedStyle(editor.querySelector("textarea")).lineHeight), words = editor.dataset;
  const area = editor.querySelector("textarea"), under = editor.querySelector("pre"), offers = editor.querySelector(".offers");
  const pick = editor.querySelector(".file"), save = editor.querySelector(".save"), said = editor.querySelector(".said"), list = editor.querySelector(".errors");
  let was = "", saved = "", file = pick.value, errors = [], lines = [""], asked = 0, timer;

  const RULE = /("(?:[^"\\]|\\.)*"?)|(;.*)|(\d{4}[-/]\d\d?[-/]\d\d?)|(\p{Lu}[\p{L}\p{N}-]*(?::[\p{L}\p{N}-]+)+|\p{Lo}[\p{L}\p{N}-]*(?::[\p{L}\p{N}-]+)+)|([#^][\w./-]+)|([\d,]*\.?\d+)|([A-Z][A-Z0-9'._-]*[A-Z0-9])|([a-z][\w-]*:(?=\s|$))|\b(option|include|plugin|open|close|balance|pad|note|document|event|price|commodity|custom|query|pushtag|poptag|txn)\b/gu;
  const KINDS = ["string", "comment", "date", "account", "tag", "number", "currency", "key", "word"];
  function colored(text, n) {
    const out = [];
    let at = 0;
        // a heading of an outline is read as nothing
    for (const m of /^\*/.test(text) ? [] : text.matchAll(RULE)) {
      out.push(text.slice(at, m.index), html("span", `t-${KINDS[m.slice(1).findIndex((x) => x !== undefined)]}`, m[0]));
      at = m.index + m[0].length;
    }
    out.push(text.slice(at));
    const line = html("div", errors.some((e) => e.range.start.line === n) ? "faulty" : /^\*/.test(text) ? "t-comment" : "", ...out);
    line.dataset.n = n + 1;
    return [line];
  }
  // only the lines in sight are drawn
  function draw() {
    const first = Math.max(0, Math.floor(area.scrollTop / LINE) - 2), count = Math.ceil(area.clientHeight / LINE) + 4;
    under.replaceChildren(...lines.slice(first, first + count).flatMap((l, i) => colored(l, first + i)));
    under.style.transform = `translate(${-area.scrollLeft}px, ${first * LINE - area.scrollTop}px)`;
  }
  const at = (offset) => {
    const before = area.value.slice(0, offset);
    return { line: before.split("\n").length - 1, character: offset - (before.lastIndexOf("\n") + 1) };
  };
  const offset = ({ line, character }) => {
    if (line >= lines.length) return area.value.length;
    let o = 0;
    for (let i = 0; i < line; i += 1) o += lines[i].length + 1;
    return Math.min(o + character, o + lines[line].length);
  };
  // as if typed, so that it can be undone
  function put(from, to, text) {
    area.focus();
    area.setSelectionRange(from, to);
    const done = text ? document.execCommand("insertText", false, text) : from === to || document.execCommand("delete");
    if (!done) { area.setRangeText(text, from, to, "end"); area.dispatchEvent(new Event("input")); }
  }
  const apply = (edits) => {
    // at once: a whole file formatted is thousands of them
    const old = area.value, starts = [0];
    for (const l of lines) starts.push(starts.at(-1) + l.length + 1);
    const place = ({ line, character }) => Math.min((starts[line] ?? old.length) + character, old.length);
    const all = edits.map((e) => [place(e.range.start), place(e.range.end), e.newText]).sort((a, b) => a[0] - b[0]);
    let now = "", at = 0, head = 0, tail = 0;
    for (const [from, to, text] of all) { now += old.slice(at, from) + text; at = to; }
    now += old.slice(at);
    if (now === old) return;
    const most = Math.min(old.length, now.length);
    while (head < most && old[head] === now[head]) head += 1;
    while (tail < most - head && old[old.length - 1 - tail] === now[now.length - 1 - tail]) tail += 1;
    put(head, old.length - tail, now.slice(head, now.length - tail));
  };
  function go(line, character = 0) {
    // Jump positions are logical lines, not wrapped display rows.
    if (under.hidden) wrap.click();
    area.focus();
    const o = offset({ line, character });
    area.setSelectionRange(o, o);
    area.scrollTop = Math.max(0, line * LINE - area.clientHeight / 3);
    draw();
  }
  const ask = (what, position) => send("/edit/ask", { file, text: area.value, what, position });

  async function check() {
    const mine = (asked += 1), r = await ask("check");
    if (mine !== asked || r.status !== 200) return;
    errors = r.errors ?? [];
    list.replaceChildren(...errors.map((e) => {
      const b = html("button", "", `${e.range.start.line + 1}`, html("span", "", e.message));
      b.type = "button";
      b.addEventListener("click", () => go(e.range.start.line, e.range.start.character));
      const same = (x) => JSON.stringify(x) === JSON.stringify(e.range);
      const fixes = r.fixes.filter((x) => same(x.range)).map((x) => {
        const fix = html("button", "fix", x.others.length ? `${x.title} (${x.others.map((o) => o.name).join(", ")})` : x.title);
        fix.type = "button";
        fix.addEventListener("click", async () => {
          if (x.others.length) {
            const done = await send("/edit/others", { files: x.others });
            if (done.status !== 200) return say(said, done, words);
          }
          apply(x.edits);
          check();
        });
        return fix;
      });
      return html("li", "", b, ...fixes);
    }), ...(r.elsewhere ? [html("li", "elsewhere", `${r.elsewhere} ${words.elsewhere}`)] : []));
    draw();
  }
  function changed() {
    lines = area.value.split("\n");
    const dirty = area.value !== saved;
    editor.toggleAttribute("data-dirty", dirty);
    save.disabled = !dirty;
    said.classList.remove("bad");
    said.replaceChildren(dirty ? words.unsaved : "");
    draw();
    clearTimeout(timer);
    timer = setTimeout(check, 400);
  }
  async function open(name, line) {
    const r = await load(`/source?file=${encodeURIComponent(name)}`).catch(failed);
    if (r.error) return say(said, { ...r, status: 400 }, words);
    file = pick.value = name;
    was = r.was;
    // set, not written in the page: a field in a page loses its first empty line
    area.value = saved = r.text;
    errors = [];
    changed();
    // the page takes the focus, and with it a phone's keyboard, only to show a line asked for
    if (line) go(line); else { area.setSelectionRange(0, 0); area.scrollTop = 0; draw(); }
  }
  const keep = once(async () => {
    if (save.disabled) return;
    const text = area.value;
    save.disabled = true;
    const r = await send("/edit/source", { file, was, text });
    if (r.status === 200) { was = r.was; saved = text; }
    changed();
    if (r.status !== 200 || !save.disabled) { if (r.status !== 200) say(said, r, words); } else said.replaceChildren(words.saved);
  });

  // the names that fit what is being typed
  let items = [], chosen = 0, wanted = 0, fits = "";
  const hide = () => { wanted += 1; offers.hidden = true; items = []; };
  const pen = document.createElement("canvas").getContext("2d");
  function show() {
    offers.hidden = !items.length;
    offers.replaceChildren(...items.map((x, i) => {
      const li = html("li", i === chosen ? "on" : "", x.label);
      li.addEventListener("pointerdown", (e) => { e.preventDefault(); chosen = i; take(); });
      return li;
    }));
    if (!items.length) return;
    const p = items[0].textEdit.range.start;
    pen.font = getComputedStyle(area).font;
    const x = parseFloat(getComputedStyle(area).paddingLeft) + pen.measureText(lines[p.line].slice(0, p.character)).width - area.scrollLeft;
    offers.style.left = `${Math.max(0, Math.min(x, area.clientWidth - offers.offsetWidth - 8))}px`;
    const y = (p.line + 1) * LINE - area.scrollTop;
    const up = y + offers.offsetHeight > area.clientHeight && y > offers.offsetHeight;
    offers.style.top = `${up ? y - LINE - offers.offsetHeight : y}px`;
    const on = offers.children[chosen];
    offers.scrollTop = Math.min(on.offsetTop - 4, Math.max(offers.scrollTop, on.offsetTop + on.offsetHeight + 4 - offers.clientHeight));
  }
  function take() {
    if (fits !== area.value) return hide();
    const { range, newText } = items[chosen].textEdit;
    hide();
    put(offset(range.start), offset(range.end), newText);
    hide();
  }
  async function offer() {
    if (under.hidden) return;
    const mine = (wanted += 1), text = area.value, caret = area.selectionStart;
    const r = await ask("complete", at(caret));
    if (mine !== wanted || text !== area.value || caret !== area.selectionStart) return;
    const typed = (x) => text.slice(offset(x.textEdit.range.start), caret) === x.textEdit.newText;
    items = (r.value ?? []).slice(0, 50);
    if (items.some(typed)) items = []; // it is there already: Enter is a new line
    chosen = 0;
    fits = text;
    show();
  }

  // typing scrolls too: the list stays with its line
  area.addEventListener("scroll", () => { draw(); if (items.length) show(); });
  new ResizeObserver(draw).observe(area);
  area.addEventListener("blur", hide);
  area.addEventListener("click", async (e) => {
    hide();
    if (!e.metaKey && !e.ctrlKey) return;
    const r = await ask("define", at(area.selectionStart));
    if (!r.file) return;
    if (r.file === file) go(r.line);
    else if (!editor.hasAttribute("data-dirty")) open(r.file, r.line);
  });
  area.addEventListener("input", (e) => {
    changed();
    if (e.inputType === "insertText" && !e.isComposing) offer();
    else if (e.inputType === "deleteContentBackward" && items.length) offer();
    else hide();
  });
  area.addEventListener("compositionend", offer);
  area.addEventListener("keydown", (e) => {
    const command = e.metaKey || e.ctrlKey;
    // a list that answers what was there before the last letters takes no keys
    if (items.length && fits === area.value && !composing(e)) {
      const step = { ArrowDown: 1, ArrowUp: -1 }[e.key];
      if (step) { e.preventDefault(); chosen = (chosen + step + items.length) % items.length; return show(); }
      if (e.key === "Enter" || e.key === "Tab") { e.preventDefault(); return take(); }
      if (e.key === "Escape") { e.preventDefault(); return hide(); }
    }
    if (command && e.key === "s") { e.preventDefault(); keep(); }
    if (command && e.key === "/") {
      e.preventDefault();
      const a = at(area.selectionStart).line, b = at(area.selectionEnd).line, all = lines.slice(a, b + 1);
      const on = all.every((l) => !l.trim() || l.startsWith(";"));
      const from = offset({ line: a, character: 0 }), to = offset({ line: b, character: Infinity });
      put(from, to, all.map((l) => (on ? l.replace(/^; ?/, "") : l && `; ${l}`)).join("\n"));
    }
  });
  save.addEventListener("click", keep);
  const wrap = editor.querySelector(".wrap");
  wrap.addEventListener("click", () => {
    hide();
    const on = editor.classList.toggle("wrapped");
    wrap.setAttribute("aria-pressed", String(on));
    area.wrap = on ? "soft" : "off";
    under.hidden = on;
    area.focus();
    draw();
  });
  editor.querySelector(".format").addEventListener("click", async () => {
    const original = area.value, caret = at(area.selectionStart), r = await ask("format");
    if (area.value !== original) return;
    if (!r.value?.length) return;
    apply(r.value);
    go(caret.line, caret.character);
  });
  pick.addEventListener("change", () => {
    if (editor.hasAttribute("data-dirty")) { pick.value = file; say(said, { status: 400, error: words.unsaved }, words); return; }
    open(pick.value);
  });
  open(file, words.line ? Number(words.line) - 1 : undefined);
}

// ── statements ──

const statements = document.querySelector(".statements");
if (statements) {
  let written = null;
  try { written = sessionStorage.getItem("rava-written"); sessionStorage.removeItem("rava-written"); } catch { /* not kept */ }
  if (written) {
    const p = html("p", "card whole", `${statements.dataset.written} ${written}`);
    p.setAttribute("role", "status");
    statements.before(p);
  }
  if (statements.dataset.upload) {
    const pick = html("input"), b = html("button", "", statements.dataset.upload), said = html("div", "said");
    pick.type = "file";
    pick.multiple = true;
    pick.hidden = true;
    b.type = "button";
    b.addEventListener("click", () => pick.click());
    const put = async (files) => {
      for (const f of files) {
        const r = await send(`/edit/statement?${new URLSearchParams({ name: f.name })}`, f, true);
        if (r.status !== 200) return say(said, r, {});
      }
      location.reload();
    };
    pick.addEventListener("change", () => put([...pick.files]));
    const bar = statements.querySelector(".tools") ?? html("div", "tools");
    bar.append(b);
    statements.prepend(bar, said, pick);
    const files = (e) => [...(e.dataTransfer?.types ?? [])].includes("Files");
    statements.addEventListener("dragover", (e) => { if (files(e)) e.preventDefault(); });
    statements.addEventListener("drop", (e) => { if (files(e)) { e.preventDefault(); e.stopPropagation(); put([...e.dataTransfer.files]); } });
  }
  // a statement that was imported goes to the documents
  if (site.folders) {
    for (const row of statements.querySelectorAll("tr[data-name]")) {
      const b = html("button", "", site.move);
      b.type = "button";
      b.addEventListener("click", () => document_dialog({ from: row.dataset.name, account: row.dataset.of, dated: true }));
      row.querySelector(".do").append(b);
    }
  }
}

// the columns of a statement no importer takes: each choice shows what it makes of the file
if (document.querySelector(".mapping")) {
  const main = document.querySelector("main");
  const asked = (f) => new URLSearchParams(new FormData(f)).toString();
  let last = 0;
  main.addEventListener("change", async (e) => {
    const f = e.target.closest(".mapping");
    if (!f) return;
    const n = ++last, name = e.target.name, url = `${location.pathname}?${asked(f)}`;
    const page = new DOMParser().parseFromString(await (await fetch(url)).text(), "text/html").querySelector(".mapping");
    if (n !== last || !page) return;
    const over = f.querySelector(".scroll")?.scrollLeft ?? 0;
    f.replaceWith(page);
    history.replaceState(null, "", url);
    if (page.querySelector(".scroll")) page.querySelector(".scroll").scrollLeft = over;
    page.elements[name]?.focus();
  });
  main.addEventListener("submit", async (e) => {
    const f = e.target.closest(".mapping");
    if (!f) return;
    e.preventDefault();
    const save = f.querySelector(".main");
    save.disabled = true;
    const r = await send("/edit/importer", { query: asked(f), was: f.dataset.was });
    if (r.status === 200) return location.assign(`${location.pathname}?${new URLSearchParams({ file: r.file })}`);
    save.disabled = false;
    say(f.querySelector(".said"), r, {});
  });
}

const review = document.querySelector(".review");
if (review) {
  const all = [...review.querySelectorAll("tbody")], said = review.querySelector(".said"), main = review.querySelector("button.main");
  const taken = () => all.filter((b) => b.querySelector(".take input").checked);
  const count = () => {
    const n = taken().length;
    main.textContent = review.dataset.write.replace("{}", n);
    main.disabled = n === 0;
    review.toggleAttribute("data-dirty", all.some((b) => b.dataset.touched));
  };
  // the account named goes under the entry's text; another takes its place
  const name = (b, account) => {
    const area = b.querySelector("textarea"), old = b.dataset.account ? `  ${b.dataset.account}\n` : "";
    let text = `${area.value.replace(/\n+$/, "")}\n`;
    if (old && text.endsWith(old)) text = text.slice(0, -old.length);
    area.value = account ? `${text}  ${account}\n` : text;
    b.dataset.account = account;
    if (account) b.classList.remove("missing");
    b.dataset.touched = "1";
  };
  for (const b of all) {
    const area = b.querySelector("textarea"), what = b.querySelector(".what"), other = b.querySelector(".other input");
    what.addEventListener("click", () => {
      const row = b.querySelector(".raw");
      row.hidden = !row.hidden;
      what.setAttribute("aria-expanded", String(!row.hidden));
    });
    b.querySelector(".take input").addEventListener("change", () => { b.dataset.touched = "1"; count(); });
    // it didn't happen: that is written in its place, and back again
    const skip = b.querySelector(".skip");
    skip?.addEventListener("click", () => {
      const on = skip.getAttribute("aria-pressed") !== "true";
      if (on) skip.dataset.was = area.value;
      area.value = on ? skip.dataset.text : skip.dataset.was;
      area.readOnly = on;
      skip.setAttribute("aria-pressed", String(on));
      b.classList.toggle("skipped", on);
      b.querySelector(".take input").checked = true;
      b.dataset.touched = "1";
      said.replaceChildren();
      count();
    });
    area.addEventListener("input", () => { b.dataset.touched = "1"; count(); });
    // Enter goes to the next account to be named, and never writes
    other?.addEventListener("keydown", (e) => {
      if (e.key !== "Enter" || composing(e) || picking) return;
      e.preventDefault();
      other.dispatchEvent(new Event("change"));
      const left = all.filter((x) => x.querySelector(".take input").checked).map((x) => x.querySelector(".other input"));
      (left.find((o) => o && o !== other && !o.value) ?? main).focus();
    });
    other?.addEventListener("change", () => {
      const account = other.value.trim();
      name(b, account);
      // the others of the same description, where none is named yet
      for (const x of all) {
        const o = x.querySelector(".other input");
        if (account && o && !o.value && b.dataset.what && x.dataset.what === b.dataset.what) { o.value = account; name(x, account); }
      }
      count();
    });
  }
  const save = once(async (force) => {
    main.disabled = true;
    const r = await send("/edit/import", { entries: taken().map((b) => b.querySelector("textarea").value), file: review.elements.file.value, version: site.version, force });
    if (r.status !== 200) count();
    say(said, r, review.dataset, () => save(true));
    // what most errors come of
    for (const b of all) b.classList.toggle("missing", r.status === 422 && b.querySelector(".take input").checked && b.querySelector(".other input")?.value === "");
    if (r.status !== 200) return;
    review.removeAttribute("data-dirty");
    try { sessionStorage.setItem("rava-written", r.written.map(([f, n]) => `${f} ${n}`).join(", ")); } catch { /* not kept */ }
    location.assign(review.dataset.back);
    await new Promise(() => {}); // the page is leaving: nothing more is written from it
  });
  // only the button writes, never Enter in a field
  review.addEventListener("submit", (e) => e.preventDefault());
  main.addEventListener("click", () => save(false));
  review.addEventListener("input", () => said.replaceChildren());
  count();
}

// ── what the documents say ──

const find = document.querySelector(".find");
if (find) {
  const told = find.querySelector(".said"), reader = find.querySelector(".read");
  const fail = (r) => { told.classList.add("bad"); told.textContent = r.error; };
  const why = sessionStorage.getItem("unread");
  sessionStorage.removeItem("unread");
  if (why && reader) fail({ error: why });
  reader?.addEventListener("click", once(async () => {
    reader.disabled = true;
    let missing = "";
    for (let from = 0; ;) {
      const r = await send("/edit/read", { from });
      if (r.status !== 200) { reader.disabled = false; return fail(r); }
      from = r.next;
      missing ||= r.missing ?? "";
      if (!r.left) {
        sessionStorage.setItem("unread", missing);
        return location.reload();
      }
      told.textContent = `${reader.dataset.reading} ${r.left}`;
    }
  }));
  for (const b of document.querySelectorAll(".belongs .link")) {
    b.addEventListener("click", once(async () => {
      const r = await send("/edit/link", { file: b.closest("tr").dataset.name, id: b.dataset.id, was: b.dataset.was });
      if (r.status === 200) return location.reload();
      const cell = b.closest(".paper-panel .belongs");
      if (!cell) return fail(r);
      const error = cell.querySelector('[role="alert"]') || html("p", "bad");
      error.setAttribute("role", "alert");
      error.textContent = r.error;
      cell.append(error);
      error.scrollIntoView({ block: "nearest" });
    }));
  }
}

// ── sync ──

const syncing = document.querySelector("form.sync");
if (syncing) {
  const d = syncing.dataset, said = syncing.querySelector(".said"), remote = d.remote === "true";
  const boxes = [...syncing.querySelectorAll("[name=file]")], all = syncing.querySelector("[data-all]");
  const go = syncing.querySelector("button.main:not([data-do])"), message = syncing.elements.message;
  let touched = false;
  const chosen = () => boxes.filter((b) => b.checked);
  const show = () => {
    const n = chosen().length;
    if (all) {
      all.checked = n === boxes.length;
      all.indeterminate = n > 0 && n < boxes.length;
    }
    if (!go) return;
    go.disabled = !n && !(remote && Number(d.ahead) > 0);
    if (remote) go.textContent = n ? d.send : d.push;
  };
  const tell = (text, bad) => {
    said.classList.toggle("bad", Boolean(bad));
    said.replaceChildren(text);
  };
  // said after the page is loaded again
  const later = (text) => { sessionStorage.setItem("synced", text); syncing.removeAttribute("data-dirty"); location.reload(); };
  const ask = once(async (body, done) => {
    const buttons = [...syncing.querySelectorAll("button")];
    buttons.forEach((b) => { b.disabled = true; });
    tell(d.asking);
    const r = await send("/edit/sync", body);
    buttons.forEach((b) => { b.disabled = false; });
    show();
    if (r.status !== 200) return tell(r.error, true);
    done(r);
  });
  syncing.addEventListener("change", (e) => {
    if (e.target === all) boxes.forEach((b) => { b.checked = all.checked; });
    touched = true;
    show();
  });
  message?.addEventListener("input", () => { touched = true; syncing.toggleAttribute("data-dirty", Boolean(message.value)); });
  syncing.addEventListener("submit", (e) => {
    e.preventDefault();
    if (!go || go.disabled) return;
    const files = chosen().map((b) => ({ name: b.value, mark: b.dataset.mark }));
    ask({ do: "send", files, message: message?.value ?? "" }, (r) => later(r.sent ? d.sent : d.committed));
  });
  syncing.querySelector("[data-do=pull]")?.addEventListener("click", () => ask({ do: "pull" }, (r) => {
    if (!r.query) return later(d.same);
    sessionStorage.setItem("synced", d.pulled);
    location.assign(`${base}/history/?${r.query}`);
  }));
  show();
  const before = sessionStorage.getItem("synced");
  if (before) tell(before);
  sessionStorage.removeItem("synced");
  // what the remote has now; the page shows what it had when last asked
  if (remote) {
    send("/edit/sync", { do: "fetch" }).then((r) => {
      if (r.status !== 200) return said.textContent || tell(r.error, true);
      if (!touched && !under() && (String(r.behind) !== d.behind || String(r.ahead) !== d.ahead)) location.reload();
    });
  }
  function under() { return said.textContent === d.asking; }
}

// ── claims and people ──

const dues = document.querySelector(".claims, .people");
if (dues) {
  const words = dues.dataset;
  // saved: the page as the ledger is now, and what was written said there
  const saved = (r) => {
    sessionStorage.setItem("dues", r.file ? `${words.saved} ${r.file}` : words.saved);
    for (const f of dues.querySelectorAll("[data-dirty]")) f.removeAttribute("data-dirty");
    location.reload();
  };
  const one = turns(dues);
  const ask = (path, body, box) => {
    const go = one(async (force, twice) => {
      const r = await send(path, { ...body, force, twice });
      if (r.status === 200) return saved(r);
      say(box, r, words, () => (r.twice ? go(force, true) : go(true, twice)));
    });
    return go(false);
  };
  const before = sessionStorage.getItem("dues");
  if (before) dues.querySelector(".said")?.replaceChildren(before);
  sessionStorage.removeItem("dues");

  const waiting = dues.querySelector("form.waiting");
  const boxes = [...(waiting?.querySelectorAll("[name=advance]:not(:disabled)") ?? [])];
  if (boxes.length) {
    const warning = waiting.querySelector(".claim-warning");
    const batches = [...dues.querySelectorAll("[data-batch] form[data-link][data-currency]")].map(f => f.dataset);
    const all = waiting.querySelector("[data-all]"), go = waiting.querySelector("button.main"), sum = waiting.querySelector("output");
    const show = () => {
      const chosen = boxes.filter((b) => b.checked), by = new Map();
      for (const b of chosen) by.set(b.dataset.currency, (by.get(b.dataset.currency) ?? 0) + Number(b.dataset.n));
      all.checked = chosen.length === boxes.length;
      all.indeterminate = chosen.length > 0 && !all.checked;
      const link = waiting.elements.link.value.trim();
      const mixed = by.size > 1 || (by.size && batches.some(b => b.link === link && !by.has(b.currency)));
      warning.hidden = !mixed;
      go.disabled = !chosen.length || mixed;
      if (document.body.hasAttribute("data-veiled")) { sum.textContent = chosen.length ? "•••" : ""; return; }
      const said = (n, c) => `${n.toLocaleString("en", { minimumFractionDigits: 2, maximumFractionDigits: 6 })} ${c}`;
      sum.textContent = [...by].map(([c, n]) => said(n, c)).join("\n");
      // what petty cash has left once these are on it
      const cash = [...waiting.querySelectorAll("data")].find((x) => x.dataset.of === link);
      if (cash && by.has(cash.dataset.currency)) sum.textContent += `\n${cash.textContent} ${said(-Number(cash.value) - by.get(cash.dataset.currency), cash.dataset.currency)}`;
    };
    waiting.addEventListener("change", (e) => {
      if (e.target === all) boxes.forEach((b) => { b.checked = all.checked; });
      show();
    });
    // A checkbox emits input before change. Do not reset Select all between them.
    waiting.elements.link.addEventListener("input", show);
    waiting.addEventListener("submit", (e) => {
      e.preventDefault();
      if (go.disabled) return;
      const entries = boxes.filter((b) => b.checked).map((b) => ({ id: b.dataset.id, was: b.dataset.was }));
      if (entries.length) ask("/edit/claim", { do: "claim", link: waiting.elements.link.value.trim(), entries }, waiting.querySelector(".said"));
    });
    show();
  }

  for (const b of dues.querySelectorAll("[data-pay]")) {
    const row = b.closest("tbody").querySelector(".pay"), f = row.querySelector("form"), got = f.elements.got;
    f.addEventListener("submit", (e) => {
      const { link, owed, currency, back, wages } = f.dataset, x = f.elements;
      if (back === undefined && wages === undefined) return;
      e.preventDefault();
      const off = x.off?.value === "1", body = { link, owed, currency, date: x.date.value, account: off ? x.to.value : x.account.value };
      if (wages !== undefined) ask("/edit/wages", { ...body, off }, f.querySelector(".said"));
      else ask("/edit/claim", { ...body, do: "give-back", payee: x.payee.value }, f.querySelector(".said"));
    });
    b.addEventListener("click", () => {
      row.hidden = !row.hidden;
      b.setAttribute("aria-expanded", String(!row.hidden));
      if (!row.hidden) got?.select();
    });
    f.addEventListener("input", () => {
      f.toggleAttribute("data-dirty", true);
      for (const e of f.querySelectorAll("[data-for]")) e.hidden = e.dataset.for !== f.elements.off.value;
    });
    if (!got) continue;
    const less = () => { f.querySelector(".check").hidden = !(Number(got.value.replaceAll(",", "")) < Number(f.dataset.owed)); };
    f.addEventListener("input", () => { f.toggleAttribute("data-dirty", true); less(); });
    f.addEventListener("submit", (e) => {
      e.preventDefault();
      const { link, owed, currency } = f.dataset, x = f.elements;
      ask("/edit/claim", {
        do: "pay", link, owed, currency, date: x.date.value, payee: x.payee.value, got: got.value, account: x.account.value, keep: x.keep.checked,
      }, f.querySelector(".said"));
    });
  }

  const sheet = dues.querySelector(".sheet");
  if (sheet) {
    const said = sheet.querySelector(".said");
    sheet.querySelector("[data-print]").addEventListener("click", () => {
      sheet.querySelectorAll(".receipts :is(figure, .left-out)").forEach((f) => f.remove());
      print();
    });
    const all = sheet.querySelector("[data-with]");
    all?.addEventListener("click", once(async () => {
      const receipts = sheet.querySelector(".receipts"), links = [...receipts.querySelectorAll("li a")], bad = [], label = all.textContent;
      receipts.querySelectorAll("figure, .left-out").forEach((f) => f.remove());
      all.disabled = true;
      const add = async (src, title) => {
        const img = new Image();
        img.alt = title;
        // drawn with the page: WebKit may print before a picture it decodes by itself is there
        img.decoding = "sync";
        img.src = src;
        await img.decode();
        return html("figure", "", html("figcaption", "", title), img);
      };
      for (const [i, a] of links.entries()) {
        all.textContent = `${i + 1}/${links.length}`;
        const name = [a.nextElementSibling?.textContent, a.textContent].filter(Boolean).join(" · ");
        try {
          // what the browser shows itself is taken as it is
          if (/\.(png|jpe?g|gif|webp)$/i.test(a.textContent)) { receipts.append(await add(a.href, name)); continue; }
          const r = await fetch(`${a.href}&page=0`), n = Number(r.ok && await r.text());
          if (!n) throw new Error(a.textContent);
          const pages = [];
          for (let p = 1; p <= n; p += 1) pages.push(await add(`${a.href}&page=${p}`, n > 1 ? `${name} (${p}/${n})` : name));
          receipts.append(...pages);
        } catch { bad.push(a.textContent); }
      }
      if (bad.length) receipts.querySelector("ul").after(html("p", "left-out", `${all.dataset.with}: ${bad.join(", ")}`));
      all.textContent = label;
      all.disabled = false;
      print();
    }));
    // on paper a field is text, which wraps
    sheet.addEventListener("input", (e) => { if (e.target.parentElement.dataset.text !== undefined) e.target.parentElement.dataset.text = e.target.value; });
    // fields changed one after another go together, so a reload after the first doesn't lose the next
    const changed = new Map();
    let soon;
    const flush = async () => {
      const rows = [...changed.values()];
      changed.clear();
      const last = rows.pop();
      for (const row of rows) {
        const r = await send("/edit/claim", row);
        if (r.status !== 200) return say(said, r, words);
      }
      if (last) ask("/edit/claim", last, said);
    };
    sheet.addEventListener("change", (e) => {
      const { id, was } = e.target.closest("tr").dataset;
      const row = changed.get(id) ?? { do: "fields", entries: [{ id, was }] };
      row[e.target.name] = e.target.value.trim();
      changed.set(id, row);
      sheet.toggleAttribute("data-dirty", true);
      clearTimeout(soon);
      soon = setTimeout(flush, 600);
    });
    for (const b of sheet.querySelectorAll("[data-off]")) {
      b.addEventListener("click", () => {
        const { id, was } = b.closest("tr").dataset;
        ask("/edit/claim", { do: "remove", link: sheet.dataset.link, entries: [{ id, was }] }, said);
      });
    }
  }

  for (const slip of dues.querySelectorAll(".slip")) {
    const month = slip.querySelector("form.record"), set = slip.querySelector("form.set"), open = [...slip.querySelectorAll("[data-open]")];
    for (const b of open) {
      b.addEventListener("click", () => {
        for (const o of open) {
          const f = slip.querySelector(`form.${o.dataset.open}`);
          f.hidden = o === b ? !f.hidden : true;
          o.setAttribute("aria-expanded", String(!f.hidden));
        }
      });
    }
    if (month) {
      const x = month.elements, items = [...month.querySelectorAll("[data-item]")], gap = month.querySelector(".gap"), d = month.closest(".wages").dataset;
      // for show: the server adds up what is written
      const plain = (s) => {
        const t = s.replaceAll(/[,，\s]/g, "").replaceAll(/[−–]/g, "-");
        return /^[\d.+-]*$/.test(t) ? (t.match(/[+-]?[\d.]+/g) ?? []).reduce((n, p) => n + Number(p), 0) : NaN;
      };
      const said = (n) => (Number.isNaN(n) ? "…" : n.toLocaleString("en", { minimumFractionDigits: 2, maximumFractionDigits: 2 }));
      const show = () => {
        const add = (off) => items.filter((i) => ("off" in i.dataset) === off).reduce((n, i) => n + plain(i.value), 0);
        const gross = add(false), off = add(true), net = gross - off;
        for (const [k, n] of Object.entries({ gross, off, net })) month.querySelector(`[data-sum=${k}]`).textContent = said(n);
        x.received.placeholder = said(net);
        const left = x.received.value.trim() ? net - plain(x.received.value) : 0;
        gap.textContent = Math.abs(left) > 0.004 ? `${left > 0 ? d.short : d.over} ${said(Math.abs(left))}` : "";
      };
      month.addEventListener("input", () => { month.toggleAttribute("data-dirty", true); show(); });
      month.addEventListener("submit", (e) => {
        e.preventDefault();
        ask("/edit/payslip", {
          employer: month.dataset.employer, month: x.month.value, date: x.date.value, days: x.days.value, received: x.received.value, account: x.account.value,
          values: Object.fromEntries(items.map((i) => [i.dataset.item, i.value])),
        }, month.querySelector(".said"));
      });
      show();
    }
    const change = (c) => ask("/edit/settings", { changes: [{ group: set.dataset.was, ...c }] }, set.querySelector(".said"));
    set.addEventListener("input", () => set.toggleAttribute("data-dirty", true));
    set.addEventListener("click", (e) => {
      const lines = set.querySelector(".lines");
      if (e.target.matches(".less")) {
        if (lines.children.length > 1) { e.target.closest(".line").remove(); set.toggleAttribute("data-dirty", true); }
      } else if (e.target.matches(".add-line")) {
        const next = lines.lastElementChild.cloneNode(true);
        for (const i of next.querySelectorAll("input:not([name=on])")) { i.value = ""; i.checked = false; }
        lines.append(next);
        next.querySelector("input").focus();
      } else if (e.target.matches(".off")) change({ do: "payslip-remove" });
    });
    set.addEventListener("submit", (e) => {
      e.preventDefault();
      const of = (row, name) => row.querySelector(`[name=${name}]`), x = set.elements;
      const items = [...set.querySelectorAll(".line")].map((l) => ({ name: of(l, "name").value, account: of(l, "on").value, amount: of(l, "amount").value, deduct: of(l, "deduct").checked }));
      change({ do: "payslip", slip: { employer: x.employer.value, slug: x.slug.value, account: x.account.value, items } });
    });
  }

  const loan = dues.querySelector("form.loan");
  if (loan) {
    const x = loan.elements, plain = x.amount.placeholder;
    for (const button of dues.querySelectorAll("[data-deal]")) {
      button.addEventListener("click", () => {
        loan.closest("details").open = true;
        // Never move a partially filled repayment to another person.
        if (!loan.hasAttribute("data-dirty")) {
          x.deal.value = button.dataset.deal;
          x.name.value = button.closest(".person").dataset.person;
          kinds();
          x.amount.focus();
        }
        loan.scrollIntoView({ block: "center" });
      });
    }
    const kinds = () => {
      const deal = x.deal.value;
      for (const e of loan.querySelectorAll("[data-for]")) e.hidden = e.dataset.for !== deal;
      x.amount.placeholder = deal === "collect" || deal === "repay" ? x.amount.dataset.full : plain;
    };
    loan.addEventListener("input", (e) => { if (e.target.name === "deal") kinds(); else loan.toggleAttribute("data-dirty", true); });
    loan.addEventListener("submit", (e) => {
      e.preventDefault();
      ask("/edit/loan", {
        deal: x.deal.value, date: x.date.value, name: x.name.value, amount: x.amount.value, account: x.account.value, note: x.note.value,
        key: x.deal.value === "borrow" ? x.key.value : "", file: x.file.value,
      }, loan.querySelector(".said"));
    });
    kinds();
  }
}

// ── many entries at once ──

// Keep posting precision even when a currency has mixed scales.
function netExpenses(entries) {
  const totals = new Map();
  for (const entry of entries) for (const line of entry.querySelectorAll("[data-expense]")) {
    const currency = line.dataset.currency;
    const [whole, fraction = ""] = line.dataset.expense.split(".");
    const [sum, places] = totals.get(currency) ?? [0n, 2];
    const scale = Math.max(places, fraction.length);
    const next = sum * 10n ** BigInt(scale - places) + BigInt(whole + fraction.padEnd(scale, "0"));
    totals.set(currency, [next, scale]);
  }
  return [...totals].map(([currency, [sum, scale]]) => {
    const digits = (sum < 0n ? -sum : sum).toString().padStart(scale + 1, "0");
    const whole = BigInt(digits.slice(0, -scale)).toLocaleString("en-US");
    return (sum < 0n ? "−" : "") + whole + "." + digits.slice(-scale) + " " + currency;
  });
}

function selectionPanel(form, count, all) {
  const zh = document.documentElement.lang.startsWith("zh");
  const button = (label) => { const b = html("button", "", label); b.type = "button"; return b; };
  const view = button(zh ? "查看合计" : "Review"), back = button(zh ? "返回" : "Back");
  const tools = form.querySelector(".tools"), close = tools.querySelector(".cancel");
  const header = html("div", "pick-head", html("label", "", all, form.dataset.all), count, view, close);
  const totals = html("div", "pick-net"), preview = html("div", "pick-lines");
  const panel = html("div", "pick-panel", totals, tools, preview);
  const sheet = html("dialog", "pick-sheet", back);
  sheet.setAttribute("aria-label", view.textContent);
  form.prepend(header, panel, sheet);
  const narrow = matchMedia("(max-width: 72rem), (max-height: 30rem)");
  const place = () => {
    sheet.close();
    view.hidden = !narrow.matches;
    if (narrow.matches) sheet.append(panel);
    else header.after(panel);
  };
  narrow.addEventListener("change", place);
  place();
  view.addEventListener("click", () => sheet.showModal());
  back.addEventListener("click", () => sheet.close());
  panel.insertBefore(form.querySelector(".said"), preview);
  return (entries) => {
    // nothing chosen, nothing to review
    view.disabled = !entries.length;
    const amounts = netExpenses(entries);
    totals.replaceChildren(html("span", "", zh ? "净支出" : "Net expenses"),
      ...amounts.map(value => html("strong", "", value)));
    if (!amounts.length) totals.append(document.body.hasAttribute("data-veiled") ? "•••" : "—");
    preview.replaceChildren(...entries.map(entry => {
      const title = entry.querySelector(".what").textContent.trim();
      const lines = [...entry.querySelectorAll(".inside li:has(> .posting)")].map(line =>
        html("div", "", html("span", "", line.querySelector(".posting").textContent),
          html("b", "", line.querySelector(".units").textContent)));
      return html("details", "", html("summary", "", title || entry.querySelector(".date").textContent), ...lines);
    }));
  };
}

const batch = document.querySelector("form.batch");
if (batch) {
  // The card scrolls horizontally, so a sticky child sticks to the card, not the viewport.
  const ledger = batch.closest(".ledger-list");
  if (ledger) ledger.append(batch);
  else batch.closest(".grid").after(batch);
  const d = batch.dataset, x = batch.elements, said = batch.querySelector(".said"), count = batch.querySelector("output");
  const bodies = [...document.querySelectorAll(".journal tbody[data-id][data-kind=transaction]")];
  const box = (label) => { const b = html("input", "pick"); b.type = "checkbox"; b.setAttribute("aria-label", label); return b; };
  const all = box(d.all), picks = new Map();
  // only what is on the page to see is changed
  const seen = () => bodies.filter((b) => !b.hidden);
  const chosen = () => seen().filter((b) => picks.get(b)?.checked);
  const review = ledger && selectionPanel(batch, count, all);
  const show = () => {
    const entries = chosen(), n = entries.length;
    review?.(entries);
    count.textContent = `${n} ${d.chosen}`;
    all.checked = n > 0 && n === seen().length;
    all.indeterminate = n > 0 && !all.checked;
    batch.querySelector("button.main").disabled = !n;
    const account = x.do.value === "account";
    x.mark.hidden = account;
    x.from.hidden = x.to.hidden = !account;
  };
  const choose = html("button", "", d.choose);
  choose.type = "button";
  choose.setAttribute("aria-pressed", "false");
  choose.addEventListener("click", () => {
    const on = batch.hidden;
    batch.hidden = !on;
    choose.setAttribute("aria-pressed", String(on));
    if (on && !picks.size) {
      if (!ledger) count.before(all);
      for (const b of bodies) {
        const c = box(b.querySelector(".what").textContent.trim());
        picks.set(b, c);
        b.querySelector(".date").prepend(c);
      }
    }
    document.querySelector(".journal").classList.toggle("picking", on);
    show();
  });
  batch.querySelector(".cancel").addEventListener("click", () => {
    for (const pick of picks.values()) pick.checked = false;
    batch.reset();
    choose.click();
    choose.focus();
  });
  if (bodies.length) document.querySelector(".show").append(html("div", "tabs", choose));
  let last = null;
  document.querySelector(".journal").addEventListener("click", (e) => {
    if (ledger && !batch.hidden && !e.target.closest("a,button,input,.inside")) {
      const pick = picks.get(e.target.closest("tbody"));
      if (pick) {
        e.stopPropagation();
        pick.dispatchEvent(new MouseEvent("click", { bubbles: true, shiftKey: e.shiftKey }));
        return;
      }
    }
    if (!e.target.classList.contains("pick")) return;
    e.stopPropagation();
    // with shift, the ones between too
    const list = seen(), at = list.indexOf(e.target.closest("tbody"));
    if (e.shiftKey && last !== null) for (let i = Math.min(at, last); i <= Math.max(at, last); i += 1) picks.get(list[i]).checked = e.target.checked;
    last = at;
    show();
  }, true);
  document.querySelector(".show").addEventListener("click", () => { last = null; if (!batch.hidden) show(); });
  all.addEventListener("click", () => { seen().forEach((b) => { picks.get(b).checked = all.checked; }); show(); });
  batch.addEventListener("change", show);
  const go = once(async (force) => {
    const entries = chosen().map((b) => ({ id: b.dataset.id, was: b.dataset.was })), account = x.do.value === "account";
    const r = await send("/edit/batch", { do: x.do.value, from: x.from.value, to: account ? x.to.value : x.mark.value, entries, force });
    if (r.status !== 200) return say(said, r, d, () => go(true));
    sessionStorage.setItem("batch", `${r.changed} ${d.changed}`);
    location.reload();
  });
  batch.addEventListener("submit", (e) => { e.preventDefault(); if (chosen().length) go(false); });
  const before = sessionStorage.getItem("batch");
  sessionStorage.removeItem("batch");
  if (before) {
    choose.click();
    if (ledger) batch.append(html("div", "done", before));
    else said.replaceChildren(before);
  }
}

// the language of the pages: kept by the server's cookie, for the page that opens ledgers in a browser too, and the
// desktop app's menu
for (const b of document.querySelectorAll("[data-language]")) {
  b.addEventListener("click", async () => {
    const language = b.dataset.language;
    const r = await send("/edit/language", { language });
    if (r.status !== 200) return;
    try {
      if (language === "auto") localStorage.removeItem("rava-language"); else localStorage.setItem("rava-language", language);
    } catch { /* kept without it */ }
    globalThis.webkit?.messageHandlers?.language?.postMessage(language);
    location.reload();
  });
}

for (const b of document.querySelectorAll("[data-veil]")) {
  b.addEventListener("click", async () => {
    if ((await send("/edit/veil", { veil: b.dataset.veil })).status === 200) location.reload();
  });
}

// what the ledger's folder keeps for new entries: each is written when it is changed
const settings = document.querySelector("form.settings");
if (settings) {
  const said = settings.querySelector(".said");
  const put = async (...changes) => {
    const r = await send("/edit/settings", { changes });
    say(said, r.status === 200 ? { status: 200 } : r, { saved: settings.dataset.saved });
    return r.status === 200;
  };
  settings.addEventListener("submit", (e) => e.preventDefault());
  settings.addEventListener("change", async (e) => {
    const { set, group } = e.target.dataset, value = e.target.value.trim();
    if (set) return put({ do: set, group, value });
    const row = e.target.closest(".posting-row"), [account, file] = [...row.children].map((i) => i.value.trim()), was = row.dataset.was;
    if (!was && !(account && file)) return;
    if (!await put({ do: "rule", was, group: account || was, value: account ? file : "" })) return;
    row.dataset.was = account && file ? account : "";
    if (!was) { const next = row.cloneNode(true); next.dataset.was = ""; for (const i of next.children) i.value = ""; row.after(next); }
  });
}

// ── searches kept by name ──

const finder = document.querySelector(".find");
if (finder) {
  const said = finder.querySelector(".said"), rows = finder.querySelector(".kept"), keep = finder.querySelector(".keep");
  const put = once(async (change) => {
    const r = await send("/edit/settings", { changes: [change] });
    if (r.status === 200) location.reload(); else say(said, r, finder.dataset);
  });
  keep?.addEventListener("click", () => {
    const name = html("input", ""), form = html("form", "naming", name, html("button", "", keep.textContent));
    name.placeholder = name.ariaLabel = keep.dataset.ask;
    name.required = true;
    name.maxLength = 200;
    form.addEventListener("submit", (e) => { e.preventDefault(); put({ do: "search", group: name.value, value: keep.dataset.query }); });
    form.addEventListener("keydown", (e) => { if (e.key === "Escape") form.replaceWith(keep); });
    keep.replaceWith(form);
    name.focus();
  });
  const manage = finder.querySelector(".manage"), OPEN = `rava-kept${base}`;
  const show = (on) => { rows.hidden = !on; manage.ariaExpanded = String(on); };
  manage?.addEventListener("click", () => { show(rows.hidden); sessionStorage.setItem(OPEN, rows.hidden ? "" : "1"); });
  if (manage && sessionStorage.getItem(OPEN)) show(true);
  const was = (li) => ({ name: li.dataset.name, query: li.dataset.query });
  rows?.addEventListener("click", (e) => {
    const what = e.target.dataset.do;
    if (what) put({ do: what, was: was(e.target.closest("li")) });
  });
  rows?.addEventListener("change", (e) => {
    const li = e.target.closest("li"), [name, query] = [...li.querySelectorAll("input")].map((i) => i.value);
    put({ do: "search", was: was(li), group: name, value: query });
  });
}

// ── subscriptions and budgets ──

for (const card of document.querySelectorAll(".subs, form.join")) {
  const words = card.dataset, W = card.matches(".limits") ? "/edit/budget" : "/edit/subscription";
  const one = turns(card);
  const ask = (body, box) => {
    const go = one(async (force) => {
      const r = await send(W, { ...body, force });
      if (r.status !== 200) return say(box, r, words, () => go(true));
      sessionStorage.setItem("opened", r.file ? `${words.saved} ${r.file}` : words.saved);
      for (const f of document.querySelectorAll("[data-dirty]")) f.removeAttribute("data-dirty");
      // an entry that is written anew has another address
      if (words.back) location.assign(words.back); else location.reload();
    });
    return go(false);
  };
  const value = (e) => (e.type === "checkbox" ? e.checked : e.value);
  const first = (e) => (e.type === "checkbox" ? e.defaultChecked : e.tagName === "SELECT" ? ([...e.options].find((o) => o.defaultSelected) ?? e.options[0])?.value : e.defaultValue);
  if (card.matches("form")) {
    const { id, was } = document.querySelector(".entry-source").dataset;
    // none is chosen at first, so a press of Save can't put the entry under a subscription it isn't part of
    const save = card.querySelector("button");
    card.elements.name.addEventListener("change", () => { save.disabled = !card.elements.name.value; });
    card.addEventListener("submit", (e) => {
      e.preventDefault();
      ask({ do: "join", name: card.elements.name.value, id, was }, card.querySelector(".said"));
    });
    continue;
  }
  for (const f of card.querySelectorAll("form")) {
    f.addEventListener("input", () => f.toggleAttribute("data-dirty", true));
    f.addEventListener("submit", (e) => {
      e.preventDefault();
      const act = e.submitter?.value, { next: _, ...own } = f.closest(".sub")?.dataset ?? {}, fields = [...f.elements].filter((x) => x.name);
      // of one that is there, what was changed; the day it counts from is always said
      const said = fields.filter((x) => W === "/edit/budget" || f.dataset.do !== "change" || x.name === "date" || value(x) !== first(x));
      ask({ ...own, do: act && act !== "stop" ? act : f.dataset.do, stop: act === "stop", ...Object.fromEntries(said.map((x) => [x.name, value(x)])), entries: f.entries }, f.querySelector(".said"));
    });
  }
  for (const b of card.querySelectorAll(".skip-next, .topup")) {
    const own = b.closest(".sub"), row = b.closest("tr")?.dataset;
    const body = row ? { do: "topup", on: b.dataset.on === "true", ...row } : { do: "skip" };
    b.addEventListener("click", () => ask({ ...own.dataset, ...body }, own.querySelector(":scope > .said")));
  }
}
for (const b of document.querySelectorAll(".as-sub")) {
  b.addEventListener("click", () => {
    const box = document.querySelector(".subs .adding"), f = box.querySelector("form"), d = b.dataset;
    f.elements.every.replaceChildren(...d.choices.split("|").filter(Boolean).map((c) => new Option(c.slice(c.indexOf("=") + 1), c.slice(0, c.indexOf("=")))));
    for (const k of ["name", "amount", "currency", "every", "date", "account", "funding", "payee"]) f.elements[k].value = d[k];
    f.elements.varies.checked = d.varies === "true";
    f.entries = JSON.parse(d.entries);
    const linked = f.querySelector(".linked");
    linked.querySelector("span").textContent = f.entries.length;
    linked.hidden = false;
    // told to be another's, they aren't its charges
    for (const k of ["account", "payee"]) f.elements[k].addEventListener("input", () => { f.entries = []; linked.hidden = true; }, { once: true });
    f.toggleAttribute("data-dirty", true);
    box.open = true;
    box.scrollIntoView({ block: "center" });
    f.elements.name.focus();
  });
}
for (const b of document.querySelectorAll("button.ignore, button.unignore")) {
  b.addEventListener("click", once(async () => {
    const change = b.matches(".ignore") ? { do: "not-a-subscription", value: b.dataset.value, on: true } : { do: "any-subscription" };
    const r = await send("/edit/settings", { changes: [change] });
    const box = b.closest("form, .subs");
    if (r.status !== 200) return say(box.querySelector(".said"), r, box.dataset);
    location.reload();
  }));
}

for (const b of document.querySelectorAll("button.fine")) {
  b.addEventListener("click", once(async () => {
    const change = { do: "fine", value: b.closest("[data-notice]").dataset.notice, on: b.dataset.on === "true" };
    const r = await send("/edit/settings", { changes: [change] });
    if (r.status !== 200) return say(b.closest(".notices").querySelector(".said"), r, {});
    location.reload();
  }));
}

// ── accounts, cards and prices ──

const opened = document.querySelector(".grid[data-saved].accounts, .grid[data-saved]:has(> .opening, > .bill)") ?? document.querySelector("form.update");
if (opened) {
  const words = opened.dataset;
  const saved = (r) => {
    sessionStorage.setItem("opened", r.file ? `${words.saved} ${r.file}` : words.saved);
    for (const f of document.querySelectorAll("[data-dirty]")) f.removeAttribute("data-dirty");
    location.reload();
  };
  const one = turns(opened);
  const ask = (path, body, box) => {
    const go = one(async (force) => {
      const r = await send(path, { ...body, force });
      if (r.status === 200) return saved(r);
      say(box, r, words, () => go(true));
    });
    return go(false);
  };
  // a form's fields by name, and what it does
  const filled = (f) => Object.fromEntries([...f.elements].filter((e) => e.name).map((e) => [e.name, e.type === "checkbox" ? e.checked : e.value]));
  const on = (f, path, more) => f.addEventListener("submit", (e) => {
    e.preventDefault();
    ask(path, { do: f.dataset.do, ...filled(f), ...more() }, f.querySelector(".said"));
  });
  const dirty = (f) => f.addEventListener("input", () => f.toggleAttribute("data-dirty", true));

  for (const f of opened.querySelectorAll("form.terms")) {
    dirty(f);
    on(f, "/edit/account", () => (f.dataset.id ? { id: f.dataset.id, was: f.dataset.was } : {}));
    // what an account can have goes by its root
    const name = f.elements.account, { assets, debts } = f.querySelector(".fields").dataset;
    const kinds = () => {
      const kind = { [assets]: "asset", [debts]: "debt" }[name.value.split(":")[0]] ?? (name.value.includes(":") ? "other" : "asset debt");
      for (const l of f.querySelectorAll("[data-kind]")) l.hidden = !kind.split(" ").some((k) => l.dataset.kind.includes(k));
    };
    name?.addEventListener("input", kinds);
    if (name) kinds();
  }
  for (const f of opened.querySelectorAll("form.called")) {
    const said = f.querySelector(".said"), button = f.querySelector("button"), name = button.textContent;
    const what = () => ({ do: "rename", account: f.dataset.account, to: f.elements.to.value });
    f.addEventListener("input", () => said.replaceChildren());
    // what it comes to first, then the same once more
    f.addEventListener("submit", once(async (e) => {
      e.preventDefault();
      const r = await send("/edit/account", { ...what(), look: true });
      if (r.status !== 200) return say(said, r, words);
      said.classList.remove("bad");
      const go = html("button", "main", r.merge ? words.merge : name);
      go.type = "button";
      const done = once(async (force) => {
        const r = await send("/edit/account", { ...what(), force });
        if (r.status !== 200) return say(said, r, words, () => done(true));
        sessionStorage.setItem("opened", words.saved);
        location.assign(base + r.to);
      });
      go.addEventListener("click", () => done(false));
      said.replaceChildren(html("ul", "", ...r.said.map((x) => html("li", "", x))), go);
    }));
  }
  for (const f of opened.querySelectorAll("form.shut:not(.called)")) {
    f.addEventListener("submit", (e) => {
      e.preventDefault();
      ask("/edit/account", { do: "close", account: f.dataset.account, date: f.elements.date.value }, f.querySelector(".said"));
    });
  }
  opened.querySelector(".reopen")?.addEventListener("click", (e) => {
    const at = e.target.closest(".shut");
    ask("/edit/account", { do: "reopen", id: at.dataset.id, was: at.dataset.was }, at.querySelector(".said"));
  });
  for (const f of opened.querySelectorAll(".bill form")) {
    const { account, closed } = f.closest(".bill").dataset;
    dirty(f);
    on(f, "/edit/card", () => ({ account, closed }));
  }

  const checking = opened.querySelector("form.checking");
  if (checking) {
    const all = [...checking.querySelectorAll("fieldset")], box = (x, n) => x.querySelector(`[name=${n}]`);
    // Move the original controls with their batch form so every currency remains editable.
    const groups = opened.querySelector(".all .groups");
    const rows = new Map([...opened.querySelectorAll(".all .groups a.one[title]")].map(a => [a.title, a]));
    const summary = checking.querySelector("summary");
    const reminder = summary.firstChild.textContent.trim(), done = document.documentElement.lang.startsWith("zh") ? "已核对" : "Checked";
    if (groups && all.every(x => rows.has(x.dataset.account))) {
      groups.before(checking);
      checking.classList.remove("card", "whole");
      checking.classList.add("inline-checks");
      checking.prepend(groups);
      const actions = checking.querySelector(":scope > details");
      const status = html("div", "check-count", summary.querySelector("output"), summary.querySelector("progress"));
      actions.querySelector(".tools").prepend(status);
      actions.open = true;
      actions.hidden = true;
      for (const x of all) {
        const row = rows.get(x.dataset.account);
        row.dataset.due = "";
        let item = row.closest(".due-row");
        if (!item) {
          item = html("div", "due-row");
          row.before(item);
          const toggle = html("button", "reminder", reminder);
          toggle.type = "button";
          toggle.setAttribute("aria-label", reminder + " " + row.title);
          toggle.setAttribute("aria-expanded", "false");
          const fields = html("div", "balances");
          fields.hidden = true;
          toggle.addEventListener("click", () => {
            fields.hidden = !fields.hidden;
            toggle.setAttribute("aria-expanded", String(!fields.hidden));
          });
          item.append(row, toggle, fields);
        }
        item.querySelector(".balances").append(x);
        x.querySelector(".verify").open = true;
      }
      // the group says how many wait, and opens them all; a row has only a dot, beside its balance
      for (const group of groups.querySelectorAll(".group:has(.due-row)")) {
        const head = html("button", "due-count");
        head.type = "button";
        const each = [...group.querySelectorAll(".due-row")];
        head.addEventListener("click", () => {
          const open = each.some((i) => i.querySelector(".balances").hidden);
          for (const i of each) if (i.querySelector(".balances").hidden === open) i.querySelector(".reminder").click();
        });
        group.querySelector("h3").append(head);
      }
      counted();
    }
    function counted() {
      for (const head of opened.querySelectorAll(".due-count")) {
        const left = head.closest(".group").querySelectorAll(".due-row:not(.confirmed)").length;
        head.textContent = left ? `${reminder} ${left}` : done;
        head.classList.toggle("confirmed", !left);
      }
      for (const dot of opened.querySelectorAll(".due-row .reminder")) dot.title = dot.textContent;
    }
    const agreed = () => all.filter((x) => box(x, "same").checked || box(x, "bank").value.trim());
    checking.addEventListener("input", (e) => {
      const x = e.target.closest("fieldset");
      // one or the other says it
      if (e.target.name === "bank" && e.target.value.trim()) box(x, "same").checked = false;
      if (e.target.name === "same" && e.target.checked) box(x, "bank").value = "";
      const count = agreed().length;
      checking.querySelector("progress").value = count;
      checking.querySelector("output").value = count + " / " + all.length;
      checking.querySelector("button.main").disabled = !count;
      checking.toggleAttribute("data-dirty", count > 0);
      if (checking.classList.contains("inline-checks")) {
        checking.querySelector(":scope > details").hidden = !count;
        const item = x.closest(".due-row");
        const complete = [...item.querySelectorAll("fieldset")].every(f => agreed().includes(f));
        item.classList.toggle("confirmed", complete);
        item.querySelector(".reminder").textContent = complete ? done : reminder;
        counted();
      }
    });
    checking.addEventListener("submit", (e) => {
      e.preventDefault();
      const each = agreed().map((x) => ({ ...x.dataset, bank: box(x, "bank").value, same: box(x, "same").checked }));
      ask("/edit/check", { agreed: each }, checking.querySelector(".said"));
    });
  }

  const find = opened.querySelector(".find-account");
  if (find) {
    const closed = opened.querySelector("button.closed"), empty = opened.querySelector("button.empty");
    const show = () => {
      const q = find.value.trim().toLowerCase().split(/\s+/), on = (b) => b?.getAttribute("aria-pressed") === "true" || q[0] !== "";
      for (const o of opened.querySelectorAll(".all .one")) {
        const name = o.dataset.name.toLowerCase();
        o.hidden = !q.every((w) => name.includes(w)) || (o.dataset.closed !== undefined && !on(closed)) || (o.dataset.empty !== undefined && o.dataset.due === undefined && !on(empty));
      }
      for (const g of opened.querySelectorAll(".all .group")) g.hidden = !g.querySelector(".one:not([hidden])");
    };
    find.addEventListener("input", show);
    for (const b of [empty, closed]) b?.addEventListener("click", () => { b.setAttribute("aria-pressed", String(b.getAttribute("aria-pressed") !== "true")); show(); });
    show();
    // how the accounts are drawn is this browser's
    const faces = opened.querySelector("button.faces");
    const draw = (on) => { opened.classList.toggle("faced", on); faces.setAttribute("aria-pressed", String(on)); };
    draw(localStorage.getItem("faces") === "1");
    faces.addEventListener("click", () => {
      const on = !opened.classList.contains("faced");
      if (on) localStorage.setItem("faces", "1"); else localStorage.removeItem("faces");
      draw(on);
    });
    const opening = opened.querySelector(".opening"), f = opening.querySelector("form");
    for (const b of opened.querySelectorAll("[data-open]")) {
      b.addEventListener("click", () => {
        f.elements.account.value = b.dataset.open;
        f.elements.date.value = b.dataset.day;
        f.elements.account.dispatchEvent(new Event("input", { bubbles: true }));
        opening.open = true;
        opening.scrollIntoView({ block: "center" });
        f.elements.name.focus();
      });
    }
    const look = opened.querySelector("#group-look");
    let of = null;
    const chosen = () => {
      for (const b of look.querySelectorAll("[data-symbol]")) b.setAttribute("aria-pressed", String(b.dataset.symbol === of.symbol));
      for (const b of look.querySelectorAll("[data-color]")) b.setAttribute("aria-pressed", String(b.dataset.color === of.color));
    };
    for (const b of opened.querySelectorAll("button.round")) {
      b.addEventListener("click", () => {
        of = { group: b.closest(".group").dataset.group, ...b.dataset, had: { ...b.dataset } };
        look.querySelector(".said").replaceChildren();
        chosen();
        look.showModal();
      });
    }
    look.addEventListener("click", (e) => {
      if (e.target === look) return look.close();
      const b = e.target.closest("[data-symbol], [data-color]");
      if (!b) return;
      if (b.dataset.symbol !== undefined) of.symbol = b.dataset.symbol; else of.color = b.dataset.color;
      chosen();
    });
    look.querySelector(".keep").addEventListener("click", async () => {
      const changes = [];
      if (of.symbol !== of.had.symbol) changes.push({ do: "icon", group: of.group, value: of.symbol });
      if (of.color !== of.had.color) changes.push({ do: "color", group: of.group, value: of.color });
      if (!changes.length) return look.close();
      const r = await send("/edit/settings", { changes });
      if (r.status === 200) saved(r); else say(look.querySelector(".said"), r, words);
    });
  }

  if (opened.matches("form.update")) {
    const said = opened.querySelector(".said"), quotes = [...opened.querySelectorAll(".quote")];
    // what was asked for is of its own day until another number is typed
    const dated = (q, day) => { q.dataset.date = day; q.querySelector("time").textContent = day; };
    for (const q of quotes) q.addEventListener("input", () => dated(q, ""));
    dirty(opened);
    opened.querySelector(".get")?.addEventListener("click", once(async (e) => {
      const b = e.target;
      b.disabled = true;
      const r = await send("/edit/quotes", {});
      b.disabled = false;
      if (r.status !== 200) return say(said, r, words);
      for (const p of r.prices) {
        const q = quotes.find((x) => x.dataset.base === p.base && x.dataset.quote === p.quote);
        // what was typed stays
        if (q && !q.querySelector("input").value) { q.querySelector("input").value = p.price; dated(q, p.date); opened.toggleAttribute("data-dirty", true); }
      }
      said.classList.toggle("bad", r.errors.length > 0);
      said.replaceChildren(...(r.errors.length ? [html("ul", "", ...r.errors.map((x) => html("li", "", x)))] : []));
    }));
    opened.addEventListener("submit", (e) => {
      e.preventDefault();
      const prices = quotes.map((x) => ({ ...x.dataset, price: x.querySelector("input").value }));
      ask("/edit/prices", { date: opened.elements.date.value, prices }, said);
    });
  }
}
{
  const before = sessionStorage.getItem("opened");
  if (before) {
    const box = html("p", "done", before);
    box.setAttribute("role", "status");
    document.querySelector("main .grid")?.prepend(box);
  }
  sessionStorage.removeItem("opened");
}
