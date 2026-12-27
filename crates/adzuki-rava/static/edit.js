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

async function send(path, body, raw) {
  busy += 1;
  try {
    const r = await fetch(`${base}${path}`, {
      method: "POST", headers: { "X-Rava-Token": site.token }, body: raw ? body : JSON.stringify(body),
    });
    const text = await r.text();
    let v;
    try { v = JSON.parse(text); } catch { v = { error: text }; }
    if (v?.version) {
      version = v.version;
      if (r.status === 200 && UNDOABLE.test(path)) offer(version);
    }
    return { status: r.status, ...(v && !Array.isArray(v) ? v : { value: v }) };
  } catch (e) {
    return { status: 0, error: String(e.message ?? e) };
  } finally {
    busy -= 1;
  }
}

// a change to entries can be taken back until the ledger is another; the source editor has its own way back, and a
// document's file isn't text
const UNDOABLE = /^\/edit\/(entry|delete|add|import|link|batch|claim|loan|order)$/;
const [W_UNDO, W_UNDONE] = site.undo.split("|"), UNDO = `rava-undo${base}`;
function offer(now, text) {
  document.querySelector(".undo")?.remove();
  try {
    if (now) sessionStorage.setItem(UNDO, now); else sessionStorage.removeItem(UNDO);
  } catch { /* offered on this page only */ }
  if (!now && !text) return;
  const b = html("button", "undo", text ?? W_UNDO);
  b.type = "button";
  if (text) { b.disabled = true; setTimeout(() => b.remove(), 4000); } else b.addEventListener("click", undo);
  document.body.append(b);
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

const load = (path) => fetch(`${base}${path}`).then((r) => r.json());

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

// ── a new entry ──

const adding = document.querySelector(".entry-form.adding");
if (adding) {
  let refund = null; // the entry this is the refund of
  const box = adding.querySelector(".postings"), look = adding.querySelector(".look"), said = adding.querySelector(".said");
  const f = adding.elements, d = adding.dataset, offers = JSON.parse(d.offers);
  const kind = () => adding.querySelector("[name=kind]:checked").value;
  const simple = () => ["expense", "income", "transfer"].includes(kind());
  // what is out of sight isn't sent
  const val = (n) => (f[n] && !f[n].disabled ? f[n].value.trim() : "");
  const chip = (text, on, title) => {
    const b = html("button", "", text);
    b.type = "button";
    if (title) b.title = title;
    b.addEventListener("click", () => { on(b); update(); });
    return b;
  };
  const pressed = (b, on) => b.setAttribute("aria-pressed", String(on));

  // ── postings ──

  // a number alone is in the usual currency
  const full = (n) => (/^-?[\d,]*\.?\d+$/.test(n.trim()) && box.dataset.currency ? `${n.trim()} ${box.dataset.currency}` : n.trim());
  const rows = () => [...box.children].map((r) => ({ account: r.children[0].value.trim(), amount: r.children[1].value.trim() }));
  const row = (account = "", amount = "") => {
    const a = html("input"), n = html("input"), x = html("button", "", "×"), r = html("div", "posting-row", a, n, x);
    a.setAttribute("list", "accounts");
    a.setAttribute("aria-label", box.dataset.account);
    a.placeholder = box.dataset.account;
    n.setAttribute("aria-label", box.dataset.amount);
    n.placeholder = `100.00 ${box.dataset.currency}`;
    a.spellcheck = n.spellcheck = false;
    a.value = account;
    n.value = amount;
    x.type = "button";
    x.setAttribute("aria-label", box.dataset.remove);
    x.addEventListener("click", () => { r.remove(); more(); preview(); });
    n.addEventListener("change", () => { n.value = full(n.value); });
    box.append(r);
  };
  // there is always an empty row, and two to begin with
  const more = () => { while (box.children.length < 2 || [...box.lastChild.querySelectorAll("input")].some((i) => i.value.trim())) row(); };

  // ── others who pay, and others it is for ──

  const pairs = (n) => adding.querySelector(`[data-list=${n}]`);
  const pair = (n, first = "") => {
    const a = html("input"), m = html("input"), x = html("button", "", "×"), who = n === "shares";
    a.spellcheck = m.spellcheck = false;
    if (!who) a.setAttribute("list", "accounts");
    a.placeholder = who ? d.who : box.dataset.account;
    a.setAttribute("aria-label", a.placeholder);
    m.placeholder = who ? d.even : box.dataset.amount;
    m.setAttribute("aria-label", box.dataset.amount);
    m.inputMode = "decimal";
    a.value = first;
    x.type = "button";
    x.setAttribute("aria-label", d.remove);
    const r = html("div", "posting-row", a, m, x);
    x.addEventListener("click", () => { r.remove(); update(); });
    pairs(n).append(r);
    return first ? m : a;
  };
  const listed = (n) => {
    const at = pairs(n);
    if (!at || at.closest("[hidden]")) return [];
    const all = [...at.children].map((r) => ({ first: r.children[0].value.trim(), amount: r.children[1].value.trim() }));
    return all.filter((x) => x.first || x.amount).map((x) => ({ [n === "shares" ? "name" : "account"]: x.first, amount: x.amount }));
  };

  // ── what there is to choose from ──

  // set by hand: a payee chosen after it doesn't change it
  const picked = new Set();
  const often = adding.querySelector(".often"), groups = adding.querySelector(".groups"), within = adding.querySelector(".within");
  const happening = adding.querySelector(".events");
  let shown = "", all = false, events = null;
  const holding = (a) => (offers[kind()] ?? []).find((g) => g.accounts.includes(a));
  const choices = () => {
    const now = `${kind()} ${f.category.value} ${all}`;
    if (now === shown) return;
    shown = now;
    often.replaceChildren(...offers.often.filter((o) => o.kind === kind()).map((o) => {
      const b = chip(o.amount ? `${o.label} ${o.amount}` : o.label, () => {
        f.payee.value = o.payee;
        f.narration.value = o.narration;
        f.currency.value = o.currency;
        // an amount typed before stays
        if (!picked.has("sum") || !f.sum.value.trim()) { f.sum.value = o.amount ?? ""; picked.delete("sum"); }
        [f.from.value, f[o.kind === "transfer" ? "to" : "category"].value] = [o.own, o.of];
        for (const n of ["from", "to", "category"]) picked.add(n);
        if (!f.sum.value) f.sum.focus();
      }, [o.narration, o.of, o.own].filter(Boolean).join(" · "));
      b.classList.toggle("due", o.due);
      return b;
    }));
    often.hidden ||= !often.children.length;
    if (kind() === "transfer" || !simple()) return;
    const list = offers[kind()], mine = holding(f.category.value);
    let some = all ? list : list.slice(0, 8);
    if (mine && !some.includes(mine)) some = [...some.slice(0, -1), mine];
    groups.replaceChildren(...some.map((g) => {
      const b = chip(g.name, () => { f.category.value = g.accounts[0]; picked.add("category"); }, g.accounts[0]);
      pressed(b, g === mine);
      return b;
    }));
    if (list.length > 8) {
      const b = chip(d.all, () => { all = !all; });
      b.setAttribute("aria-expanded", String(all));
      groups.append(b);
    }
    within.replaceChildren(...(mine?.accounts.length > 1 ? mine.accounts : []).map((a) => {
      const b = chip(a.split(":").slice(2).join(":") || mine.name, () => { f.category.value = a; picked.add("category"); }, a);
      pressed(b, a === f.category.value);
      return b;
    }));
    within.hidden = !within.children.length;
  };
  for (const into of ["from", "to"]) {
    const at = adding.querySelector(`[data-into=${into}]`);
    at.prepend(...offers.own.map(([a, name]) => chip(name, () => { f[into].value = a; picked.add(into); }, a)));
  }
  // what goes on that day, unless it was said otherwise
  const lasting = () => offers.events.filter((e) => e.from <= f.date.value && (!e.until || e.until >= f.date.value));
  const marks = () => {
    const on = lasting().map((e) => e.tag), tags = kind() === "transfer" || !simple() ? [] : (events ?? on).filter((t) => on.includes(t));
    return [val("marks"), ...tags.map((t) => `#${t}`)].filter(Boolean).join(" ");
  };

  // ── what is shown ──

  const back = (n) => {
    const t = new Date();
    t.setDate(t.getDate() - n);
    return t.toLocaleDateString("sv");
  };
  const show = () => {
    const now = kind(), from = f.from.value.trim(), to = f.to.value.trim();
    // what is moved is in the currency of the account it leaves
    if (now === "transfer" && offers.in[from] && !picked.has("currency")) f.currency.value = offers.in[from];
    const other = now === "transfer" ? to : from, in_other = offers.in[other];
    const when = {
      crossed: Boolean(in_other && f.currency.value !== in_other) || (now === "transfer" && Boolean(from) && from === to),
      claimed: Boolean(f.claim?.value),
      unclaimed: now !== "expense" || !f.claim?.value,
      discounted: Boolean(f.discount.value.trim()),
      charged: Boolean(f.fee?.value.trim()),
      separate: Boolean(f.fee?.value.trim()) && f.fee_mode?.value === "separate",
    };
    for (const e of adding.querySelectorAll("[data-for], [data-when]")) {
      e.hidden = Boolean(e.dataset.for && !e.dataset.for.split(" ").includes(now)) || (e.dataset.when ? !when[e.dataset.when] : false);
    }
    for (const o of adding.querySelectorAll("[data-only]")) {
      o.hidden = o.disabled = o.dataset.only !== now;
      if (o.disabled && o.selected) o.parentElement.value = "";
    }
    for (const i of adding.querySelectorAll(".fields :is(input, select), .postings input")) i.disabled = Boolean(i.closest("[data-for][hidden], [data-when][hidden]"));
    adding.querySelector(".other").textContent = when.crossed && in_other !== f.currency.value ? in_other : "";
    f.received.placeholder = now === "transfer" && from === to ? "100.00 USD" : "";
    choices();
    for (const at of adding.querySelectorAll("[data-into]")) for (const b of at.children) if (b.title) pressed(b, b.title === f[at.dataset.into].value);
    for (const b of adding.querySelectorAll("[data-back]")) pressed(b, back(Number(b.dataset.back)) === f.date.value);
    for (const b of adding.querySelectorAll(".who button[data-name]")) pressed(b, listed("shares").some((x) => x.name === b.dataset.name));
    const on = lasting();
    happening.replaceChildren(...on.map((e) => {
      const has = () => (events ?? on.map((x) => x.tag));
      const b = chip(e.title, () => { events = has().includes(e.tag) ? has().filter((t) => t !== e.tag) : [...has(), e.tag]; }, `#${e.tag}`);
      pressed(b, has().includes(e.tag));
      return b;
    }));
    happening.hidden ||= !on.length;
    // what is set in there, while it is closed
    const word = (n) => { const l = f[n]?.closest("label"); return val(n) && l ? l.firstChild.textContent.trim() : ""; };
    const names = ["claim", "discount", "fee"].map(word);
    if (listed("shares").length) names.push(...listed("shares").map((x) => x.name));
    names.push(...listed("funds").map((x) => x.account.split(":").at(-1)));
    adding.querySelector(".extra small").textContent = [marks(), val("flag") && f.flag.checked ? "!" : "", ...names].filter(Boolean).join(" · ");
  };

  const entry = () => {
    const e = { kind: kind(), flag: f.flag.checked ? "!" : "*", postings: rows(), refund, marks: marks(), funds: listed("funds"), shares: listed("shares") };
    for (const n of ["date", "payee", "narration", "account", "amount", "comment", "file", "sum", "currency", "category", "from", "to", "received", "rate",
      "claim", "voucher", "discount", "discount_account", "fee", "fee_mode", "fee_account"]) e[n] = val(n);
    return e;
  };
  const filled = () => {
    const e = entry();
    return Boolean(e.payee || e.narration || e.account || e.amount || e.comment || (simple() ? e.sum || e.category || e.to : e.postings.some((p) => p.account || p.amount)));
  };
  let timer, asked = 0;
  const preview = () => {
    clearTimeout(timer);
    adding.toggleAttribute("data-dirty", filled());
    timer = setTimeout(async () => {
      const mine = (asked += 1), e = entry(), is = adding.querySelector("output");
      if (simple() && /\d\s*[-+*/×÷−xX]/.test(e.sum)) {
        load(`/sum?of=${encodeURIComponent(e.sum)}&in=${encodeURIComponent(e.currency)}`).then((r) => {
          if (mine !== asked) return;
          is.hidden = !r?.is;
          is.textContent = r?.is ? `= ${r.is}` : "";
        });
      } else is.hidden = true;
      const enough = simple() ? e.sum && e.from && (e.category || e.to || e.claim)
        : e.kind === "transaction" ? e.postings.filter((p) => p.account).length > 1 : e.account && (e.amount || e.comment);
      const r = enough ? await send("/edit/add", { ...e, look: true }) : {};
      if (mine !== asked) return;
      look.hidden = !r.text && !r.error;
      // the column the numbers are written in is out of a phone's sight
      const text = matchMedia("(max-width: 44.99rem)").matches ? r.text?.replace(/(\S) {2,}(?=-?\d)/g, "$1  ") : r.text;
      look.replaceChildren(text ? `${r.file}\n\n${text}` : r.error ? html("span", "bad", r.error) : "", ...(r.errors ?? []).map((x) => html("span", "bad", `\n${x}`)));
    }, 300);
  };
  const update = () => { show(); more(); said.replaceChildren(); preview(); };

  const save = once(async (force) => {
    // the first thing that is missing
    if (simple()) {
      const lacks = ["sum", kind() === "transfer" ? "" : val("claim") ? "" : "category", "from", kind() === "transfer" ? "to" : ""].find((n) => n && !val(n));
      if (lacks) return f[lacks].focus();
    }
    const r = await send("/edit/add", { ...entry(), force });
    say(said, r, d, () => save(true));
    if (r.status !== 200) return;
    clearTimeout(timer);
    asked += 1;
    // the next one is of the same day, from the same account
    for (const n of ["payee", "narration", "marks", "account", "amount", "comment", "sum", "category", "to", "received", "rate", "claim", "voucher", "discount", "fee", "fee_mode", "fee_account"]) if (f[n]) f[n].value = "";
    for (const n of ["shares", "funds"]) pairs(n)?.replaceChildren();
    f.flag.checked = false;
    refund = events = null;
    for (const n of ["category", "to", "sum"]) picked.delete(n);
    history.replaceState(null, "", location.pathname);
    box.replaceChildren();
    more();
    look.hidden = true;
    adding.querySelector("output").hidden = true;
    adding.removeAttribute("data-dirty");
    adding.querySelector(".extra").open = false;
    show();
    (simple() ? f.sum : kind() === "transaction" ? f.payee : f.account).focus();
  });
  adding.addEventListener("submit", (e) => { e.preventDefault(); save(false); });
  adding.addEventListener("input", (e) => {
    const n = e.target.name;
    if (n === "kind") {
      localStorage.setItem("kind", kind());
      // a category of the other kind isn't one of this
      if (!holding(f.category.value)) { f.category.value = ""; picked.delete("category"); }
      picked.delete("currency");
      look.hidden = true;
    } else if (n) picked.add(n);
    update();
  });

  // ── what is known of a payee ──

  // the last transaction with the payee, or of the text, fills what wasn't chosen
  const known = async (by) => {
    const now = kind(), q = new URLSearchParams({ kind: now, payee: f.payee.value.trim() });
    if (by === "narration") q.set("narration", f.narration.value.trim());
    const last = await load(`/last?${q}`);
    if (!last || now !== kind()) return;
    if (by === "payee") adding.querySelector("#said").replaceChildren(...last.said.map((x) => { const o = html("option"); o.value = x; return o; }));
    if (!last.of) return;
    const of = now === "transfer" ? "to" : "category";
    if (!picked.has(of) && (by === "payee" || !f[of].value)) f[of].value = last.of;
    if (!picked.has("from")) f.from.value = last.own;
    show();
    preview();
  };
  f.narration.addEventListener("change", () => { if (simple() && f.narration.value.trim()) known("narration"); });
  f.payee.addEventListener("change", async () => {
    if (!f.payee.value.trim()) return;
    if (simple()) return known("payee");
    if (rows().some((p) => p.account || p.amount)) return;
    const last = await load(`/last?payee=${encodeURIComponent(f.payee.value)}`);
    if (!last || rows().some((p) => p.account || p.amount)) return;
    f.narration.value ||= last.narration;
    box.replaceChildren();
    last.postings.forEach((p) => row(p.account, p.amount));
    more();
    preview();
  });

  // ── buttons ──

  // a phone's number keys have no signs: these keep the keys up
  for (const b of adding.querySelectorAll(".ops button")) {
    b.addEventListener("pointerdown", (e) => e.preventDefault());
    b.addEventListener("click", () => {
      const at = f.sum.selectionStart ?? f.sum.value.length;
      f.sum.setRangeText(b.textContent, at, f.sum.selectionEnd ?? at, "end");
      picked.add("sum");
      f.sum.focus();
      update();
    });
  }
  for (const b of adding.querySelectorAll("[data-back]")) b.addEventListener("click", () => { f.date.value = back(Number(b.dataset.back)); update(); });
  adding.querySelector(".swap").addEventListener("click", () => {
    [f.from.value, f.to.value] = [f.to.value, f.from.value];
    // what came in is what is sent now
    if (val("received")) [f.sum.value, f.received.value] = [f.received.value, f.sum.value];
    picked.delete("currency");
    update();
  });
  const who = adding.querySelector(".who");
  who?.append(...offers.people.map((name) => {
    const b = chip(name, () => {
      const had = [...pairs("shares").children].find((r) => r.children[0].value.trim() === name);
      if (had) had.remove(); else pair("shares", name);
    });
    b.dataset.name = name;
    return b;
  }), chip("+", () => pair("shares").focus()));
  who?.lastChild.setAttribute("aria-label", d.who);
  adding.querySelector(".fund").addEventListener("click", () => { pair("funds").focus(); update(); });

  f.from.value = offers.own[0]?.[0] ?? "";
  const first = offers.in[f.from.value];
  if (first) f.currency.value = first;
  const usual = adding.querySelector(`[name=kind][value="${localStorage.getItem("kind")}"]`);
  if (usual) usual.checked = true;
  more();
  // from an entry that is there: the same again, or its refund
  const asked_for = new URLSearchParams(location.search), like = asked_for.get("like") ?? asked_for.get("refund");
  if (like) adding.querySelector("[name=kind][value=transaction]").checked = true;
  show();
  if (like) {
    load(`/like?id=${encodeURIComponent(like)}${asked_for.has("refund") ? "&refund=1" : ""}`).then((v) => {
      if (!v.postings) return say(said, { status: 404, error: v.error }, {});
      f.payee.value = v.payee;
      f.narration.value = v.narration;
      f.marks.value = v.marks;
      refund = v.refund;
      box.replaceChildren();
      v.postings.forEach((p) => row(p.account, p.amount));
      more();
      show();
      preview();
      f.date.focus();
    });
  } else if (simple()) f.sum.focus();
}

// ── one entry ──

const source = document.querySelector(".entry-source");
if (source) {
  const attach = source.querySelector(".attach"), field = source.elements.text, said = source.querySelector(".said"), was = field.value;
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
  field.addEventListener("keydown", (e) => { if (e.key === "s" && (e.metaKey || e.ctrlKey)) { e.preventDefault(); source.requestSubmit(); } });
  source.addEventListener("submit", (e) => { e.preventDefault(); save(false); });
  source.querySelector(".delete").addEventListener("click", () => { if (confirm(source.dataset.sure)) remove(false); });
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
    [...list.children].forEach((x, i) => { x.querySelector("button").disabled = i === 0; });
    go.hidden = !day.toggleAttribute("data-dirty", ids() !== was);
  };
  list.addEventListener("click", (e) => {
    const b = e.target.closest("button"), row = b?.closest("li");
    if (!row?.previousElementSibling) return;
    row.previousElementSibling.before(row);
    show();
    (b.disabled ? row.nextElementSibling.querySelector("button") : b).focus();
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
    const { was } = await load(`/was?id=${t.dataset.id}`);
    const account = t.querySelector(".posting a, .of a")?.textContent.trim();
    const date = t.querySelector(".date").textContent.trim();
    const put = (f, entry) => document_dialog({ file: f, account, date, entry: { id: entry.id, was: entry.was }, then: next(put) });
    put(file, { id: t.dataset.id, was });
  });
}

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
    const r = await load(`/source?file=${encodeURIComponent(name)}`);
    if (r.error) return say(said, { ...r, status: 400 }, words);
    file = pick.value = name;
    was = r.was;
    // set, not written in the page: a field in a page loses its first empty line
    area.value = saved = r.text;
    errors = [];
    changed();
    go(line ?? 0);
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
  editor.querySelector(".format").addEventListener("click", async () => {
    const caret = at(area.selectionStart), r = await ask("format");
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
      if (r.status === 200) location.reload(); else fail(r);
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
  const ask = (path, body, box) => {
    const go = once(async (force) => {
      const r = await send(path, { ...body, force });
      if (r.status === 200) return saved(r);
      say(box, r, words, () => go(true));
    });
    return go(false);
  };
  const before = sessionStorage.getItem("dues");
  if (before) dues.querySelector(".said")?.replaceChildren(before);
  sessionStorage.removeItem("dues");

  const waiting = dues.querySelector("form.waiting");
  const boxes = [...(waiting?.querySelectorAll("[name=advance]:not(:disabled)") ?? [])];
  if (boxes.length) {
    const all = waiting.querySelector("[data-all]"), go = waiting.querySelector("button.main"), sum = waiting.querySelector("output");
    const show = () => {
      const chosen = boxes.filter((b) => b.checked), by = new Map();
      for (const b of chosen) by.set(b.dataset.currency, (by.get(b.dataset.currency) ?? 0) + Number(b.dataset.n));
      all.checked = chosen.length === boxes.length;
      all.indeterminate = chosen.length > 0 && !all.checked;
      go.disabled = !chosen.length;
      sum.textContent = [...by].map(([c, n]) => `${n.toLocaleString("en", { minimumFractionDigits: 2, maximumFractionDigits: 6 })} ${c}`).join("  ");
    };
    waiting.addEventListener("change", (e) => {
      if (e.target === all) boxes.forEach((b) => { b.checked = all.checked; });
      show();
    });
    waiting.addEventListener("submit", (e) => {
      e.preventDefault();
      const entries = boxes.filter((b) => b.checked).map((b) => ({ id: b.dataset.id, was: b.dataset.was }));
      if (entries.length) ask("/edit/claim", { do: "claim", link: waiting.elements.link.value.trim(), entries }, waiting.querySelector(".said"));
    });
    show();
  }

  for (const b of dues.querySelectorAll("[data-pay]")) {
    const row = b.closest("tbody").querySelector(".pay"), f = row.querySelector("form"), got = f.elements.got;
    b.addEventListener("click", () => {
      row.hidden = !row.hidden;
      b.setAttribute("aria-expanded", String(!row.hidden));
      if (!row.hidden) got.select();
    });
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
    sheet.querySelector("[data-print]").addEventListener("click", () => print());
    // on paper a field is text, which wraps
    sheet.addEventListener("input", (e) => { if (e.target.parentElement.dataset.text !== undefined) e.target.parentElement.dataset.text = e.target.value; });
    sheet.addEventListener("change", (e) => {
      const { id, was } = e.target.closest("tr").dataset;
      ask("/edit/claim", { do: "fields", [e.target.name]: e.target.value.trim(), entries: [{ id, was }] }, said);
    });
    for (const b of sheet.querySelectorAll("[data-off]")) {
      b.addEventListener("click", () => {
        const { id, was } = b.closest("tr").dataset;
        ask("/edit/claim", { do: "remove", link: sheet.dataset.link, entries: [{ id, was }] }, said);
      });
    }
  }

  const loan = dues.querySelector("form.loan");
  if (loan) {
    const x = loan.elements, plain = x.amount.placeholder;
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

const batch = document.querySelector("form.batch");
if (batch) {
  const d = batch.dataset, x = batch.elements, said = batch.querySelector(".said"), count = batch.querySelector("output");
  const bodies = [...document.querySelectorAll(".journal tbody[data-id][data-kind=transaction]")];
  const box = (label) => { const b = html("input", "pick"); b.type = "checkbox"; b.setAttribute("aria-label", label); return b; };
  const all = box(d.all), picks = new Map();
  // only what is on the page to see is changed
  const seen = () => bodies.filter((b) => !b.hidden);
  const chosen = () => seen().filter((b) => picks.get(b)?.checked);
  const show = () => {
    const n = chosen().length;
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
      count.before(all);
      for (const b of bodies) {
        const c = box(b.querySelector(".what").textContent.trim());
        picks.set(b, c);
        b.querySelector(".date").prepend(c);
      }
    }
    document.querySelector(".journal").classList.toggle("picking", on);
    show();
  });
  if (bodies.length) document.querySelector(".show").append(html("div", "tabs", choose));
  let last = null;
  document.querySelector(".journal").addEventListener("click", (e) => {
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
  if (before) { choose.click(); said.replaceChildren(before); }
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
