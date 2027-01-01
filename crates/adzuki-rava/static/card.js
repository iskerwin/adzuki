// A new entry. The card is laid out for a phone, with its own number keys, and laid out again by card.css where there
// is room. What is chosen goes into the form's fields; the server makes the transaction of them.
"use strict";

const adding = document.querySelector(".entry-form.adding");
if (adding) {
  const host = window.frameElement?.matches("iframe.entry-window") ? window.frameElement : null;
  if (host) document.documentElement.classList.add("embedded-entry");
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
    // WebKit scrolls the statement behind a fixed iframe during showModal's
    // automatic focus. Defer focus until we can request it without scrolling.
    if (host) {
      s.inert = true;
      try { s.showModal(); } finally { s.inert = false; }
      s.focus({ preventScroll: true });
    } else s.showModal();
    // on a desk the search is where typing goes, not the × now first in the sheet
    if (!small.matches) s.querySelector(".find")?.focus({ preventScroll: true });
    return s;
  };
  for (const s of $$("dialog")) {
    s.addEventListener("click", (e) => { 
      const r = s.getBoundingClientRect(), out = e.clientX < r.left || e.clientX > r.right || e.clientY < r.top || e.clientY > r.bottom;
      // a key pressed on a button is a click without a place
      if ((e.target === s && e.detail && out) || e.target.closest(".close")) s.close();
    });
    s.addEventListener("close", () => {
      if (window.visualViewport) seen();
      update();
    });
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
    const hint = () => { n.placeholder = a.value.trim() ? box.dataset.auto : ""; };
    a.addEventListener("input", hint);
    a.spellcheck = n.spellcheck = false;
    a.value = account;
    hint();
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
    // put in order by hand, for every device
    if (offers.sorted[kind()]) return groups();
    const key = `rava-cells${base}:${offers.ledger}:${kind()}`;
    let had = [];
    try { had = JSON.parse(localStorage.getItem(key)) ?? []; } catch { /* set again below */ }
    const all = groups(), ids = all.map((g) => g.id);
    const order = [...had.filter((i) => ids.includes(i)), ...ids.filter((i) => !had.includes(i))];
    localStorage.setItem(key, JSON.stringify(order));
    return order.map((i) => all.find((g) => g.id === i));
  };
  // on a desk the amount keeps the keys: a category is picked beside it, not instead of it
  const take = (a) => { f.category.value = a; picked.add("category"); if (!small.matches) setTimeout(() => f.sum.focus({ preventScroll: true })); };
  const cell = (g, on) => {
    const b = button("cell", on, html("span", "round", icon(g.icon)), html("span", "", g.name));
    b.title = g.last;
    return b;
  };
  const inner = (g, then) => g.accounts.map((a) => {
    const b = chip(a === g.id ? g.name : called(a), () => { take(a); then?.(); }, a);
    pressed(b, a === f.category.value);
    return b;
  });
  const partsOf = (g) => {
    const s = open("one");
    s.setAttribute("aria-label", g.name);
    s.firstElementChild.replaceChildren(html("div", "chips", ...inner(g, () => s.close())));
  };
  $(".all-parts").addEventListener("click", () => partsOf(holding(f.category.value)));
  let lastCategory, tiers = 2; // of categories on a phone, as room() finds place for them
  const cells = () => {
    if (!simple() || kind() === "transfer") return;
    const all = placed(), mine = holding(f.category.value), room = small.matches ? 4 * tiers - 1 : 11, seen = all.filter((g) => !g.hidden || g === mine);
    // the last place is for the rest, when there are any
    let some = all.length > seen.length || seen.length > room + 1 ? seen.slice(0, room) : seen;
    if (mine && !some.includes(mine)) some = [...some.slice(0, -1), mine];
    const to = $(".middle > .cells");
    fit(to, ...some.map((g) => {
      const b = cell(g, () => {
        if (g !== holding(f.category.value)) take(g.last);
        else if (g.accounts.length > 1) return partsOf(g);
        update();
      });
      pressed(b, g === mine);
      return b;
    }), ...(all.length > some.length ? [button("cell", () => {
      find("");
      open("all");
    }, html("span", "round", icon("layout-grid")), html("span", "", d.all))] : []));
    const parts = mine?.accounts.length > 1 ? inner(mine) : [];
    const strip = $(".within");
    fit(strip, ...parts);
    $(".subcategories").hidden = !parts.length;
    // Reveal only the chosen chip. Scrolling its ancestors would clip the first row of icons.
    if (lastCategory !== f.category.value) {
      const selected = strip.querySelector('[aria-pressed="true"]');
      if (selected) {
        const r = selected.getBoundingClientRect(), bounds = strip.getBoundingClientRect();
        if (r.left < bounds.left) strip.scrollLeft += r.left - bounds.left;
        if (r.right > bounds.right) strip.scrollLeft += r.right - bounds.right;
      }
      lastCategory = f.category.value;
    }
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

  // ── how the categories look, and which entries are offered: kept beside the ledger ──

  const tinted = (o) => { const i = icon(o.icon); if (o.color) i.classList.add(`t-${o.color}`); return i; };
  const settle = async (at, ...changes) => {
    const told = at.querySelector(".said"), r = await send("/edit/settings", { changes });
    told.classList.toggle("bad", r.status !== 200);
    told.replaceChildren(r.status === 200 ? "" : r.error);
    if (r.status !== 200) return false;
    Object.assign(offers, r.offers);
    show();
    return true;
  };
  const arrange = $("#arrange"), rowsOf = arrange.querySelector(".sorted");
  let due = null; // an order that isn't written yet
  const sorted = () => {
    clearTimeout(due);
    due = null;
    return settle(arrange, { do: "order", group: offers.roots[kind()], order: [...rowsOf.children].map((r) => r.dataset.id) });
  };
  const later = () => { clearTimeout(due); due = setTimeout(sorted, 600); };
  const arranging = () => {
    rowsOf.replaceChildren(...placed().map((g) => {
      const grip = button("grip", null, icon("grip-vertical"));
      const b = button("line", async () => { if (due) await sorted(); styling(g.id); }, tinted(g), html("span", "", g.name), ...(g.hidden ? [icon("eye-off")] : []));
      const r = html("div", "one", b, grip);
      r.dataset.id = g.id;
      b.title = g.id;
      grip.setAttribute("aria-label", `${rowsOf.dataset.move} ${g.name}`);
      grip.addEventListener("keydown", (e) => {
        const to = e.key === "ArrowUp" ? r.previousElementSibling : e.key === "ArrowDown" ? r.nextElementSibling : null;
        if (!to) return;
        e.preventDefault();
        if (e.key === "ArrowUp") to.before(r); else to.after(r);
        grip.focus();
        later();
      });
      grip.addEventListener("pointerdown", (e) => {
        if (e.button) return;
        e.preventDefault();
        clearTimeout(due);
        grip.setPointerCapture(e.pointerId);
        r.classList.add("held");
        let moved = false;
        const move = (m) => {
          const box = arrange.getBoundingClientRect();
          if (m.clientY > box.bottom - 48) arrange.scrollTop += 8; else if (m.clientY < box.top + 48) arrange.scrollTop -= 8;
          const up = r.previousElementSibling, down = r.nextElementSibling, mid = (x) => { const c = x.getBoundingClientRect(); return c.top + c.height / 2; };
          if (up && m.clientY < mid(up)) up.before(r); else if (down && m.clientY > mid(down)) down.after(r); else return;
          moved = true;
          // moved in the page, it lets go of the pointer
          grip.setPointerCapture(e.pointerId);
        };
        const end = () => {
          r.classList.remove("held");
          grip.removeEventListener("pointermove", move);
          for (const n of ["pointerup", "pointercancel"]) grip.removeEventListener(n, end);
          if (moved || due) later();
        };
        grip.addEventListener("pointermove", move);
        for (const n of ["pointerup", "pointercancel"]) grip.addEventListener(n, end);
      });
      return r;
    }));
    arrange.querySelector(".use").hidden = !offers.sorted[kind()];
    arrange.querySelector(".plain").hidden = ![...offers.expense, ...offers.income].some((g) => g.symbol || g.title);
  };
  arrange.addEventListener("close", () => { if (due) sorted(); });
  $(".arrange").addEventListener("click", () => { arranging(); open("arrange"); });
  arrange.querySelector(".use").addEventListener("click", async () => { if (await settle(arrange, { do: "order", group: offers.roots[kind()], order: [] })) arranging(); });
  const plain = arrange.querySelector(".plain");
  plain.addEventListener("click", async () => { if (confirm(plain.dataset.sure) && await settle(arrange, { do: "plain" })) arranging(); });

  const styler = $("#look-of");
  let styled = null; // the category it is of, and what was chosen
  const styling = (id) => {
    const g = groups().find((x) => x.id === id), at = (s) => styler.querySelector(s);
    styled = { id, symbol: g.symbol ?? "", color: g.color ?? "" };
    at(".title").value = g.title ?? "";
    at(".title").placeholder = g.usual;
    at(".in-grid").checked = !g.hidden;
    at(".said").replaceChildren();
    const drawn = () => {
      const own = offers.symbols.find(([s]) => s === styled.symbol)?.[1];
      at(".round").replaceChildren(tinted({ icon: own ?? g.plain, color: styled.color }));
      at(".colors").replaceChildren(...["", ...offers.colors].map((c) => {
        const b = button(c ? `t-${c}` : "", () => { styled.color = c; drawn(); }, c ? "" : at(".colors").dataset.auto);
        b.setAttribute("aria-label", c || at(".colors").dataset.auto);
        pressed(b, c === styled.color);
        return b;
      }));
      at(".symbols").replaceChildren(...[["", g.plain], ...offers.symbols].map(([s, i]) => {
        const b = button("", () => { styled.symbol = s; drawn(); }, icon(i));
        b.title = s || at(".colors").dataset.auto;
        b.setAttribute("aria-label", b.title);
        pressed(b, s === styled.symbol);
        return b;
      }));
    };
    drawn();
    open("look-of");
  };
  styler.querySelector(".keep").addEventListener("click", async () => {
    const group = styled.id, on = styler.querySelector(".in-grid").checked;
    const g = groups().find((x) => x.id === group), changes = [];
    const title = styler.querySelector(".title").value.trim();
    // only what was changed: a picture unknown here stays
    if (title !== (g.title ?? "")) changes.push({ do: "title", group, value: title });
    if (styled.symbol !== (g.symbol ?? "")) changes.push({ do: "icon", group, value: styled.symbol });
    if (styled.color !== (g.color ?? "")) changes.push({ do: "color", group, value: styled.color });
    if (on === g.hidden) changes.push({ do: "show", group, on });
    if (changes.length && !await settle(styler, ...changes)) return;
    arranging();
    open("arrange");
  });

  const usuals = $("#usual");
  const listing = () => {
    const at = usuals.querySelector(".sorted"), w = at.dataset;
    const all = offers.often.filter((o) => o.kind === kind() && o.id);
    at.replaceChildren(...(all.length ? all.map((o) => {
      const pin = button("", async () => { if (await settle(usuals, { do: "pin", value: o.id, on: !o.pinned })) listing(); }, icon("pin"));
      const hide = button("", async () => { if (await settle(usuals, { do: "hide", value: o.id })) listing(); }, icon("eye-off"));
      for (const [b, n] of [[pin, w.pin], [hide, w.hide]]) { b.title = n; b.setAttribute("aria-label", `${n} ${o.label}`); }
      pressed(pin, o.pinned);
      const use = button("line", () => { usuals.close(); fill(o); change(); if (!f.sum.value) f.sum.focus(); },
        html("span", "", o.label, html("small", "", [o.payee === o.label ? o.narration : "", called(o.of), o.amount ? `${o.amount} ${o.currency}` : ""].filter(Boolean).join(" · "))));
      return html("div", "one", use, pin, hide);
    }) : [html("p", "", d.none)]));
    usuals.querySelector(".unhide").hidden = !offers.unseen;
  };
  $("#ways .usual").addEventListener("click", () => { listing(); open("usual"); });
  usuals.querySelector(".unhide").addEventListener("click", async () => { if (await settle(usuals, { do: "unhide" })) listing(); });

  // ── accounts ──

  const own = new Map(offers.own.map(([a, name, more]) => [a, { name, ...more }]));
  const twice = (name) => offers.own.filter((o) => o[1] === name).length > 1;
  const held = (a, by = 0, of = f.currency.value) => {
    const o = own.get(a), c = Object.keys(o?.left ?? {}).includes(f.currency.value) ? f.currency.value : offers.in[a] ?? Object.keys(o?.left ?? {})[0];
    if (!c) return "";
    const sign = o.debt ? -1 : 1, was = o.left[c] ?? "0", n = Number(was.replaceAll(",", "").replace("−", "-")), places = Math.max(2, (was.split(".")[1] ?? "").length);
    // hidden with the other amounts
    if (Number.isNaN(n)) return "";
    // a minus sign, not a hyphen, as every other figure
    const said = (x) => (x * sign || 0).toLocaleString("en-US", { minimumFractionDigits: places, maximumFractionDigits: places }).replace("-", "−");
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
      const b = button("line", () => { choose(into, a); accounts.close(); }, tinted(o), html("span", "", o.name, ...(twice(o.name) ? [html("small", "", a.split(":").slice(1, -1).join(" "))] : [])), html("span", "n", held(a)));
      b.title = a;
      pressed(b, a === f[into].value);
      return b;
    }), ...(all.length ? [] : [html("p", "", d.none)]));
  };
  const choose = (n, a) => {
    f[n].value = a;
    picked.add(n);
    // what is moved is in the currency of the account it leaves, and what is spent too unless it was said
    const c = (kind() !== "transfer" && offers.currency) || offers.in[a];
    if (n === "from" && c && (kind() === "transfer" || !picked.has("currency"))) {
      if (![...f.currency.options].some((o) => o.value === c)) f.currency.add(new Option(c));
      f.currency.value = c;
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
  let sized = 0;
  // too little room for the keys to stay below: all of it is pushed along together
  const room = () => {
    // Measuring without switching scroll containers preserves the position on resize.
    const space = adding.clientHeight - $(".top").offsetHeight - $(".desk").offsetHeight
      - parseFloat(getComputedStyle(adding).paddingTop);
    const compact = small.matches && simple();
    adding.classList.toggle("tight", compact && space >= 116 && space < 186);
    adding.classList.toggle("long", compact && space < 116);
    // Only another height of the window changes the rows, so nothing moves under the finger while an entry is written.
    if (!compact || !adding.classList.contains("simple") || sized === adding.clientHeight || adding.classList.contains("soft-keyboard")) return;
    sized = adding.clientHeight;
    const had = tiers;
    tiers = space >= 264 ? 3 : 2; // with the line of subcategories under them
    adding.classList.toggle("dense", tiers === 3 && space < 340);
    if (tiers !== had) cells();
  };
  addEventListener("resize", room);
  addEventListener("load", room); // the style sheet may come after this script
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
    if (simple()) cells();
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
    const lines = [], c = f.currency.value;
    const line = (sheet, text, wrong) => lines.push(button(wrong ? "bad" : "", () => {
      open(sheet);
      if (wrong) (f.rate.disabled ? f.received : f.rate).focus({ preventScroll: true });
    }, text));
    if (when.crossed) line("ways-to-pay", val("received") ? `= ${val("received")} ${when.crossed && in_other !== c ? in_other : ""}` : val("rate") ? `1 ${c} = ${val("rate")} ${in_other}` : d.rate, !val("received") && !val("rate"));
    if (val("fee")) line("ways-to-pay", `${d.fee} ${val("fee")}`);
    for (const x of listed("funds")) line("further", `${own.get(x.account)?.name ?? called(x.account)} ${x.amount}`);
    if (listed("shares").length) line("further", listed("shares").map((x) => x.name).join(" · "));
    const word = (n) => f[n].closest("label").firstChild.textContent.trim();
    if (val("discount")) line("further", `${word("discount")} ${val("discount")}`);
    if (val("claim")) line("further", f.claim.selectedOptions[0].textContent);
    fit($(".entry-hints"), ...lines);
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
  const sent = (on) => {
    if (!drafted) return;
    try { localStorage.setItem(DRAFT, JSON.stringify({ ...JSON.parse(localStorage.getItem(DRAFT)), sent: on })); } catch { /* not kept */ }
  };
  let timer, asked = 0;
  const preview = () => {
    clearTimeout(timer);
    keep();
    timer = setTimeout(async () => {
      const mine = (asked += 1), e = entry(), is = $(".sum output");
      if (simple() && summed()) {
        load(`/sum?of=${encodeURIComponent(e.sum)}&in=${encodeURIComponent(e.currency)}`).catch(() => null).then((r) => {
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
    $("#said").replaceChildren();
    clear("payee", "narration", "marks", "account", "amount", "comment", "sum", "category", "to", "flag");
    extras();
    refund = events = null;
    copied = false;
    for (const n of ["category", "to", "sum"]) picked.delete(n);
    if (!host) history.replaceState(null, "", location.pathname);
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
  const leave = () => host ? host.dispatchEvent(new Event("entry-close")) : (history.length > 1 ? history.back() : location.assign(d.main));
  const notifyHost = () => host?.dispatchEvent(new CustomEvent("entry-saved", {
    detail: { version, pending: document.querySelector(".pending b")?.textContent },
  }));
  const writeEntry = async data => {
    if (host) host.dispatchEvent(new Event("entry-writing"));
    try { return await send("/edit/add", data); }
    finally { if (host) host.dispatchEvent(new Event("entry-written")); }
  };
  const save = once(async (force, stay) => {
    // the first thing that is missing is asked for, and said beside the amount
    const missing = (text, field) => {
      said.classList.add("bad");
      said.replaceChildren(text);
      field?.setAttribute("aria-invalid", "true");
      field?.setAttribute("aria-describedby", "add-said");
    };
    said.id ||= "add-said";
    f.sum.removeAttribute("aria-invalid");
    if (simple()) {
      const sum = val("sum");
      if (/^[-−]/.test(sum)) { missing(d.negative, f.sum); return f.sum.focus(); }
      if (!sum || !/[1-9]/.test(sum)) { missing(d.needsAmount, f.sum); return f.sum.focus(); }
      if (kind() !== "transfer" && !val("category") && !val("claim")) { missing(d.needsCategory); find(""); return open("all"); }
      if (!val("from")) return ask("from");
      if (kind() === "transfer" && !val("to")) return ask("to");
      if (!f.received.closest("[hidden]") && !val("received") && !val("rate") && offers.in[kind() === "transfer" ? f.to.value : f.from.value]) {
        const held = own.get(f.from.value)?.left ?? {};
        if (kind() === "transfer" || !(f.currency.value in held)) { open("ways-to-pay"); return f.received.focus(); }
      }
    }
    said.classList.remove("bad");
    // the page may be left before the answer comes: the draft then says that it was sent, and may be in the ledger
    sent(true);
    const r = await writeEntry({ ...entry(), force });
    if (r.status >= 400) sent(false);
    say(said, r, d, () => save(true, stay));
    if (r.status !== 200) return;
    // the page it goes back to says so too, beside the way to undo it
    try { sessionStorage.setItem("rava-saved", d.saved); } catch { /* said here only */ }
    clearTimeout(timer);
    asked += 1;
    const other = copied;
    empty();
    notifyHost();
    // a refund changes the entry it came from: its page may be gone
    if (!stay) return other ? location.assign(d.main) : leave();
    if (!host) within();
    // the next one is of the same day, from the same account
    (simple() ? f.sum : kind() === "transaction" ? f.payee : f.account).focus();
  });
  // the way back is beside what was said, not over the card
  const within = () => { const u = document.querySelector(".bar > .undo"); if (u) said.append(u); };
  // a sum is saved as it comes to: Save is Save, whatever is typed, and the sum is shown under the amount
  adding.addEventListener("submit", (e) => {
    e.preventDefault();
    save(false, false);
  });
  $(".again").addEventListener("click", () => save(false, true));
  $(".shut").addEventListener("click", leave);
  // starting over is from nothing: the usual account too, and the page keeps the time it was opened for
  $(".over").addEventListener("click", () => {
    const time = new URLSearchParams(location.search).get("time");
    empty();
    if (offers.own[0]) { choose("from", offers.funding ?? offers.own[0][0]); picked.delete("from"); }
    if (!host && time) history.replaceState(null, "", `${location.pathname}?${new URLSearchParams({ time })}`);
    said.replaceChildren();
    $("#ways").close();
    update();
  });
  // Esc leaves the card as its × does, once no sheet is open over it
  document.addEventListener("keydown", (e) => {
    if (e.key === "Escape" && !e.defaultPrevented && !$$("dialog[open]").length && !e.target.closest?.("dialog")) leave();
  });
  // every sheet says what it is and has its own way out
  for (const s of $$("dialog.sheet[aria-label]")) {
    if (s.querySelector(".sheet-head")) continue;
    const x = button("close", () => {}, "×");
    x.setAttribute("aria-label", d.close);
    s.prepend(html("div", "sheet-head", html("h2", "", s.getAttribute("aria-label")), x));
  }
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
      if (simple() && f.from.value) { const by = picked.has("from"); choose("from", f.from.value); if (!by) picked.delete("from"); }
      look.hidden = true;
    } else if (n) picked.add(n);
    if (e.target.matches(".find, [data-float]")) return;
    change();
    if (n === "payee") $("#said").replaceChildren();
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
    else if (e.target === f.narration && small.matches) { e.preventDefault(); f.narration.blur(); }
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
      else {
        // as many places as the currency has, and no more digits than a number keeps exactly
        const places = Number(f.currency.selectedOptions[0]?.dataset.places ?? 2);
        const after = number.split(".")[1];
        if ((after === undefined || after.length < places) && number.replace(".", "").length < 15) now = was + k;
      }
    } else if (was) now = (sign ? was.slice(0, -1) : was.replace(/\.$/, "")) + k;
    f.sum.value = now;
    picked.add("sum");
    change();
  };
  for (const b of $$("[data-key]")) hold(b, () => press(b.dataset.key), b.dataset.hold && (() => press(b.dataset.hold)));

  small.addEventListener("change", show);
  // what the keyboard leaves of the screen
  const seen = () => {
    const v = window.visualViewport, s = document.documentElement.style;
    // Safari also reports offsets during rubber-banding. Only follow the visible viewport.
    const gap = Math.max(0, innerHeight - v.height);
    const top = Math.max(0, Math.min(gap, v.offsetTop));
    s.setProperty("--keyboard", `${gap - top}px`);
    // Only the open sheet should resize when its keyboard appears.
    s.setProperty("--sheet-height", v.height + "px");
    if ($("dialog[open]")) return;
    adding.classList.toggle("soft-keyboard", gap > 120 && v.scale === 1);
    // in its window on a page the card stays put: a finger's scroll there must not move it the other way
    s.setProperty("--off", host ? "0px" : top + "px");
    if (s.getPropertyValue("--seen") !== `${v.height}px`) {
      s.setProperty("--seen", `${v.height}px`);
      room();
    }
  };
  for (const n of ["resize", "scroll"]) window.visualViewport?.addEventListener(n, seen);
  if (window.visualViewport) seen();

  // the last transaction with the payee, or of the text, fills what wasn't chosen
  const known = async (by) => {
    const now = kind(), q = new URLSearchParams({ kind: now, payee: f.payee.value.trim() });
    if (by === "narration") q.set("narration", f.narration.value.trim());
    const last = await load(`/last?${q}`).catch(() => null);
    if (!last || now !== kind() || q.get("payee") !== f.payee.value.trim() ||
        (by === "narration" && q.get("narration") !== f.narration.value.trim())) return;
    if (by === "payee") {
      $("#said").replaceChildren(...last.said.map((x) => { const o = html("option"); o.value = x; return o; }));
    }
    if (!last.of) return;
    const of = now === "transfer" ? "to" : "category";
    if (!picked.has(of) && (by === "payee" || !f[of].value)) f[of].value = last.of;
    const had = f.from.value;
    if (!picked.has("from")) { choose("from", last.own); picked.delete("from"); }
    show();
    // an account changed by the payee, not by a tap, is shown to have changed
    if (f.from.value !== had) for (const b of $$('[data-pick="from"]')) { b.classList.remove("changed"); void b.offsetWidth; b.classList.add("changed"); }
    preview();
  };
  f.narration.addEventListener("change", () => { if (simple() && f.narration.value.trim()) known("narration"); });
  f.payee.addEventListener("change", async () => {
    if (!f.payee.value.trim()) return;
    if (simple()) return known("payee");
    if (rows().some((p) => p.account || p.amount)) return;
    const last = await load(`/last?payee=${encodeURIComponent(f.payee.value)}`).catch(() => null);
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
      const r = await writeEntry({ kind: "float", flag: "*", force, ...Object.fromEntries(["payee", "sum", "date", "from", "narration"].map((n) => [n, at(n).value.trim()])) });
      say(told, r, d, () => put(true));
      if (r.status !== 200) return;
      notifyHost();
      // it can be claimed against now
      keep();
      location.reload();
    });
    float.querySelector(".keep").addEventListener("click", () => put(false));
  }

  // ── to begin with ──

  const usual = $(`[name=kind][value="${localStorage.getItem("kind")}"]`);
  if (usual && ["expense", "income", "transfer"].includes(usual.value)) usual.checked = true;
  if (offers.own[0]) { choose("from", offers.funding ?? offers.own[0][0]); picked.delete("from"); }
  // from an entry that is there: the same again, or its refund
  const asked_for = new URLSearchParams(location.search), like = asked_for.get("like") ?? asked_for.get("refund");
  let draft = null;
  if (!like) try { draft = JSON.parse(localStorage.getItem(DRAFT)); } catch { /* none */ }
  if (like) {
    copied = true;
    $("[name=kind][value=transaction]").checked = true;
    show();
    load(`/like?id=${encodeURIComponent(like)}${asked_for.has("refund") ? "&refund=1" : ""}`).catch(failed).then((v) => {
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
    const restore = () => {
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
    };
    if (draft?.sent) {
      const zh = document.documentElement.lang.startsWith("zh");
      said.replaceChildren(zh ? "上次离开时这笔正在保存，可能已经记上" : "You left while this was being saved: it may be in the ledger",
        button("", () => { localStorage.removeItem(DRAFT); said.replaceChildren(); }, zh ? "不用了" : "Discard"),
        button("", () => { restore(); update(); }, zh ? "恢复草稿" : "Restore"));
    } else if (draft) restore();
    update();
    if (simple()) f.sum.focus();
  }
  within();
}
