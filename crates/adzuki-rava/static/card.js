// A new entry. The card is laid out for a phone, with its own number keys, and laid out again by card.css where there
// is room. What is chosen goes into the form's fields; the server makes the transaction of them.
"use strict";

const adding = document.querySelector(".entry-form.adding");
if (adding) {
  const $ = (s) => adding.querySelector(s), $$ = (s) => [...adding.querySelectorAll(s)];
  const box = $(".postings"), look = $(".look"), said = $(".money .said"), f = adding.elements, d = adding.dataset, offers = JSON.parse(d.offers);
  const small = matchMedia("(max-width: 44.99rem)"), DRAFT = `rava-draft${base}:${offers.ledger}`;
  const [MORE, TAGS] = d.more.split("|");
  let refund = null; // the entry this is the refund of
  let copied = false, drafted = false, events = null, worth = NaN;
  const picked = new Set(); // set by hand: a payee chosen after it doesn't change it
  const kind = () => $("[name=kind]:checked").value;
  const simple = () => ["expense", "income", "transfer"].includes(kind());
  // what is out of sight isn't sent
  const val = (n) => (f[n] && !f[n].disabled ? f[n].value.trim() : "");
  const button = (cls, on, ...kids) => {
    const b = html("button", cls, ...kids);
    b.type = "button";
    if (on) b.addEventListener("click", () => on(b));
    return b;
  };
  const chip = (text, on, title) => {
    const b = button("", () => { on(b); update(); }, text);
    if (title) b.title = title;
    return b;
  };
  const icon = (name) => {
    const NS = "http://www.w3.org/2000/svg", s = document.createElementNS(NS, "svg"), u = document.createElementNS(NS, "use");
    s.setAttribute("class", "icon");
    s.setAttribute("aria-hidden", "true");
    u.setAttribute("href", `#i-${name}`);
    s.append(u);
    return s;
  };
  // what is there already stays: a click that began on it would be lost
  const fit = (at, ...kids) => {
    const had = [...at.children], as = (a, b) => a instanceof Element && a.tagName === b.tagName && a.title === b.title && a.innerHTML === b.innerHTML;
    if (had.length !== kids.length || at.childNodes.length !== kids.length || !kids.every((k, i) => as(k, had[i]))) return at.replaceChildren(...kids);
    kids.forEach((k, i) => { for (const n of ["class", "aria-pressed"]) if (k.hasAttribute(n)) had[i].setAttribute(n, k.getAttribute(n)); });
  };
  const pressed = (b, on) => b.setAttribute("aria-pressed", String(on));
  // held down does one thing, pressed another
  const hold = (b, press, held) => {
    let timer, done = false, at = null;
    const stop = () => clearTimeout(timer);
    b.addEventListener("pointerdown", (e) => {
      done = false;
      at = [e.clientX, e.clientY];
      stop();
      if (held && e.button === 0) timer = setTimeout(() => { done = true; held(); }, 500);
    });
    b.addEventListener("pointermove", (e) => { if (at && Math.hypot(e.clientX - at[0], e.clientY - at[1]) > 8) stop(); });
    for (const n of ["pointerup", "pointercancel", "pointerleave"]) b.addEventListener(n, stop);
    b.addEventListener("contextmenu", (e) => { if (done || e.pointerType === "touch") e.preventDefault(); });
    b.addEventListener("click", () => { stop(); if (done) done = false; else press(); });
  };

  // ── sheets ──

  const open = (id) => {
    for (const s of $$("dialog[open]")) s.close();
    const s = $(`dialog#${id}`);
    show();
    // a phone's keyboard comes up for a field only when it is touched
    s.tabIndex = -1;
    s.toggleAttribute("autofocus", small.matches);
    s.showModal();
    return s;
  };
  for (const s of $$("dialog")) {
    s.addEventListener("click", (e) => { 
      const r = s.getBoundingClientRect(), out = e.clientX < r.left || e.clientX > r.right || e.clientY < r.top || e.clientY > r.bottom;
      // a key pressed on a button is a click without a place
      if ((e.target === s && e.detail && out) || e.target.closest(".close")) s.close();
    });
    s.addEventListener("close", () => update());
  }
  for (const b of $$("[data-open]")) {
    b.addEventListener("click", () => {
      const s = open(b.dataset.open);
      if (b.dataset.open === "ways-to-pay" && !small.matches) f.received.closest("[hidden]") ? f.currency.focus() : f.received.focus();
      else if (b.dataset.open === "days") s.querySelector("button").focus();
    });
  }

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

  const pairs = (n) => $(`[data-list=${n}]`);
  const pair = (n, first = "", amount = "") => {
    const a = html("input"), m = html("input"), x = html("button", "", "×"), who = n === "shares";
    a.spellcheck = m.spellcheck = false;
    if (!who) a.setAttribute("list", "accounts");
    a.placeholder = who ? d.who : box.dataset.account;
    a.setAttribute("aria-label", a.placeholder);
    m.placeholder = who ? d.even : box.dataset.amount;
    m.setAttribute("aria-label", box.dataset.amount);
    m.inputMode = "decimal";
    a.value = first;
    m.value = amount;
    x.type = "button";
    x.setAttribute("aria-label", d.remove);
    const r = html("div", "posting-row", a, m, x);
    x.addEventListener("click", () => { r.remove(); update(); });
    pairs(n).append(r);
    return first ? m : a;
  };
  const listed = (n) => {
    const at = pairs(n);
    if (!at || at.closest("[data-for][hidden], [data-when][hidden]")) return [];
    const all = [...at.children].map((r) => ({ first: r.children[0].value.trim(), amount: r.children[1].value.trim() }));
    return all.filter((x) => x.first || x.amount).map((x) => ({ [n === "shares" ? "name" : "account"]: x.first, amount: x.amount }));
  };

  // ── categories ──

  const groups = () => offers[kind()] ?? [];
  const holding = (a) => groups().find((g) => g.accounts.includes(a));
  const called = (a) => offers.names[a] ?? a.split(":").at(-1);
  // a group keeps its cell on this device, however often others are used
  const placed = () => {
    const key = `rava-cells${base}:${offers.ledger}:${kind()}`;
    let had = [];
    try { had = JSON.parse(localStorage.getItem(key)) ?? []; } catch { /* set again below */ }
    const all = groups(), ids = all.map((g) => g.id);
    const order = [...had.filter((i) => ids.includes(i)), ...ids.filter((i) => !had.includes(i))];
    localStorage.setItem(key, JSON.stringify(order));
    return order.map((i) => all.find((g) => g.id === i));
  };
  const take = (a) => { f.category.value = a; picked.add("category"); };
  const cell = (g, on) => {
    const b = button("cell", on, html("span", "round", icon(g.icon)), html("span", "", g.name));
    b.title = g.last;
    b.classList.toggle("several", g.accounts.length > 1);
    return b;
  };
  const inner = (g, then) => g.accounts.map((a) => {
    const b = chip(a === g.id ? g.name : called(a), () => { take(a); then?.(); }, a);
    pressed(b, a === f.category.value);
    return b;
  });
  let was = null;
  const cells = () => {
    if (!simple() || kind() === "transfer") return;
    const all = placed(), mine = holding(f.category.value), room = small.matches ? 7 : 11;
    let some = all.length > room + 1 ? all.slice(0, room) : all;
    if (mine && !some.includes(mine)) some = [...some.slice(0, -1), mine];
    const to = $(".middle > .cells");
    fit(to, ...some.map((g) => {
      const b = cell(g, () => {
        if (g !== holding(f.category.value)) take(g.last);
        else if (g.accounts.length > 1) {
          const s = open("one");
          s.setAttribute("aria-label", g.name);
          s.firstElementChild.replaceChildren(html("div", "chips", ...inner(g, () => s.close())));
          return;
        }
        update();
      });
      pressed(b, g === mine);
      return b;
    }), ...(all.length > some.length ? [button("cell", () => {
      find("");
      open("all");
    }, html("span", "round", icon("layout-grid")), html("span", "", d.all))] : []));
    const parts = mine?.accounts.length > 1 ? inner(mine) : [];
    fit($(".within"), ...parts);
    $(".within").hidden = !parts.length;
    if (mine && mine !== was) $(".within").scrollIntoView({ block: "nearest" });
    was = mine;
  };
  const everything = $("#all"), search = everything.querySelector(".find");
  const find = (q) => {
    search.value = q;
    const has = (...t) => t.join(" ").toLowerCase().includes(q.trim().toLowerCase());
    const done = () => everything.close();
    const found = placed().map((g) => [g, has(g.name) ? g.accounts : g.accounts.filter((a) => has(a, called(a)))]).filter(([, l]) => l.length);
    everything.querySelector(".cells").replaceChildren(...found.filter(([g, l]) => !q || l.length === g.accounts.length).map(([g]) => {
      const b = cell(g, () => { take(g.last); done(); });
      pressed(b, g === holding(f.category.value));
      return b;
    }));
    const lists = found.filter(([g]) => g.accounts.length > 1).map(([g, l]) => html("section", "", html("p", "", g.name), html("div", "chips", ...inner({ ...g, accounts: l }, done))));
    everything.querySelector(".picks").replaceChildren(...(found.length ? lists : [html("p", "", d.none)]));
  };
  search.addEventListener("input", () => find(search.value));

  // ── accounts ──

  const own = new Map(offers.own.map(([a, name, more]) => [a, { name, ...more }]));
  const twice = (name) => offers.own.filter((o) => o[1] === name).length > 1;
  const held = (a, by = 0, of = f.currency.value) => {
    const o = own.get(a), c = Object.keys(o?.left ?? {}).includes(f.currency.value) ? f.currency.value : offers.in[a] ?? Object.keys(o?.left ?? {})[0];
    if (!c) return "";
    const sign = o.debt ? -1 : 1, was = o.left[c] ?? "0", n = Number(was.replaceAll(",", "").replace("−", "-")), places = Math.max(2, (was.split(".")[1] ?? "").length);
    const said = (x) => (x * sign || 0).toLocaleString("en-US", { minimumFractionDigits: places, maximumFractionDigits: places });
    const now = by && c === of ? ` → ${said(n + by)}` : "";
    return `${o.debt ? d.owing : d.left} ${said(n)}${now} ${c}`;
  };
  // what a transfer does to one side of it, and in which currency; nothing is said of what can't be told
  const moves = (side, crossed) => {
    const n = (x) => (x ? Number(x.replaceAll(",", "")) : 0), fee = n(val("fee")), mode = val("fee_mode"), c = f.currency.value;
    if (f.from.value === f.to.value) return [0, c];
    const paid = fee && mode === "separate" && val("fee_account") === f[side].value ? fee : 0;
    if (side === "from") return [-worth - (mode ? 0 : fee) - paid, c];
    if (crossed) return [val("received") ? n(val("received")) - paid : 0, offers.in[f.to.value]];
    return [worth - (mode === "included" || mode === "deducted" ? fee : 0) - paid, c];
  };
  const accounts = $("#accounts-sheet"), filter = accounts.querySelector(".find");
  let into = "from";
  const list = (q) => {
    filter.value = q;
    const has = (t) => t.toLowerCase().includes(q.trim().toLowerCase());
    const all = [...own].filter(([a, o]) => has(`${a} ${o.name}`));
    accounts.querySelector(".picks").replaceChildren(...all.map(([a, o]) => {
      const b = button("line", () => { choose(into, a); accounts.close(); }, icon(o.icon), html("span", "", o.name, ...(twice(o.name) ? [html("small", "", a.split(":").slice(1, -1).join(" "))] : [])), html("span", "n", held(a)));
      b.title = a;
      pressed(b, a === f[into].value);
      return b;
    }), ...(all.length ? [] : [html("p", "", d.none)]));
  };
  const choose = (n, a) => {
    f[n].value = a;
    picked.add(n);
    // what is moved is in the currency of the account it leaves, and what is spent too unless it was said
    if (n === "from" && offers.in[a] && (kind() === "transfer" || !picked.has("currency"))) {
      if (![...f.currency.options].some((o) => o.value === offers.in[a])) f.currency.add(new Option(offers.in[a]));
      f.currency.value = offers.in[a];
    }
  };
  filter.addEventListener("input", () => list(filter.value));
  const ask = (n) => {
    into = n;
    list("");
    const s = open("accounts-sheet");
    if (small.matches) s.querySelector(".line[aria-pressed=true], .line")?.focus();
  };
  for (const b of $$("[data-pick]")) b.addEventListener("click", () => ask(b.dataset.pick));
  $(".swap").addEventListener("click", () => {
    [f.from.value, f.to.value] = [f.to.value, f.from.value];
    // what came in is what is sent now
    if (val("received")) [f.sum.value, f.received.value] = [f.received.value, f.sum.value];
    if (offers.in[f.from.value]) choose("from", f.from.value);
    update();
  });
  for (const s of $$("select.owned")) s.append(...[...own].filter(([, o]) => !o.owed).map(([a, o]) => new Option(twice(o.name) ? a : o.name, a)));

  // ── what is entered often ──

  const clear = (...names) => { for (const n of names) if (f[n]) { if (f[n].type === "checkbox") f[n].checked = false; else f[n].value = n === "discount_account" ? f[n].defaultValue : ""; } };
  const extras = () => {
    clear("received", "rate", "claim", "voucher", "discount", "discount_account", "fee", "fee_mode", "person", "topup");
    for (const n of ["shares", "funds"]) pairs(n)?.replaceChildren();
  };
  const fill = (o) => {
    extras();
    f.payee.value = o.payee;
    f.narration.value = o.narration;
    choose("from", o.own);
    f.currency.value = o.currency;
    // an amount typed before stays
    if (!picked.has("sum") || !f.sum.value.trim()) { f.sum.value = o.amount ?? ""; picked.delete("sum"); }
    f[o.kind === "transfer" ? "to" : "category"].value = o.of;
    for (const n of ["to", "category"]) picked.add(n);
  };
  let shown = "";
  const often = () => {
    if (shown === kind()) return;
    shown = kind();
    $(".often").replaceChildren(...offers.often.filter((o) => o.kind === kind()).map((o) => {
      const b = button("", null, o.amount ? `${o.label} ${o.amount}` : o.label);
      b.title = [o.narration, o.of, o.own].filter(Boolean).join(" · ");
      b.classList.toggle("due", o.due);
      hold(b, () => { fill(o); update(); if (!f.sum.value) f.sum.focus(); }, o.amount && (() => { f.sum.value = ""; clear("marks", "flag"); events = null; fill(o); update(); save(false, true); }));
      return b;
    }));
  };

  // ── tags, and what goes on that day unless it was said otherwise ──

  const lasting = () => offers.events.filter((e) => e.from <= f.date.value && (!e.until || e.until >= f.date.value));
  const marks = () => {
    const on = lasting().map((e) => e.tag), tags = kind() === "transfer" || !simple() ? [] : (events ?? on).filter((t) => on.includes(t));
    return [val("marks"), ...tags.map((t) => `#${t}`)].filter(Boolean).join(" ");
  };
  const words = () => f.marks.value.trim().split(/\s+/).filter(Boolean);
  const tags = () => {
    const known = offers.tags.filter((t) => !offers.events.some((e) => e.tag === t)).slice(0, 12).map((t) => `#${t}`);
    // a subscription's link, for its charge or what is paid on top
    if (kind() === "expense") known.push(...offers.subs.map((l) => `^${l}`));
    fit($(".tags"), ...known.map((t) => {
      const b = chip(t, () => { f.marks.value = (words().includes(t) ? words().filter((w) => w !== t) : [...words(), t]).join(" "); }, t);
      pressed(b, words().includes(t));
      return b;
    }));
  };

  // ── what is shown ──

  const back = (n) => {
    const t = new Date();
    t.setDate(t.getDate() - n);
    return t.toLocaleDateString("sv");
  };
  const summed = () => /\d\s*[-+*/×÷−xX(]/.test(f.sum.value);
  // too little room for the keys to stay below: all of it is pushed along together
  const room = () => {
    adding.classList.remove("long");
    const m = $(".middle");
    adding.classList.toggle("long", small.matches && simple() && !adding.classList.contains("writing") && m.clientHeight < 150);
  };
  addEventListener("resize", room);
  const show = () => {
    const now = kind(), from = f.from.value, to = f.to.value;
    adding.dataset.now = now;
    adding.classList.toggle("simple", simple());
    const in_other = offers.in[now === "transfer" ? to : from];
    const when = {
      crossed: Boolean(in_other && f.currency.value !== in_other) || (now === "transfer" && Boolean(from) && from === to),
      claimed: Boolean(f.claim?.value),
      unclaimed: now !== "expense" || !f.claim?.value,
      discounted: Boolean(f.discount.value.trim()),
      charged: Boolean(f.fee?.value.trim()),
      separate: Boolean(f.fee?.value.trim()) && f.fee_mode?.value === "separate",
      personal: Boolean(offers.personal) && (from === offers.personal || from.startsWith(`${offers.personal}:`)),
      subscribed: words().some((w) => offers.subs.includes(w.slice(1))),
    };
    for (const e of $$("[data-for], [data-when]")) {
      e.hidden = Boolean(e.dataset.for && !e.dataset.for.split(" ").includes(now)) || (e.dataset.when ? !when[e.dataset.when] : false);
    }
    for (const o of $$("[data-only]")) {
      o.hidden = o.disabled = o.dataset.only !== now;
      if (o.disabled && o.selected) o.parentElement.value = "";
    }
    for (const i of $$("[data-for] :is(input, select), [data-when] :is(input, select), :is(.text, .fields) :is(input, select)")) i.disabled = Boolean(i.closest("[data-for][hidden], [data-when][hidden]"));
    $(".crossed .other").textContent = when.crossed && in_other !== f.currency.value ? in_other : "";
    f.received.placeholder = now === "transfer" && from === to ? "100.00 USD" : "";
    f.sum.inputMode = small.matches ? "none" : "decimal";
    const long = Math.max(1, f.sum.value.length);
    f.sum.style.fontSize = `max(1rem, min(${Math.max(1.25, Math.min(2.25, 20 / long))}rem, ${100 / long}vw))`;
    $(".currency").textContent = f.currency.value;
    $(".acts .main").classList.toggle("sums", small.matches && simple() && summed());
    if (simple()) {
      often();
      $(".often").hidden = !$(".often").children.length;
      cells();
    }
    for (const b of $$(".side")) {
      const a = f[b.dataset.pick].value, o = own.get(a), [by, of] = moves(b.dataset.pick, when.crossed);
      fit(b, html("small", "", b.dataset.name), ...(a ? [icon(o?.icon ?? "landmark"), html("b", "", o?.name ?? a), html("span", "", o ? held(a, by || 0, of) : "")] : [html("b", "", b.dataset.choose)]));
      b.title = a;
    }
    const pays = own.get(from);
    fit($(".paid"), icon(pays?.icon ?? "wallet"), html("span", "", pays?.name ?? (from || d.choose)));
    $(".paid").title = from;
    const days = d.days.split("|"), ago = [0, 1, 2].find((n) => back(n) === f.date.value);
    fit($(".day"), icon("calendar"), html("span", "", ago === undefined ? f.date.value : days[ago]));
    for (const b of $$("[data-back]")) pressed(b, back(Number(b.dataset.back)) === f.date.value);
    for (const b of $$(".who button[data-name]")) pressed(b, listed("shares").some((x) => x.name === b.dataset.name));
    const on = lasting();
    fit($(".events"), ...on.map((e) => {
      const has = () => (events ?? on.map((x) => x.tag));
      const b = chip(e.title, () => { events = has().includes(e.tag) ? has().filter((t) => t !== e.tag) : [...has(), e.tag]; }, `#${e.tag}`);
      pressed(b, has().includes(e.tag));
      return b;
    }));
    $(".events").hidden ||= !on.length;
    tags();
    $(".tags").hidden ||= !$(".tags").children.length;
    // each line leads to where it is set
    const lines = [], c = f.currency.value, line = (sheet, text, wrong) => lines.push(button(wrong ? "bad" : "", () => open(sheet), text));
    if (when.crossed) line("ways-to-pay", val("received") ? `= ${val("received")} ${when.crossed && in_other !== c ? in_other : ""}` : val("rate") ? `1 ${c} = ${val("rate")} ${in_other}` : d.rate, !val("received") && !val("rate"));
    if (val("fee")) line("ways-to-pay", `${d.fee} ${val("fee")}`);
    for (const x of listed("funds")) line("further", `${own.get(x.account)?.name ?? called(x.account)} ${x.amount}`);
    if (listed("shares").length) line("further", listed("shares").map((x) => x.name).join(" · "));
    const word = (n) => f[n].closest("label").firstChild.textContent.trim();
    if (val("discount")) line("further", `${word("discount")} ${val("discount")}`);
    if (val("claim")) line("further", f.claim.selectedOptions[0].textContent);
    fit($(".lines"), ...lines);
    $(".lines").hidden ||= !lines.length;
    const text = [f.payee.value.trim(), f.narration.value.trim()].filter(Boolean).join(" · ");
    $(".summary").textContent = text || d.text;
    $(".summary").classList.toggle("empty", !text);
    const set = [marks(), f.flag.checked ? "!" : ""].filter(Boolean).join(" ");
    room();
    fit($(".further"), icon(now === "expense" && !set ? "ellipsis" : "tag"), html("span", "", set || (now === "expense" ? MORE : TAGS)));
  };

  const FIELDS = ["date", "payee", "narration", "account", "amount", "comment", "file", "sum", "currency", "category", "from", "to", "received", "rate",
    "claim", "voucher", "discount", "discount_account", "fee", "fee_mode", "fee_account", "person"];
  const entry = () => {
    const e = { kind: kind(), flag: f.flag.checked ? "!" : "*", postings: rows(), refund, marks: marks(), funds: listed("funds"), shares: listed("shares"), topup: Boolean(f.topup?.checked && !f.topup.disabled) };
    for (const n of FIELDS) e[n] = val(n);
    return e;
  };
  const filled = () => {
    const e = entry();
    return Boolean(e.payee || e.narration || e.account || e.amount || e.comment || (simple() ? e.sum : e.postings.some((p) => p.account || p.amount)));
  };
  // what isn't saved is there again the next time, on this device; a copy of an entry isn't kept
  const keep = () => {
    if (copied) return adding.toggleAttribute("data-dirty", filled());
    if (filled()) drafted = true;
    if (filled()) localStorage.setItem(DRAFT, JSON.stringify({ ...entry(), marks: f.marks.value, events, picked: [...picked] }));
    else if (drafted) localStorage.removeItem(DRAFT);
  };
  let timer, asked = 0;
  const preview = () => {
    clearTimeout(timer);
    keep();
    timer = setTimeout(async () => {
      const mine = (asked += 1), e = entry(), is = $(".sum output");
      if (simple() && summed()) {
        load(`/sum?of=${encodeURIComponent(e.sum)}&in=${encodeURIComponent(e.currency)}`).then((r) => {
          if (mine !== asked) return;
          is.hidden = !r?.is;
          is.textContent = r?.is ? `= ${r.is}` : "";
          worth = Number(r?.is ?? NaN);
          show();
        });
      } else is.hidden = true;
      const enough = simple() ? e.sum && e.from && (e.category || e.to || e.claim)
        : e.kind === "transaction" ? e.postings.filter((p) => p.account).length > 1 : e.account && (e.amount || e.comment);
      const r = enough ? await send("/edit/add", { ...e, look: true }) : {};
      if (mine !== asked) return;
      look.hidden = !r.text && !r.error;
      // the column the numbers are written in is out of a phone's sight
      const text = small.matches ? r.text?.replace(/(\S) {2,}(?=-?\d)/g, "$1  ") : r.text;
      look.replaceChildren(text ? `${r.file}\n\n${text}` : r.error ? html("span", "bad", r.error) : "", ...(r.errors ?? []).map((x) => html("span", "bad", `\n${x}`)));
      $("#source pre").replaceChildren(...[...look.childNodes].map((n) => n.cloneNode(true)));
    }, 300);
  };
  const update = () => {
    worth = summed() ? worth : Number(f.sum.value.replaceAll(",", "") || NaN);
    show();
    more();
    preview();
  };
  // something was changed: what was said of it is over
  const change = () => { said.replaceChildren(); update(); };

  // ── saving ──

  const empty = () => {
    clear("payee", "narration", "marks", "account", "amount", "comment", "sum", "category", "to", "flag");
    extras();
    refund = events = null;
    copied = false;
    for (const n of ["category", "to", "sum"]) picked.delete(n);
    history.replaceState(null, "", location.pathname);
    box.replaceChildren();
    look.hidden = true;
    $("#source pre").replaceChildren();
    $(".sum output").hidden = true;
    adding.removeAttribute("data-dirty");
    // the draft of another entry stays
    if (drafted) localStorage.removeItem(DRAFT);
    drafted = false;
    update();
  };
  const leave = () => (history.length > 1 ? history.back() : location.assign(d.main));
  const save = once(async (force, stay) => {
    // the first thing that is missing is asked for
    if (simple()) {
      if (!val("sum")) { said.replaceChildren(); return f.sum.focus(); }
      if (kind() !== "transfer" && !val("category") && !val("claim")) { find(""); return open("all"); }
      if (!val("from")) return ask("from");
      if (kind() === "transfer" && !val("to")) return ask("to");
      if (!f.received.closest("[hidden]") && !val("received") && !val("rate") && offers.in[kind() === "transfer" ? f.to.value : f.from.value]) {
        const held = own.get(f.from.value)?.left ?? {};
        if (kind() === "transfer" || !(f.currency.value in held)) { open("ways-to-pay"); return f.received.focus(); }
      }
    }
    const r = await send("/edit/add", { ...entry(), force });
    say(said, r, d, () => save(true, stay));
    if (r.status !== 200) return;
    clearTimeout(timer);
    asked += 1;
    writing(false);
    const other = copied;
    empty();
    // a refund changes the entry it came from: its page may be gone
    if (!stay) return other ? location.assign(d.main) : leave();
    within();
    // the next one is of the same day, from the same account
    (simple() ? f.sum : kind() === "transaction" ? f.payee : f.account).focus();
  });
  // the way back is beside what was said, not over the card
  const within = () => { const u = document.querySelector("body > .undo"); if (u) said.append(u); };
  const equals = async () => {
    const r = await load(`/sum?of=${encodeURIComponent(val("sum").replace(/[-+×÷−.]+$/, ""))}&in=${encodeURIComponent(f.currency.value)}`);
    if (r?.is) f.sum.value = r.is.replace(/\.00$/, "");
    change();
  };
  adding.addEventListener("submit", (e) => {
    e.preventDefault();
    if ($(".acts .main").classList.contains("sums")) equals(); else save(false, false);
  });
  $(".again").addEventListener("click", () => save(false, true));
  $(".shut").addEventListener("click", leave);
  $(".over").addEventListener("click", () => { empty(); said.replaceChildren(); $("#ways").close(); });
  $(".source").addEventListener("click", () => open("source"));
  for (const b of $$("[data-kind]")) {
    b.addEventListener("click", () => {
      $(`[name=kind][value=${b.dataset.kind}]`).checked = true;
      $("#ways").close();
      change();
    });
  }
  adding.addEventListener("input", (e) => {
    const n = e.target.name;
    if (n === "kind") {
      if (simple()) localStorage.setItem("kind", kind());
      // a category of the other kind isn't one of this
      if (!holding(f.category.value)) { f.category.value = ""; picked.delete("category"); }
      picked.delete("currency");
      look.hidden = true;
      writing(false);
    } else if (n) picked.add(n);
    if (e.target.matches(".find, [data-float]")) return;
    change();
    if (n === "payee" || n === "narration") suggest();
  });
  adding.addEventListener("keydown", (e) => {
    // what a Chinese keyboard ends its word with isn't the end of the field
    if (e.isComposing || e.keyCode === 229) return;
    if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) { e.preventDefault(); return save(false, e.shiftKey); }
    if (e.key !== "Enter" || e.target.tagName !== "INPUT") return;
    const sheet = e.target.closest("dialog");
    if (sheet) {
      e.preventDefault();
      (sheet.querySelector(".tools .main") ?? sheet.querySelector(".cell, .line"))?.click();
    } else if (e.target === f.payee) { e.preventDefault(); f.narration.focus(); }
    else if (e.target === f.narration && small.matches) { e.preventDefault(); writing(false); }
  });

  // ── the number keys ──

  const press = (k) => {
    const was = f.sum.value, number = was.match(/[\d.]*$/)[0], sign = /[-+×÷−]$/.test(was);
    let now = was;
    if (k === "back") now = was.slice(0, -1);
    else if (k === "clear") now = "";
    else if (k === ".") now = number.includes(".") ? was : was + (number ? "." : "0.");
    else if (/\d/.test(k)) {
      if (number === "0") now = was.slice(0, -1) + k;
      else if (!/\.\d\d/.test(number) && number.replace(".", "").length < 10) now = was + k;
    } else if (was) now = (sign ? was.slice(0, -1) : was.replace(/\.$/, "")) + k;
    f.sum.value = now;
    picked.add("sum");
    change();
  };
  for (const b of $$("[data-key]")) hold(b, () => press(b.dataset.key), b.dataset.hold && (() => press(b.dataset.hold)));

  // ── payee and text ──

  const payees = [...$("#payees").options].map((o) => o.value);
  let told = [];
  const suggest = () => {
    const at = document.activeElement === f.narration ? f.narration : f.payee, q = at.value.trim().toLowerCase();
    const all = (at === f.payee ? payees : told).filter((x) => x.toLowerCase().includes(q) && x !== at.value.trim()).slice(0, 8);
    $(".suggested").replaceChildren(...all.map((x) => {
      const b = button("", async () => {
        at.value = x;
        picked.add(at.name);
        change();
        if (at === f.payee) { f.narration.focus(); await known("payee"); suggest(); } else { known("narration"); writing(false); }
      }, x);
      // the keyboard stays up
      b.addEventListener("pointerdown", (e) => e.preventDefault());
      return b;
    }));
  };
  const writing = (on) => {
    adding.classList.toggle("writing", on);
    room();
    if (on) { f.payee.focus(); suggest(); } else if (small.matches) document.activeElement?.blur();
  };
  $(".summary").addEventListener("click", () => writing(true));
  $(".ready").addEventListener("click", () => writing(false));
  for (const n of ["payee", "narration"]) f[n].addEventListener("focus", suggest);
  const lists = () => { for (const [n, id] of [["payee", "payees"], ["narration", "said"]]) small.matches ? f[n].removeAttribute("list") : f[n].setAttribute("list", id); };
  small.addEventListener("change", () => { lists(); writing(false); show(); });
  lists();
  // what the keyboard leaves of the screen
  const seen = () => {
    const v = window.visualViewport, s = document.documentElement.style;
    s.setProperty("--seen", `${v.height}px`);
    s.setProperty("--off", `${v.offsetTop}px`);
    s.setProperty("--keyboard", `${Math.max(0, innerHeight - v.height - v.offsetTop)}px`);
  };
  for (const n of ["resize", "scroll"]) window.visualViewport?.addEventListener(n, seen);
  if (window.visualViewport) seen();

  // the last transaction with the payee, or of the text, fills what wasn't chosen
  const known = async (by) => {
    const now = kind(), q = new URLSearchParams({ kind: now, payee: f.payee.value.trim() });
    if (by === "narration") q.set("narration", f.narration.value.trim());
    const last = await load(`/last?${q}`);
    if (!last || now !== kind()) return;
    if (by === "payee") {
      told = last.said;
      $("#said").replaceChildren(...told.map((x) => { const o = html("option"); o.value = x; return o; }));
    }
    if (!last.of) return;
    const of = now === "transfer" ? "to" : "category";
    if (!picked.has(of) && (by === "payee" || !f[of].value)) f[of].value = last.of;
    if (!picked.has("from")) { choose("from", last.own); picked.delete("from"); }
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

  // ── the sheets' own buttons ──

  for (const b of $$("[data-back]")) b.addEventListener("click", () => { f.date.value = back(Number(b.dataset.back)); $("#days").close(); update(); });
  $("#known").replaceChildren(...(offers.people ?? []).map((x) => { const o = html("option"); o.value = x; return o; }));
  const who = $(".who");
  who?.append(...offers.people.map((name) => {
    const b = chip(name, () => {
      const had = [...pairs("shares").children].find((r) => r.children[0].value.trim() === name);
      if (had) had.remove(); else pair("shares", name);
    });
    b.dataset.name = name;
    return b;
  }), chip("+", () => pair("shares").focus()));
  who?.lastChild.setAttribute("aria-label", d.who);
  $(".fund").addEventListener("click", () => { pair("funds").focus(); update(); });
  const float = $("#float");
  if (float) {
    const at = (n) => float.querySelector(`[data-float=${n}]`), told = float.querySelector(".said");
    const put = once(async (force) => {
      for (const n of ["payee", "sum"]) if (!at(n).value.trim()) return at(n).focus();
      const r = await send("/edit/add", { kind: "float", flag: "*", force, ...Object.fromEntries(["payee", "sum", "date", "from", "narration"].map((n) => [n, at(n).value.trim()])) });
      say(told, r, d, () => put(true));
      if (r.status !== 200) return;
      // it can be claimed against now
      keep();
      location.reload();
    });
    float.querySelector(".put").addEventListener("click", () => put(false));
  }

  // ── to begin with ──

  if (offers.own[0]) { choose("from", offers.own[0][0]); picked.delete("from"); }
  const usual = $(`[name=kind][value="${localStorage.getItem("kind")}"]`);
  if (usual && ["expense", "income", "transfer"].includes(usual.value)) usual.checked = true;
  // from an entry that is there: the same again, or its refund
  const asked_for = new URLSearchParams(location.search), like = asked_for.get("like") ?? asked_for.get("refund");
  let draft = null;
  if (!like) try { draft = JSON.parse(localStorage.getItem(DRAFT)); } catch { /* none */ }
  if (like) {
    copied = true;
    $("[name=kind][value=transaction]").checked = true;
    show();
    load(`/like?id=${encodeURIComponent(like)}${asked_for.has("refund") ? "&refund=1" : ""}`).then((v) => {
      if (!v.postings) return say(said, { status: 404, error: v.error }, {});
      f.payee.value = v.payee;
      f.narration.value = v.narration;
      f.marks.value = v.marks;
      refund = v.refund;
      box.replaceChildren();
      v.postings.forEach((p) => row(p.account, p.amount));
      update();
    });
  } else {
    if (draft) {
      drafted = true;
      const k = $(`[name=kind][value="${draft.kind}"]`);
      if (k) k.checked = true;
      for (const n of [...FIELDS, "marks"]) if (f[n] && draft[n]) f[n].value = draft[n];
      f.flag.checked = draft.flag === "!";
      if (f.topup) f.topup.checked = draft.topup;
      events = draft.events;
      for (const n of draft.picked ?? []) picked.add(n);
      for (const p of draft.postings) if (p.account || p.amount) row(p.account, p.amount);
      for (const p of draft.shares) if (pairs("shares")) pair("shares", p.name, p.amount);
      for (const p of draft.funds) pair("funds", p.account, p.amount);
      said.replaceChildren(d.draft, button("", () => { empty(); said.replaceChildren(); }, $(".over").textContent));
    }
    update();
    if (simple()) f.sum.focus();
  }
  within();
}
