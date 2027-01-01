// This script runs in the head. Keep the no-script layout usable if this file
// fails to load, and release it even if a deferred script stalls or throws.
(() => {
  const root = document.documentElement;
  const reveal = () => root.removeAttribute("data-starting");
  const fallback = setTimeout(reveal, 5000);
  document.addEventListener("DOMContentLoaded", () => {
    clearTimeout(fallback);
    try {
      if (typeof html === "function" && typeof svg === "function") enhance(root);
    } finally {
      reveal();
    }
  }, { once: true });
  root.setAttribute("data-starting", "");
  try {
    root.dataset.theme = localStorage.getItem("rava-theme") || "";
    root.classList.toggle("compact", localStorage.getItem("rava-compact") === "true");
  } catch {
    // Storage can be unavailable in a restricted browser.
  }
})();

// Form fields remain the source of truth, including on dynamically added rows.
// A separate same-origin form keeps its own dialogs, keyboard handling and draft.
function floatingEntry(add, word, button, icon) {
  const key = "rava-entry-position";
  const root = document.documentElement;
  const phone = matchMedia("(max-width: 44.99rem)");
  let position, drag, opener, frame;
  try { position = JSON.parse(localStorage.getItem(key)); } catch { /* use the default corner */ }
  const title = add.textContent.trim();
  const grip = html("div", "entry-grip", icon("M8 5h.1M15 5h.1M8 12h.1M15 12h.1M8 19h.1M15 19h.1"), title);
  const minimize = button(word("收起", "Minimize"), () => fold(true), icon("M5 16h14"));
  const restore = button(word("继续记账", "Resume"), () => fold(false), icon("M5 5h14v14H5Z"));
  const close = button(word("关闭", "Close"), dismiss, icon("M6 6l12 12M6 18 18 6"));
  const bar = html("div", "entry-handle", grip, minimize, restore, close);
  const win = html("section", "entry-window-box", bar);
  win.setAttribute("aria-label", title);
  grip.tabIndex = 0;
  grip.title = word("拖动或用方向键移动，双击复位", "Drag or use arrow keys to move. Double-click to reset.");
  function place() {
    if (!win.isConnected) return;
    const w = document.documentElement.clientWidth, h = innerHeight;
    const left = position?.x ?? (document.querySelector(".account-peek:not(.at-start)") ? 16 : w - win.offsetWidth - 16);
    const top = position?.y ?? (h - win.offsetHeight) / 2;
    win.style.left = phone.matches ? "" : Math.max(0, Math.min(left, w - win.offsetWidth)) + "px";
    win.style.top = phone.matches ? "" : Math.max(0, Math.min(top, h - win.offsetHeight)) + "px";
  }
  function remember() {
    try { localStorage.setItem(key, JSON.stringify(position)); } catch { /* session only */ }
  }
  function fold(on) {
    win.classList.toggle("rolled", on);
    minimize.hidden = on;
    restore.hidden = !on;
    place();
    (on ? restore : minimize).focus({ preventScroll: true });
  }
  function dismiss() {
    win.remove();
    frame?.remove();
    frame = null;
    opener?.focus({ preventScroll: true });
  }
  grip.addEventListener("pointerdown", e => {
    if (e.button || !e.isPrimary) return;
    grip.setPointerCapture(e.pointerId);
    drag = [e.clientX, e.clientY, win.offsetLeft, win.offsetTop];
  });
  grip.addEventListener("pointermove", e => {
    if (!drag || !e.isPrimary || phone.matches) return;
    position = { x: drag[2] + e.clientX - drag[0], y: drag[3] + e.clientY - drag[1] };
    place();
  });
  // on a phone the card stays where it is: no swipe folds or moves it, its buttons do
  grip.addEventListener("lostpointercapture", () => { drag = null; remember(); });
  grip.addEventListener("dblclick", () => { position = null; place(); remember(); });
  grip.addEventListener("keydown", e => {
    const delta = { ArrowLeft: [-20, 0], ArrowRight: [20, 0], ArrowUp: [0, -20], ArrowDown: [0, 20] }[e.key];
    if (!delta || phone.matches) return;
    e.preventDefault();
    position = { x: win.offsetLeft + delta[0], y: win.offsetTop + delta[1] };
    place();
    remember();
  });
  new MutationObserver(() => {
    const themed = frame?.contentDocument?.documentElement;
    if (themed) themed.dataset.theme = root.dataset.theme;
  }).observe(root, { attributes: true, attributeFilter: ["data-theme"] });
  window.addEventListener("resize", place);
  document.addEventListener("peek-change", place);
  document.addEventListener("click", e => {
    const a = e.target.closest("a.add");
    if (!a || a.href !== add.href || e.defaultPrevented || e.metaKey || e.ctrlKey || e.shiftKey || e.altKey || e.button) return;
    e.preventDefault();
    opener = a;
    if (!frame) {
      frame = html("iframe", "entry-window");
      frame.title = title;
      const url = new URL(add.href);
      url.searchParams.set("panel", "1");
      frame.src = url.href;
      frame.addEventListener("entry-writing", () => { close.disabled = true; });
      frame.addEventListener("entry-written", () => { close.disabled = false; });
      frame.addEventListener("entry-close", dismiss);
      frame.addEventListener("entry-saved", ({ detail }) => {
        version = detail.version;
        offer(version);
        const pending = document.querySelector(".pending");
        if (pending && detail.pending != null) {
          pending.hidden = detail.pending === "0";
          pending.querySelector("b").textContent = detail.pending;
        }
        document.dispatchEvent(new Event("ledger-saved"));
        if (!document.querySelector(".entry-refresh")) {
          const reload = button(word("刷新数据", "Refresh data"), () => location.reload(), word("已保存 · 刷新数据", "Saved · Refresh"));
          reload.className = "entry-refresh";
          document.querySelector(".bar").after(reload);
        }
      });
      frame.addEventListener("load", () => {
        if (!frame) return;
        if (!frame.contentDocument?.querySelector(".entry-form.adding")) {
          dismiss();
          location.assign(add.href);
        } else frame.contentDocument.documentElement.dataset.theme = document.documentElement.dataset.theme;
      });
      win.append(frame);
      document.body.append(win);
    }
    fold(false);
  });
}

function accountPeek(grid, word, button, icon) {
  const panel = html("aside", "account-peek");
  const body = html("div", "peek-content");
  const full = html("a", "", word("完整账户 ↗", "Full account ↗"));
  let active, request;
  const close = button(word("关闭", "Close"), () => {
    request?.abort();
    panel.remove();
    active?.removeAttribute("aria-expanded");
    active?.focus({ preventScroll: true });
    active = null;
    document.dispatchEvent(new Event("peek-change"));
  }, icon("M6 6l12 12M6 18 18 6"));
  panel.setAttribute("aria-label", word("账户详情", "Account details"));
  panel.append(html("div", "peek-bar", full, close), body);
  function amounts(item) {
    const values = [...item.querySelectorAll(".n")];
    if (!values.length) return item.textContent.trim();
    return values.map(a => a.textContent.trim() + (a.querySelector("i") || !a.dataset.currency ? "" : " " + a.dataset.currency)).join(" · ");
  }
  // The list stays as it is, and the panel takes the place of one of its columns: the last, or the one before it for
  // an account of the last. Card faces have one wide column, and the panel an end of it.
  const groups = grid.querySelector(".groups"), wide = window.matchMedia("(min-width: 60rem)");
  function side() {
    if (!active || !panel.isConnected) return;
    for (const at of ["left", "width", "top"]) panel.style[at] = "";
    panel.style.right = "";
    panel.classList.remove("at-start");
    if (!wide.matches) return;
    const all = groups.getBoundingClientRect(), row = active.getBoundingClientRect();
    const gap = parseFloat(getComputedStyle(groups).columnGap) || 0;
    const one = active.closest(".group").getBoundingClientRect().width;
    const count = Math.round((all.width + gap) / (one + gap));
    const width = count > 1 ? one : panel.offsetWidth;
    const step = count > 1 ? one + gap : all.width - width;
    const last = Math.max(1, count - 1);
    // how much of the account it would hide there
    const hides = (x) => Math.max(0, Math.min(row.right, x + width) - Math.max(row.left, x));
    const end = all.left + last * step, before = all.left + (last - 1) * step;
    const under = hides(before) < hides(end), left = under ? before : end;
    panel.classList.toggle("at-start", under);
    panel.style.left = left + "px";
    panel.style.right = "auto";
    panel.style.width = width + "px";
    // with the first groups, and under the bar once they have gone past it
    const bar = document.querySelector("main > .bar, .bar").getBoundingClientRect().bottom;
    panel.style.top = Math.max(all.top, bar + 12) + "px";
  }
  window.addEventListener("scroll", side, { passive: true });
  new ResizeObserver(side).observe(groups);
  async function show(link) {
    request?.abort();
    const current = new AbortController();
    request = current;
    active?.removeAttribute("aria-expanded");
    active = link;
    link.setAttribute("aria-expanded", "true");
    full.href = link.href;
    const name = link.dataset.card || link.title;
    const label = link.firstElementChild.cloneNode(true);
    label.querySelector("small")?.remove();
    const title = html("h2", "", label.textContent.trim());
    const status = html("p", "", word("读取中…", "Loading…"));
    status.setAttribute("role", "status");
    body.replaceChildren(title, html("small", "", name), status);
    if (!panel.isConnected) {
      document.body.append(panel);
    }
    side();
    document.dispatchEvent(new Event("peek-change"));
    panel.scrollTop = 0;
    try {
      const response = await fetch(link.href, { signal: current.signal });
      if (!response.ok) throw Error();
      const doc = new DOMParser().parseFromString(await response.text(), "text/html");
      if (current.signal.aborted) return;
      if (!doc.querySelector("#entries") || doc.body.hasAttribute("data-veiled") !== document.body.hasAttribute("data-veiled")) throw Error();
      status.remove();
      const metrics = html("div", "peek-metrics");
      for (const item of doc.querySelectorAll(".stats [data-stat], .bill dl > div")) {
        const value = [...item.querySelectorAll(":scope > b, :scope > dd")].map(amounts).join(" · ");
        if (value) metrics.append(html("div", "", html("small", "", item.firstElementChild.textContent), html("b", "", value)));
      }
      body.append(metrics, html("h3", "", word("最近交易", "Recent transactions")));
      const rows = [...doc.querySelectorAll(".journal tbody[data-kind=transaction][data-id]")].slice(0, 10);
      if (!rows.length) body.append(html("p", "", word("暂无交易", "No transactions")));
      for (const row of rows) {
        const heading = [...row.querySelectorAll(".what .payee, .what .text")].map(a => a.textContent.trim()).join(" · ");
        const amount = amounts(row.querySelector(".change"));
        const summary = html("summary", "", html("span", "", heading || "—", html("small", "", row.querySelector(".date").textContent)), html("b", "", amount));
        const detail = html("details", "", summary);
        for (const posting of row.querySelectorAll(".inside li:has(> .posting)")) {
          detail.append(html("div", "", html("span", "", posting.querySelector(".posting").textContent), html("b", "", posting.querySelector(".units").textContent)));
        }
        const tags = [...row.querySelectorAll(".what .mark")].map(a => a.textContent).join(" ");
        if (tags) detail.append(html("small", "", tags));
        body.append(detail);
      }
    } catch {
      if (!current.signal.aborted) status.textContent = word("暂时无法预览，请打开完整账户", "Preview unavailable. Open the full account.");
    }
  }
  grid.addEventListener("click", e => {
    const link = e.target.closest("a.one[href]");
    if (!link || link.origin !== location.origin || e.defaultPrevented || e.metaKey || e.ctrlKey || e.shiftKey || e.altKey || e.button) return;
    e.preventDefault();
    if (active === link) close.click();
    else show(link);
  });
  document.addEventListener("ledger-saved", () => { if (active) show(active); });
  document.addEventListener("keydown", e => {
    if (active && e.key === "Escape" && !e.defaultPrevented && !document.querySelector("dialog[open]") && !(CSS.supports("selector(:popover-open)") && document.querySelector(":popover-open"))) close.click();
  });
}

// The days before and after a month (YYYY-MM) that make six weeks of it from a Monday. Every calendar has them, only to be
// seen, so that turning the months moves nothing.
function aroundMonth(month) {
  const day = 864e5, begin = Date.parse(month + "-01"), monday = begin - (new Date(begin).getUTCDay() + 6) % 7 * day;
  const before = [], after = [];
  for (let i = 0; i < 42; i++) {
    const date = new Date(monday + i * day);
    if (date.getTime() >= begin && date.getUTCMonth() === new Date(begin).getUTCMonth()) continue;
    const other = html("span", "other", String(date.getUTCDate()));
    other.setAttribute("aria-hidden", "true");
    (date.getTime() < begin ? before : after).push(other);
  }
  return [before, after];
}

// Switch between the original forms without discarding selections or payment drafts.
function claimStages(claims, word, button) {
  const stages = html("div", "whole claim-stages");
  const sections = [...claims.querySelectorAll(":scope > [data-stage]")];
  const waiting = claims.querySelector(".waiting");
  const message = waiting.querySelector(".said");
  if (message.childNodes.length) {
    const notice = html("div", "whole said");
    notice.append(...message.childNodes);
    claims.prepend(notice);
  }
  function show(section) {
    sections.forEach((s,i) => {
      stages.children[i].setAttribute("aria-pressed", String(s === section));
      s.classList.toggle("claim-inactive", s !== section);
    });
  }
  for (const section of sections) {
    const title = section.querySelector("h2, summary");
    const batches = [...section.querySelectorAll("tbody[data-batch]")];
    const n = batches.length || section.querySelectorAll("[name=advance]").length;
    const label = title.textContent.trim().replace(/\s+\d+$/, "");
    const pick = button(label, () => {
      show(section);
      history.replaceState(history.state, "", "#" + section.dataset.stage);
    }, html("span", "", label), html("strong", "", String(n)));
    pick.setAttribute("aria-label", label + " " + n);
    stages.append(pick);
    if (!batches.length) continue;
    const details = section.querySelector("details");
    if (details) details.open = true;
    const find = html("input");
    find.type = "search";
    find.placeholder = word("搜索报销单、日期或付款方", "Search claim, date or payer");
    find.setAttribute("aria-label", find.placeholder);
    const count = html("small");
    count.setAttribute("role", "status");
    const empty = html("p", "nothing", word("没有匹配的报销单", "No matching claims"));
    const terms = batches.map(b => [...b.rows[0].cells].slice(0,3).map(c => c.textContent).join(" ").toLowerCase());
    const filter = () => {
      const q = find.value.trim().toLowerCase();
      let visible = 0;
      batches.forEach((b,i) => {
        const matches = terms[i].includes(q);
        b.classList.toggle("claim-filtered", !matches);
        if (matches) visible++;
      });
      count.textContent = visible + " / " + batches.length;
      empty.hidden = visible > 0;
    };
    find.addEventListener("input", filter);
    filter();
    section.querySelector(".scroll").before(html("div", "claim-search", find, count), empty);
  }
  waiting.before(stages);
  show(sections.find(s => "#" + s.dataset.stage === location.hash) || waiting);
  const boxes = [...waiting.querySelectorAll("[name=advance]")];
  if (!boxes.length) return;
  const table = waiting.querySelector("table");
  for (const i of [3,4]) {
    if (boxes.every(b => !b.closest("tr").cells[i].textContent.trim())) {
      for (const row of table.rows) row.cells[i].classList.add("claim-blank");
    }
  }
  const actions = waiting.querySelector(".tools");
  const link = waiting.elements.link;
  const count = html("strong");
  const clear = button(word("清空选择", "Clear selection"), () => {
    for (const b of boxes) b.checked = false;
    waiting.dispatchEvent(new Event("change", { bubbles: true }));
  }, word("清空", "Clear"));
  const review = html("label", "claim-link", html("span", "", link.getAttribute("aria-label")), link);
  const submit = actions.querySelector("button.main");
  const sum = actions.querySelector("output");
  const head = html("div", "claim-count", count, clear);
  actions.replaceChildren(head, sum, actions.querySelector(".claim-warning"), review, submit, message);
  waiting.classList.add("claim-picking");
  const all = waiting.querySelector("[data-all]");
  const only = button(word("只看已选", "Selected only"), () => {
    only.setAttribute("aria-pressed", String(only.getAttribute("aria-pressed") !== "true"));
    update();
  }, word("只看已选", "Selected only"));
  only.setAttribute("aria-pressed", "false");
  waiting.querySelector("h2").append(only);
  function update() {
    const n = boxes.filter(b => b.checked).length;
    count.textContent = word("已选 ", "Selected ") + n + " / " + boxes.length;
    clear.disabled = only.disabled = n === 0;
    if (!n) only.setAttribute("aria-pressed", "false");
    const selected = only.getAttribute("aria-pressed") === "true";
    all.disabled = selected || boxes.every(b => b.disabled);
    for (const b of boxes) b.closest("tr").classList.toggle("claim-filtered", selected && !b.checked);
    waiting.classList.toggle("has-selection", n > 0);
    waiting.toggleAttribute("data-dirty", n > 0 || link.value !== link.defaultValue);
  }
  waiting.addEventListener("change", update);
  link.addEventListener("input", update);
  update();
}

// The server's grouped tables also serve as the printable, sortable view.
function eventTimeline(source, word, button, icon) {
  const today = document.documentElement.dataset.today;
  const groups = [...source.querySelectorAll("[data-event]")];
  const events = groups.flatMap((group, index) =>
    [...group.querySelectorAll("tbody tr")].map(row => ({
      index, day: row.dataset.name, kind: group.dataset.event, text: row.cells[1].textContent,
    })));
  const editor = html("a", "", word("打开编辑器", "Open editor"), " ↗");
  editor.href = document.body.dataset.base + "/editor/";
  const day = html("input"), kind = html("input"), text = html("input");
  day.type = "date";
  day.value = today;
  day.required = true;
  kind.placeholder = word("如 地点", "e.g. location");
  text.placeholder = word("如 搬到上海", "e.g. Moved to Shanghai");
  const output = html("code");
  const label = word("复制事件", "Copy event");
  const copy = button(label, async () => {
    const value = output.textContent;
    try {
      await navigator.clipboard.writeText(value);
      if (output.textContent !== value) return;
      fields.removeAttribute("data-dirty");
      copy.textContent = word("已复制", "Copied");
    } catch {
      if (output.textContent !== value) return;
      said.before(output);
      const range = document.createRange();
      range.selectNodeContents(output);
      getSelection().removeAllRanges();
      getSelection().addRange(range);
      copy.textContent = word("请手动复制", "Copy manually");
    }
  }, label);
  const said = html("div", "said");
  said.setAttribute("role", "status");
  const save = button(word("保存", "Save"), async () => {
    save.disabled = true;
    const r = await send("/edit/add", { kind: "event", date: day.value, type: kind.value.trim(), comment: text.value.trim() });
    if (r.status === 200) {
      fields.removeAttribute("data-dirty");
      return location.reload();
    }
    said.textContent = r.error ?? word("没有保存", "Not saved");
    save.disabled = false;
  }, word("保存", "Save"));
  save.className = "main";
  function update() {
    const parts = [kind.value.trim(), text.value.trim()];
    fields.toggleAttribute("data-dirty", day.value !== today || parts.some(Boolean));
    copy.disabled = !day.value || !day.validity.valid || parts.includes("");
    save.disabled = copy.disabled;
    copy.textContent = label;
    output.textContent = copy.disabled ? "" : day.value + " event " + parts.map(s => JSON.stringify(s)).join(" ");
  }
  const fields = html("div", "event-fields",
    html("label", "", word("日期", "Date"), day),
    html("label", "", word("类型", "Type"), kind),
    html("label", "", word("内容", "Description"), text));
  // Updating the copy button on blur cancels the first click in WebKit.
  fields.addEventListener("input", update);
  update();
  const draft = html("div", "event-draft", fields, said, html("div", "event-actions", save, copy));
  const box = html("details", "card whole event-compose", html("summary", "",
    word("记录事件", "Record an event")), draft);
  const page = html("div", "grid event-page");
  if (!events.length) {
    page.classList.add("event-first");
    box.open = true;
    box.querySelector("summary").prepend(icon(pageIcons.events));
    draft.before(html("p", "", source.querySelector("p").textContent));
    page.append(box);
  } else {
    const search = html("input");
    search.type = "search";
    search.placeholder = word("搜索类型或内容", "Search type or description");
    search.setAttribute("aria-label", search.placeholder);
    const list = html("div", "event-stream");
    const count = html("small");
    count.setAttribute("role", "status");
    const menu = html("div", "event-kinds");
    let active = -1;
    function render() {
      const query = search.value.trim().toLowerCase();
      const matches = events.filter(e => (active < 0 || e.index === active)
        && [e.kind, e.text, e.day].some(value => value.toLowerCase().includes(query)));
      count.textContent = matches.length + " / " + events.length;
      list.replaceChildren();
      for (const [i, b] of [...menu.children].entries()) b.setAttribute("aria-pressed", String(i - 1 === active));
      if (!matches.length) list.append(html("p", "nothing", word("没有匹配的事件", "No matching events")));
      for (const future of [true, false]) {
        const rows = matches.filter(e => (e.day >= today) === future)
          .sort((a,b) => future ? a.day.localeCompare(b.day) : b.day.localeCompare(a.day));
        if (!rows.length) continue;
        let year;
        for (const e of rows) {
          if (year !== e.day.slice(0,4)) {
            year = e.day.slice(0,4);
            list.append(html("h3", "", future ? word("即将发生", "Upcoming") + " · " + year : year));
          }
          const time = html("time", "", e.day === today ? word("今天", "Today") : e.day.slice(5));
          time.dateTime = e.day;
          const item = html("div", "event-row", time, html("div", "",
            html("small", "", e.kind), html("strong", "", e.text)));
          item.style.setProperty("--tone", "var(--c" + (e.index % 6 + 1) + ")");
          list.append(item);
        }
      }
    }
    function category(name, n, index) {
      const pick = button(name, () => {
        active = index;
        render();
      }, html("span", "", name), html("small", "", String(n)));
      if (index >= 0) pick.style.setProperty("--tone", "var(--c" + (index % 6 + 1) + ")");
      menu.append(pick);
    }
    category(word("全部", "All"), events.length, -1);
    groups.forEach((g,i) => category(g.dataset.event, g.querySelectorAll("tbody tr").length, i));
    search.addEventListener("input", render);
    render();
    const stream = html("section", "card event-feed", html("div", "event-search", icon("M20 20l-5-5M17 10a7 7 0 1 1-14 0 7 7 0 1 1 14 0"), search, count), list);
    const tables = word("分类表", "Tables");
    const toggle = button(tables, () => {
      const grouped = !source.classList.toggle("event-fallback");
      index.hidden = stream.hidden = grouped;
      toggle.textContent = grouped ? word("时间线", "Timeline") : tables;
      toggle.setAttribute("aria-label", toggle.textContent);
      toggle.title = toggle.textContent;
    }, tables);
    const index = html("div", "card event-index", html("h2", "", word("事件类型", "Event types")), menu);
    page.append(html("div", "event-top", box, toggle), index, stream);
  }
  source.before(page);
  source.classList.add("event-fallback");
}

// Keep the original rows (including their write handlers) as the inspector.
function documentDesk(table, word, button, icon) {
  const rows = [...table.tBodies[0].rows];
  if (!rows.length || !window.HTMLDialogElement?.prototype.showModal) return;
  const scroll = table.closest(".scroll");
  const accounts = new Map(), names = new Map();
  const files = rows.map(row => {
    const [when, file, account, marks, entries] = row.cells;
    const link = file.querySelector("a"), name = link.textContent, date = when.textContent;
    const path = account.dataset.path, called = account.textContent.trim();
    names.set(path, called);
    const state = entries.hasAttribute("data-linked") ? 1 : entries.children.length ? 2 : 0;
    const extension = name.match(/\.([a-z0-9]{1,6})$/i)?.[1].toUpperCase() || "FILE";
    entries.dataset.label = state === 1 ? word("关联交易", "Linked transactions") : word("可能匹配", "Possible matches");
    const item = { row, date, link, name, path, state };
    accounts.set(path, (accounts.get(path) || 0) + 1);
    item.text = [name, path, called, date, marks.firstChild?.nodeValue, entries.textContent, file.querySelector("small")?.textContent].join(" ").toLowerCase();
    const title = name.startsWith(date) ? name.slice(10).replace(/^[-_ ]+/, "") || name : name;
    const badge = html("span", "paper-type", extension);
    const caption = html("small", "", date.slice(5), " · ", called);
    if (state) caption.append(" · ", state === 1 ? word("已关联", "Linked") : word("有匹配", "Matches"));
    item.pick = button(date + " " + name + " " + path, () => open(item), badge,
      html("span", "", html("strong", "", title), caption), icon("m9 6 6 6-6 6"));
    return item;
  });

  const search = html("input"), account = html("select"), status = html("select");
  search.type = "search";
  const words = document.querySelector("main form.find");
  search.placeholder = words ? word("文件名、账户或标签，回车搜全文", "File, account or tag; Enter searches the text") : word("查找文件名、账户或标签", "Find a file, account or tag");
  search.setAttribute("aria-label", search.placeholder);
  account.setAttribute("aria-label", word("账户", "Account"));
  account.add(new Option(word("全部账户", "All accounts"), ""));
  for (const path of accounts.keys()) if (path) account.add(new Option(names.get(path), path));
  status.setAttribute("aria-label", word("关联状态", "Link status"));
  status.add(new Option(word("全部状态", "All statuses"), ""));
  const labels = [word("未关联", "Unlinked"), word("已关联", "Linked"), word("有匹配", "Matches")];
  labels.forEach((label, i) => {
    if (files.some(f => f.state === i)) status.add(new Option(label, String(i)));
  });
  status.hidden = status.length <= 2;
  const count = html("small");
  count.setAttribute("role", "status");
  const list = html("div", "paper-list");
  const filters = html("div", "paper-filters", search, account, status);
  const index = html("div", "paper-index", filters, list);
  const summary = html("section", "paper-summary", html("h2", "", word("按账户查看", "By account")));
  const largest = Math.max(...accounts.values());
  for (const [path, n] of [...accounts].sort((a,b) => b[1] - a[1])) {
    const meter = html("progress");
    meter.max = largest;
    meter.value = n;
    summary.append(button(path, () => {
      account.value = path;
      search.value = status.value = "";
      filter();
      list.querySelector("button")?.focus();
    }, html("span", "", names.get(path)), html("b", "", String(n)), meter));
  }
  const viewer = html("div", "paper-view");
  const counter = html("span");
  const prev = button(word("上一份", "Previous file"), () => step(-1), icon("m15 6-6 6 6 6"));
  const next = button(word("下一份", "Next file"), () => step(1), icon("m9 6 6 6-6 6"));
  const original = html("a", "paper-original", word("打开原件 ↗", "Open original ↗"));
  original.target = "_blank";
  original.rel = "noopener";
  const close = button(word("关闭", "Close"), clear, icon("M6 6l12 12M6 18 18 6"));
  const bar = html("div", "paper-nav", prev, counter, next, original, close);
  const panel = html("section", "paper-panel", bar, viewer);
  const desk = html("div", "paper-desk", index, summary, panel);
  const sheet = html("dialog", "paper-sheet");
  scroll.before(desk, sheet);
  panel.append(scroll);
  sheet.addEventListener("cancel", e => { e.preventDefault(); clear(); });
  const small = matchMedia("(max-width: 59.99rem)");
  small.addEventListener("change", clear);
  let current, matches;
  function clear() {
    if (sheet.open) sheet.close();
    if (panel.contains(document.activeElement)) current?.pick.focus({ preventScroll: true });
    if (panel.parentNode !== desk) desk.append(panel);
    panel.hidden = true;
    summary.hidden = false;
    viewer.replaceChildren();
    current?.row.classList.remove("inspected");
    current?.pick.removeAttribute("aria-current");
    current = null;
  }
  function step(delta) {
    const item = matches[matches.indexOf(current) + delta];
    if (item) open(item);
  }
  function open(item) {
    current?.row.classList.remove("inspected");
    current?.pick.removeAttribute("aria-current");
    current = item;
    const i = matches.indexOf(item);
    prev.disabled = i === 0;
    next.disabled = i === matches.length - 1;
    counter.textContent = (i + 1) + " / " + matches.length;
    // as wide for the first file as for the last, so that the button after it stays under the finger
    counter.style.minWidth = 2 * String(matches.length).length + 3 + "ch";
    original.href = item.link.href;
    item.row.classList.add("inspected");
    item.pick.setAttribute("aria-current", "true");
    summary.hidden = true;
    panel.hidden = false;
    if (small.matches) {
      sheet.setAttribute("aria-label", item.name);
      if (!sheet.open) {
        sheet.append(panel);
        sheet.showModal();
      }
    } else item.pick.scrollIntoView({ block: "nearest" });
    scroll.scrollTop = 0;
    viewer.replaceChildren();
    renderPaper(viewer, item.link);
  }
  function filter() {
    clear();
    const terms = search.value.trim().toLowerCase().split(/\s+/);
    matches = files.filter(f => (!account.value || f.path === account.value)
      && (!status.value || String(f.state) === status.value) && terms.every(t => f.text.includes(t)));
    count.textContent = matches.length + " / " + files.length;
    list.replaceChildren();
    list.scrollTop = 0;
    let month;
    for (const item of matches) {
      if (month !== item.date.slice(0,7)) {
        month = item.date.slice(0,7);
        list.append(html("h3", "", month));
      }
      list.append(item.pick);
    }
    if (!matches.length) list.append(html("p", "nothing", word("没有符合条件的凭证", "No matching files")));
  }
  filters.append(count);
  if (words) {
    const asked = words.elements.text, had = asked.value;
    const read = words.querySelector(".read");
    asked.type = "hidden";
    words.classList.add("merged");
    if (read) filters.append(words);
    else words.hidden = true;
    search.value = had;
    search.addEventListener("keydown", e => {
      if (e.key !== "Enter" || e.isComposing) return;
      e.preventDefault();
      asked.value = search.value.trim();
      words.requestSubmit();
    });
    // what was found in the texts stays until the box is emptied
    search.addEventListener("input", e => {
      if (!had) return;
      e.stopImmediatePropagation();
      if (!search.value.trim()) { asked.value = ""; words.requestSubmit(); }
    });
  }
  search.addEventListener("input", filter);
  account.addEventListener("change", filter);
  status.addEventListener("change", filter);
  const typed = search.value;
  search.value = "";
  filter();
  search.value = typed;
}

function planning(plan, word, button) {
  plan.classList.add("planning");
  const source = plan.querySelector("#renewals").content;
  const title = (text, n) => html("h2", "", text, html("small", "", String(n)));
  for (const section of plan.querySelectorAll(".review section")) {
    const heading = section.querySelector("h2"), table = section.querySelector("table");
    const n = table.tBodies.length;
    if (table.querySelector(".skip")) {
      heading.replaceWith(title(heading.textContent, n));
      continue;
    }
    // Never leave selected writes hidden behind a collapsed disclosure.
    const details = html("details", "plan-suggestions", html("summary", "", heading.textContent + " · " + n), table);
    heading.replaceWith(details);
    const selected = () => !!table.querySelector(".take :checked");
    details.open = selected();
    details.addEventListener("toggle", () => { if (!details.open && selected()) details.open = true; });
  }
  for (const cell of plan.querySelectorAll(".review .other")) {
    const path = cell.textContent.trim();
    const short = path.split(" → ").map(account => {
      const parts = account.split(":");
      return parts.slice(parts.length > 3 ? -2 : -1).join(":");
    }).join(" → ");
    if (short === path) continue;
    const toggle = button(path, () => {
      const expand = toggle.getAttribute("aria-expanded") !== "true";
      toggle.setAttribute("aria-expanded", String(expand));
      toggle.textContent = expand ? path : short;
    }, short);
    toggle.setAttribute("aria-expanded", "false");
    cell.replaceChildren(toggle);
  }
  // A budget's form opens where it was asked for, ready to be typed in.
  for (const item of plan.querySelectorAll(".limits > details")) {
    item.addEventListener("toggle", () => {
      const fields = item.querySelector("form");
      if (!item.open || fields.contains(document.activeElement)) return;
      fields.scrollIntoView({ block: "nearest" });
      fields.querySelector("input").focus({ preventScroll: true });
    });
  }
  const subs = plan.querySelector(".subs:not(.limits)");
  const records = [...subs.querySelectorAll(".sub")];
  const inactive = records.filter(r => r.querySelector(".who small"));
  if (inactive.length) {
    const archive = html("details", "past-subs", html("summary", "", word("已暂停和已取消", "Paused and cancelled") + " · " + inactive.length));
    inactive[0].before(archive);
    archive.append(...inactive);
  }
  const active = records.filter(r => !r.closest(".past-subs"));
  const rules = new Map([...plan.querySelectorAll("[data-rule]")].map(r => [r.dataset.rule, r]));
  const entries = new Map(active.map(r => [r.dataset.name, r]));
  const schedule = [];
  for (const item of source.querySelectorAll("[data-rule-name]")) {
    const name = item.dataset.ruleName;
    const row = (item.dataset.sub === "true" ? entries : rules).get(name);
    if (!row) continue;
    for (const date of item.textContent.trim().split(" ")) schedule.push({ date, name, row, amount: item.dataset.price });
  }
  schedule.sort((a, b) => a.date.localeCompare(b.date));
  const totals = [...source.querySelectorAll(".n")];
  if (!totals.length && !schedule.length) return;

  const reveal = row => {
    if (row.matches("details")) row.open = true;
    row.scrollIntoView({ block: "center" });
    row.querySelector("summary, a")?.focus({ preventScroll: true });
  };
  const panel = html("section", "card whole renew-panel");
  const content = html("div", "renew-body");
  const tabs = html("div", "tabs");
  const annual = word("订阅年费", "Annualized cost"), calendar = word("续费日历", "Calendar");
  const costs = button(annual, () => switchView(false), annual);
  const dates = button(calendar, () => switchView(true), calendar);
  if (totals.length) tabs.append(costs);
  if (schedule.length) tabs.append(dates);
  panel.append(tabs, content);
  subs.before(panel);

  const list = html("div", "renew-list");
  function showDates(label, events) {
    list.scrollTop = 0;
    list.replaceChildren(title(label, events.length));
    if (!events.length) list.append(html("small", "", word("没有扣款安排", "Nothing scheduled")));
    for (const { date, name, row, amount } of events) {
      const b = button(date + " " + name + " " + amount, () => reveal(row),
        html("time", "", date.slice(0, 4) === today.slice(0, 4) ? date.slice(5) : date), html("strong", "", name), html("span", "", amount));
      list.append(b);
    }
  }

  const area = html("div", "renew-costs"), currencies = html("div", "renew-units"), rank = html("div", "renew-rank");
  const hidden = document.body.hasAttribute("data-veiled");
  const strip = html("div", "renew-strip");
  strip.setAttribute("aria-hidden", "true");
  area.append(currencies, strip, rank, html("small", "", word("按当前订阅价格与周期折算，非实际扣款。", "Annualized at current rates, not actual charges.")));
  for (const total of totals) {
    const unit = total.dataset.currency;
    const rows = active.map(row => ({ row, price: row.querySelector(".sums .n") }))
      .filter(r => r.price?.dataset.currency === unit);
    const tab = button(total.textContent, () => {
      for (const b of currencies.children) b.setAttribute("aria-pressed", String(tab === b));
      rank.scrollTop = 0;
      rank.replaceChildren();
      strip.replaceChildren();
      if (!hidden) rows.sort((a, b) => Number(b.price.dataset.n) - Number(a.price.dataset.n));
      for (const { row, price } of rows) {
        const name = row.dataset.name;
        const label = html("span", "", html("strong", "", name), html("small", "", row.querySelector(".cost").textContent));
        const b = button(name + " " + price.textContent, () => reveal(row), label);
        if (!hidden && Number(total.dataset.n) > 0) {
          const share = Number(price.dataset.n) / Number(total.dataset.n);
          const color = "var(--c" + (strip.childElementCount % 7 + 1) + ")";
          const piece = html("i");
          piece.style.flexGrow = share;
          piece.style.backgroundColor = color;
          strip.append(piece);
          b.style.setProperty("--series", color);
          b.append(html("small", "", Math.round(share * 100) + "%"));
        }
        b.append(html("b", "", price.textContent));
        rank.append(b);
      }
    }, html("small", "", unit + " · " + rows.length + word(" 项", " plans")), html("b", "", total.firstChild.textContent.trim()));
    currencies.append(tab);
  }
  currencies.firstChild?.click();

  const month = html("div", "renew-month");
  const today = document.documentElement.dataset.today;
  let cursor = (schedule[0]?.date || today).slice(0, 7);
  const shift = step => {
    const date = new Date(cursor + "-01T00:00:00Z");
    date.setUTCMonth(date.getUTCMonth() + step);
    cursor = date.toISOString().slice(0, 7);
    draw();
  };
  function draw() {
    const days = html("div", "renew-days");
    const events = schedule.filter(e => e.date.startsWith(cursor));
    const prev = button(word("上月", "Previous month"), () => shift(-1), "‹");
    const next = button(word("下月", "Next month"), () => shift(1), "›");
    prev.disabled = cursor <= today.slice(0, 7);
    next.disabled = cursor >= schedule.at(-1).date.slice(0, 7);
    const all = () => {
      for (const b of days.querySelectorAll("button")) b.setAttribute("aria-pressed", "false");
      showDates(cursor, events);
    };
    month.replaceChildren(html("div", "renew-nav", prev, button(word("查看全月", "Show whole month"), all, cursor), next), days);
    for (const day of word("一二三四五六日", "MTWTFSS")) days.append(html("small", "", day));
    const date = new Date(cursor + "-01T00:00:00Z");
    const [before, after] = aroundMonth(cursor);
    days.append(...before);
    for (let i = 1; date.toISOString().startsWith(cursor); date.setUTCDate(++i)) {
      const iso = date.toISOString().slice(0, 10);
      const due = events.filter(e => e.date === iso);
      const b = button(iso + " · " + due.length, () => {
        all();
        b.setAttribute("aria-pressed", "true");
        showDates(iso, due);
      }, String(i));
      b.disabled = !due.length;
      if (due.length) b.append(html("small", "", String(due.length)));
      if (iso === today) b.setAttribute("aria-current", "date");
      days.append(b);
    }
    days.append(...after);
    all();
    const text = word("查看全月", "Show whole month");
    month.append(button(text, all, text));
  }
  function switchView(showMonth) {
    costs.setAttribute("aria-pressed", String(!showMonth));
    dates.setAttribute("aria-pressed", String(showMonth));
    content.replaceChildren(showMonth ? month : area);
    if (schedule.length) {
      content.append(list);
      if (showMonth) draw();
      else showDates(word("近期安排", "Upcoming"), schedule.slice(0, 8));
    }
  }
  switchView(!totals.length);
}

// Keep the server-rendered rows and their existing links and review handlers.
function overviewReminders(word, button, icon) {
  const sections = document.querySelectorAll(".overview > :is(.todo,.notices)");
  if (!sections.length || !window.HTMLDialogElement?.prototype.showModal) return;
  const bar = html("div", "reminder-bar whole");
  sections[0].before(bar);
  for (const section of sections) {
    const heading = section.querySelector("h2");
    const label = heading.textContent;
    const count = section.dataset.unread ?? section.querySelectorAll("[data-todo]").length;
    const late = section.querySelectorAll("[data-todo] .bad").length;
    const bills = [...section.querySelectorAll("[data-bill]")];
    if (bills.length) {
      bills.sort((a, b) => Number(!!b.querySelector(".bad")) - Number(!!a.querySelector(".bad")));
      heading.after(html("div", "due-bills", ...bills));
    }
    const dialog = html("dialog", "reminder-dialog");
    dialog.setAttribute("aria-label", label);
    const trigger = button(label, () => dialog.showModal(), label, html("b", "", String(count)));
    if (late) trigger.append(html("span", "bad", word("逾期 ", "Overdue ") + late));
    trigger.removeAttribute("aria-label");
    trigger.setAttribute("aria-haspopup", "dialog");
    heading.tabIndex = -1;
    heading.autofocus = true;
    heading.append(button(word("关闭", "Close"), () => dialog.close(), icon("M6 6l12 12M6 18 18 6")));
    dialog.addEventListener("click", e => { if (e.target === dialog) dialog.close(); });
    dialog.append(section);
    bar.append(trigger, dialog);
  }
}

function enhance(root) {
  const zh = root.lang.startsWith("zh");
  const word = (cn, en) => zh ? cn : en;
  const icon = (d) => svg("svg", { viewBox: "0 0 24 24", "aria-hidden": true }, svg("path", { d }));
  function button(label, action, ...content) {
    const b = html("button", "", ...content);
    b.type = "button";
    b.setAttribute("aria-label", label);
    b.title = label;
    b.addEventListener("click", action);
    return b;
  }

  const head = document.querySelector(".head");
  const logo = svg("svg", { viewBox: "0 0 32 32", "aria-hidden": true });
  for (let i = 0; i < 16; i++) logo.append(svg("path", { d: "M16 1v10", transform: "rotate(" + i * 22.5 + " 16 16)" }));
  // the button says what it will do: fold the sidebar when it is open, unfold it when folded
  const named = () => {
    const compact = root.classList.contains("compact"), name = compact ? word("展开侧栏", "Expand sidebar") : word("折叠侧栏", "Collapse sidebar");
    fold.setAttribute("aria-label", name);
    fold.title = name;
    fold.setAttribute("aria-expanded", String(!compact));
  };
  const fold = button(word("折叠侧栏", "Collapse sidebar"), () => {
    const compact = root.classList.toggle("compact");
    localStorage.setItem("rava-compact", String(compact));
    named();
  }, icon("M12 6l-6 6 6 6m6-12-6 6 6 6"));
  named();
  head.before(html("div", "brand", logo, html("strong", "", "Rava"), fold));
  // Each press changes what is seen. What the system has anyway isn't kept as a choice, so the page goes on following it.
  const looks = {
    light: [word("浅色", "Light"), "M12 8a4 4 0 1 0 0 8 4 4 0 0 0 0-8Z M12 2v2m0 16v2M4.9 4.9l1.4 1.4m11.4 11.4 1.4 1.4M2 12h2m16 0h2M4.9 19.1l1.4-1.4m11.4-11.4 1.4-1.4"],
    dark: [word("深色", "Dark"), "M21 12a9 9 0 1 1-9-9 7 7 0 0 0 9 9Z"],
  };
  const night = window.matchMedia("(prefers-color-scheme: dark)");
  const system = () => night.matches ? "dark" : "light";
  const shown = () => root.dataset.theme || system();
  const other = () => shown() === "dark" ? "light" : "dark";
  const drawn = () => {
    const name = `${word("外观", "Theme")}: ${looks[shown()][0]} (${word("切换到", "switch to")}${word("", " ")}${looks[other()][0]})`;
    theme.setAttribute("aria-label", name);
    theme.title = name;
    theme.replaceChildren(icon(looks[shown()][1]));
  };
  const theme = button(word("切换深浅色", "Toggle theme"), () => {
    const next = other() === system() ? "" : other();
    root.dataset.theme = next;
    try { localStorage.setItem("rava-theme", next); } catch { /* for this page only */ }
    drawn();
  });
  night.addEventListener("change", drawn);
  theme.className = "theme";
  drawn();
  head.querySelector(".veil").after(theme);

  const pages = new Map();
  for (const a of document.querySelectorAll(".pages nav a")) {
    const key = a.pathname.split("/").at(-2);
    if (!pages.has(key) && a.origin === location.origin) pages.set(key, a);
    a.dataset.page = key;
    a.title = a.textContent;
  }
  const add = head.querySelector(".add");
  const wide = matchMedia("(min-width: 60rem)");
  if (window.HTMLDialogElement && !document.querySelector("form.adding") && (!document.querySelector(".review .foot") || document.getElementById("renewals")) && ["overview", "journal", "accounts"].every(k => pages.has(k))) {
    const copy = key => pages.get(key).cloneNode(true);
    const routes = document.getElementById("pages");
    const more = word("更多", "More");
    const dock = html("nav", "dock", copy("overview"), copy("journal"));
    if (add) {
      const plus = add.cloneNode(false);
      plus.setAttribute("aria-label", add.textContent);
      plus.append(icon("M4 12h16M12 4v16"));
      dock.append(plus);
    }
    // Share the navigation, including counts and collapsed groups, with the sidebar.
    const home = document.createComment("pages");
    routes.before(home);
    const close = button(word("关闭", "Close"), () => panel.close(), icon("M6 6l12 12M6 18L18 6"));
    const panel = html("dialog", "page-menu", html("div", "menu-title", more, close));
    panel.setAttribute("aria-label", more);
    const trigger = button(more, () => {
      panel.append(routes);
      panel.showModal();
      panel.scrollTop = 0;
    }, icon("M5 12h1m5 0h1m5 0h1"), more);
    trigger.setAttribute("aria-haspopup", "dialog");
    panel.addEventListener("close", () => {
      home.after(routes);
      if (!wide.matches) trigger.focus({ preventScroll: true });
    });
    panel.addEventListener("click", e => {
      if (e.target === panel && e.clientY < panel.getBoundingClientRect().top) panel.close();
    });
    wide.addEventListener("change", () => {
      if (wide.matches && panel.open) panel.close();
    });
    dock.append(copy("accounts"), trigger);
    document.body.append(dock, panel);
  }

  // Move the same controls at the breakpoint so form state and event listeners survive.
  const brand = document.querySelector(".brand");
  const crumb = html("span", "crumb", document.querySelector(".bar h1").textContent);
  const account = form.querySelector("input[name=account]");
  if (account && /\/account\/[^/]+\/$/.test(new URL(form.action).pathname)) {
    const label = word("切换账户", "Switch account");
    account.placeholder = label;
    account.setAttribute("aria-label", label);
    // A carried filter must survive changes to the date or conversion.
    let chosen = false;
    account.addEventListener("input", () => { chosen = true; });
    form.addEventListener("submit", () => {
      if (!chosen && account.value === account.defaultValue) return;
      const name = account.value.trim();
      if (!name || ![...document.querySelectorAll("#accounts option")].some(o => o.value === name)) return;
      const url = new URL(form.action);
      url.pathname = url.pathname.replace(/[^/]+\/$/, () => encodeURIComponent(name).replaceAll("%3A", ":") + "/");
      form.action = url.href;
      account.value = "";
    });
  }
  const search = button(word("查找账户", "Find account"), () => {
    if (!account.getClientRects().length) form.querySelector(".filters")?.click();
    account.focus();
  }, icon(pageIcons.query));
  search.className = "theme";
  if (form.querySelector("input[name=account]:not([type=hidden])")) head.querySelector(".veil").before(search);
  head.querySelector(".ledger").after(crumb);
  function arrange() {
    if (wide.matches) form.before(head);
    else brand.after(head);
  }
  wide.addEventListener("change", arrange);
  arrange();

  const pending = document.querySelector(".pending");
  if (pending) pending.title = pending.firstChild.textContent.trim();
  // Every page is loaded anew: the sidebar stays where it was scrolled to.
  if (!window.frameElement) {
    const rail = document.querySelector("header");
    try { rail.scrollTop = Number(sessionStorage.getItem("rava-rail")); } catch { /* starts at the top */ }
    window.addEventListener("pagehide", () => {
      if (!wide.matches) return;
      try { sessionStorage.setItem("rava-rail", String(rail.scrollTop)); } catch { /* starts at the top */ }
    });
  }

  // The rest of a ranking unfolds below the card's edge: bring it into sight there.
  for (const rest of document.querySelectorAll(".overview .ranked > details")) {
    rest.addEventListener("toggle", () => {
      const card = rest.parentElement;
      if (!rest.open || getComputedStyle(card).overflowY !== "auto") return;
      card.scrollTop += rest.getBoundingClientRect().top - card.getBoundingClientRect().top - card.clientHeight / 3;
    });
  }

  if (add && !document.querySelector(".entry-form.adding")) floatingEntry(add, word, button, icon);
  const directory = document.querySelector(".grid.accounts");
  overviewReminders(word, button, icon);
  if (directory) accountPeek(directory, word, button, icon);

  // A table without a name is called what the heading of its card, or of the page, says.
  for (const table of document.querySelectorAll("main table:not([aria-label], [aria-labelledby])")) {
    if (table.caption) continue;
    const heading = table.querySelector("thead h2") ?? table.closest(".card")?.querySelector("h2, h3, summary") ?? form.querySelector("h1");
    const name = heading?.textContent.trim().replace(/\s+/g, " ");
    if (name) table.setAttribute("aria-label", name);
  }

  // Reuse the current route's icon even on a detail page without a selected nav item.
  const route = form.action.split("/").filter(Boolean).at(-1);
  // an entry is the journal's and an account the accounts', whichever page led there
  const within = /\/(entry|account|add)\//.exec(new URL(form.action).pathname)?.[1];
  const mark = pageIcons[route] || { entry: pageIcons.journal, account: pageIcons.accounts, add: "M12 5v14 M5 12h14" }[within] || pageIcons[document.querySelector(".pages [aria-current]")?.dataset.page];
  if (mark) {
    const emblem = icon(mark);
    emblem.classList.add("page-mark");
    form.querySelector("h1").prepend(emblem);
    for (const state of document.querySelectorAll("main > .nothing, main > .statements, [data-history-problem], .sync .main:only-child p.card, .grid > .nothing, .statements > .nothing")) {
      state.classList.add("empty-state");
      // no errors is good news, which a warning sign doesn't say
      const shown = emblem.cloneNode(true);
      if (route === "errors" && state.matches(".nothing")) shown.querySelector("path").setAttribute("d", "M4 12l5 5L20 6");
      state.prepend(shown);
    }
  }

  // Open or page the calendar without losing the search field, selection or scroll position.
  const finder = document.querySelector(".find:has(.button[href])");
  if (finder) {
    let pending;
    finder.addEventListener("click", async e => {
      const link = e.target.closest("form[role=search] a.button, .month .turn a");
      if (!link || e.metaKey || e.ctrlKey || e.shiftKey || e.altKey || e.defaultPrevented) return;
      const url = new URL(link.href);
      // A day or another page changes the results, including the batch action bindings.
      const current = new URL(location.href);
      if (["time", "page"].some(key => (url.searchParams.get(key) || "") !== (current.searchParams.get(key) || ""))) return;
      e.preventDefault();
      pending?.abort();
      const request = new AbortController();
      pending = request;
      finder.setAttribute("aria-busy", "true");
      try {
        const response = await fetch(url, { signal: request.signal, cache: "no-store" });
        const doc = new DOMParser().parseFromString(await response.text(), "text/html");
        const fresh = doc.querySelector(".find");
        if (!response.ok || !fresh?.querySelector("form a.button")) throw Error();
        if (request.signal.aborted) return;
        // The calendar excludes opening balances. Keep the live list only when it still matches.
        const journal = document.querySelector("table.journal");
        const nextJournal = doc.querySelector("table.journal");
        if (doc.body.dataset.veiled !== document.body.dataset.veiled ||
            doc.body.dataset.version !== document.body.dataset.version ||
            journal?.dataset.total !== nextJournal?.dataset.total ||
            (journal && (journal.tBodies.length !== nextJournal.tBodies.length ||
              [...journal.tBodies].some((row, i) => {
                const next = nextJournal.tBodies[i];
                return ["entry", "kind", "id", "was"].some(key => row.dataset[key] !== next.dataset[key]);
              })))) return location.assign(url);
        const toggle = finder.querySelector("form a.button");
        toggle.replaceWith(fresh.querySelector("form a.button"));
        finder.querySelector(".month")?.remove();
        const month = fresh.querySelector(".month");
        if (month) finder.append(month);
        // Saved searches also carry the current month. Keep the live editing buttons.
        for (const el of finder.querySelectorAll(".chips a")) el.remove();
        finder.querySelector(".chips").prepend(...fresh.querySelectorAll(".chips a"));
        const search = finder.querySelector("form");
        search.querySelectorAll("input[type=hidden]").forEach(el => el.remove());
        search.prepend(...fresh.querySelectorAll("form input[type=hidden]"));
        form.querySelector("input[name=month]")?.remove();
        const next = doc.querySelector(".bar input[name=month]");
        if (next) form.append(next);
        history.replaceState(history.state, "", url);
        const label = link.getAttribute("aria-label");
        const same = [...finder.querySelectorAll(".turn a")].find(a => a.getAttribute("aria-label") === label);
        (same || finder.querySelector("form a.button")).focus({ preventScroll: true });
      } catch {
        if (!request.signal.aborted) location.assign(url);
      } finally {
        if (request === pending) finder.removeAttribute("aria-busy");
      }
    });
  }

  // Search the complete set of counterparties without changing the report filters or its sort order.
  const payees = document.querySelector("table.payees");
  if (payees) {
    const search = html("input");
    search.type = "search";
    search.placeholder = word("搜索收付款方", "Find a payee");
    search.setAttribute("aria-label", search.placeholder);
    const count = html("output");
    const rows = [...payees.tBodies[0].rows];
    const frequency = row => Number(row.cells[3].textContent.trim());
    const scroll = payees.closest(".scroll");
    const field = html("div", "payee-search", icon(pageIcons.query), search, count);
    const toolbar = html("div", "payee-tools", field);
    scroll.before(toolbar);
    const history = document.querySelector("#payee-history").content.children;
    const records = rows.map((row, i) => ({
      row, name: row.dataset.name, events: [...history[i].children], link: row.querySelector("a"),
    }));
    const units = html("select");
    units.setAttribute("aria-label", word("排行币种", "Ranking currency"));
    const codes = new Set([...payees.querySelectorAll(".n")].map(a => a.dataset.currency));
    for (const c of codes) units.add(new Option(c, c));
    const labels = [word("支出", "Expenses"), word("收入", "Income"), word("笔数", "Count")];
    const toggles = html("div", "payee-modes");
    const list = html("div", "payee-ranks");
    const summary = html("div", "payee-panel");
    const board = html("div", "payee-board", summary, list);
    const sheet = html("dialog", "payee-sheet");
    const mobile = matchMedia("(max-width: 59.99rem)");
    const amount = (cell, code) => [...cell.querySelectorAll(".n")].find(a => a.dataset.currency === code);
    const value = (cells, n, code) => Number(amount(cells[n + 1], code)?.dataset.n || 0);
    const pct = n => (100 * n).toFixed(1) + "%";
    const color = i => i < 5 ? "var(--c" + (i + 1) + ")" : "var(--other)";
    const chart = (w, h, ...kids) => svg("svg", { viewBox: "0 0 " + w + " " + h, "aria-hidden": true }, ...kids);
    let mode = codes.size ? 0 : 2;
    let selected;
    const closeProfile = () => {
      if (sheet.open) sheet.close();
      else {
        selected?.setAttribute("aria-pressed", "false");
        selected = null;
        summary.replaceChildren(composition);
      }
    };
    sheet.addEventListener("click", e => { if (e.target === sheet) sheet.close(); });
    const composition = html("div", "composition");
    const journal = word("查看日记账", "Open journal");
    function profile(r, trigger) {
      const close = word("关闭", "Close");
      const title = html("div", "profile-head", html("h2", "", r.name), button(close, closeProfile, "×"));
      const content = html("div", "profile-body", title);
      for (const n of [0, 1]) {
        const totals = r.row.cells[n + 1].querySelectorAll(".n");
        if (totals.length) content.append(html("div", "profile-total", labels[n],
          html("strong", "", ...[...totals].map(a => a.cloneNode(true)))));
      }
      content.append(html("small", "", frequency(r.row) + word(" 笔", " entries") + " · " + r.row.cells[4].textContent));
      const months = r.events.filter(e => e.dataset.date.length === 7);
      const monthly = html("div", "profile-months");
      const trend = html("div", "payee-modes");
      const currency = html("select");
      currency.setAttribute("aria-label", word("趋势币种", "Trend currency"));
      const available = new Set([...r.row.querySelectorAll(".n")].map(a => a.dataset.currency));
      for (const e of months) for (const a of e.querySelectorAll(".n")) available.add(a.dataset.currency);
      for (const c of available) currency.add(new Option(c, c));
      if (available.has(units.value)) currency.value = units.value;
      let metric = mode;
      let end = months.length;
      function draw() {
        const part = months.slice(Math.max(0, end - 6), end);
        const numbers = part.map(e => metric === 2 ? Number(e.dataset.count) : value(e.children, metric, currency.value));
        const max = Math.max(...numbers.map(Math.abs)) || 1;
        currency.hidden = metric === 2 || !available.size;
        for (const [i, tab] of [...trend.children].entries()) tab.setAttribute("aria-pressed", String(i === metric));
        const back = button(word("更早", "Earlier"), () => { end -= 6; draw(); }, "‹");
        const next = button(word("更新", "Later"), () => { end += 6; draw(); }, "›");
        back.disabled = end <= 6;
        next.disabled = end >= months.length;
        monthly.replaceChildren(html("div", "profile-head", back, word("有往来的月份", "Active months"), next));
        part.forEach((e, i) => {
          const n = numbers[i];
          const a = metric === 2 ? String(n) : amount(e.children[metric + 1], currency.value)?.firstChild.textContent || "0";
          monthly.append(html("div", "profile-month", e.dataset.date, meter(Math.abs(n) / max, n < 0 ? "var(--bad)" : "var(--c1)"), a));
        });
      }
      labels.forEach((label, n) => trend.append(button(label, () => { metric = n; draw(); }, label)));
      currency.onchange = draw;
      draw();
      content.append(html("div", "trend-controls", trend, currency), monthly, html("h3", "", word("最近交易", "Recent transactions")));
      for (const e of r.events.filter(e => e.dataset.date.length > 7)) {
        const amounts = html("span");
        for (const n of [0, 1]) {
          for (const a of e.children[n + 1].querySelectorAll(".n")) amounts.append(html("span", "", labels[n] + " ", a.cloneNode(true)));
        }
        content.append(html("div", "profile-entry", html("span", "", html("small", "", e.dataset.date), e.children[0].textContent), amounts));
      }
      if (r.link) {
        const link = r.link.cloneNode(false);
        link.textContent = journal + " →";
        content.append(link);
      }
      if (mobile.matches) {
        sheet.replaceChildren(content);
        sheet.setAttribute("aria-label", r.name);
        sheet.showModal();
        sheet.scrollTop = 0;
      } else {
        selected?.setAttribute("aria-pressed", "false");
        selected = trigger;
        trigger.setAttribute("aria-pressed", "true");
        summary.replaceChildren(content);
        summary.scrollTop = 0;
      }
    }
    function meter(fraction, fill) {
      const line = chart(100, 6, svg("path", { d: "M0 0H100V6H0Z", fill: "var(--pick)" }),
        svg("path", { d: "M0 0H" + fraction * 100 + "V6H0Z", fill }));
      line.setAttribute("preserveAspectRatio", "none");
      return line;
    }
    function rank() {
      const code = units.value;
      const results = records.filter(r => !r.row.hidden).map(r => ({
        ...r, n: mode === 2 ? frequency(r.row) : value(r.row.cells, mode, code),
      })).sort((a, b) => b.n - a.n);
      // Refunds can leave a negative net amount. Keep those rows but never draw a negative slice.
      const positive = results.filter(r => r.n > 0);
      const total = positive.reduce((s, r) => s + r.n, 0);
      const max = positive[0]?.n || 1;
      const heading = labels[mode] + (mode === 2 ? "" : " · " + code);
      const donut = chart(120, 120);
      const center = html("div", "", html("small", "", heading), html("strong", "", total.toLocaleString(root.lang, mode === 2 ? {} : {minimumFractionDigits: 2, maximumFractionDigits: 8})));
      const ring = html("div", "payee-ring", donut, center);
      ring.hidden = !total;
      composition.replaceChildren(html("h2", "", word("构成", "Distribution")), ring);
      if (results.some(r => r.n < 0)) composition.append(html("small", "", word("占比只计正数", "Shares exclude negative values")));
      if (!total) composition.append(html("small", "", word("暂无正数记录", "No positive values")));
      let offset = 0;
      positive.slice(0, 6).forEach((r, i) => {
        const rest = i === 5 && positive.length > 6;
        const size = rest ? 100 - offset : 100 * r.n / total;
        donut.append(svg("circle", { cx: 60, cy: 60, r: 52, pathLength: 100, fill: "none", stroke: color(i),
          "stroke-width": 12, "stroke-dasharray": Math.max(0, size - Math.min(size / 4, .6)) + " 100", "stroke-dashoffset": -offset }));
        offset += size;
        const title = rest ? word("其他", "Others") : r.name;
        const key = button(title, () => {
          const target = list.querySelectorAll("button")[i];
          if (rest) target.focus();
          else profile(r, target);
        }, chart(10, 10, svg("circle", {cx: 5, cy: 5, r: 5, fill: color(i)})), html("span", "", title), pct(size / 100));
        composition.append(key);
      });
      list.replaceChildren(html("h2", "", word("排行", "Ranking") + " · " + heading));
      results.forEach((r, i) => {
        const text = mode === 2 ? String(r.n) : amount(r.row.cells[mode + 1], code)?.firstChild.textContent || "—";
        const item = button(r.name + " " + text, () => profile(r, item),
          html("span", "rank-id", String(i + 1).padStart(2, "0")),
          html("span", "", r.name, meter(Math.max(0, r.n) / max, color(i))),
          html("strong", "", text, html("small", "", r.n > 0 ? pct(r.n / total) : r.row.cells[4].textContent)));
        list.append(item);
      });
      list.scrollTop = summary.scrollTop = 0;
      closeProfile();
    }
    function update() {
      const match = search.value.trim().toLocaleLowerCase();
      for (const row of rows) row.hidden = !row.dataset.name.toLocaleLowerCase().includes(match);
      const shown = rows.filter(row => !row.hidden).length;
      count.textContent = shown ? shown + " / " + rows.length : word("没有匹配项", "No matches");
      if (!toggles.childElementCount) return;
      [...toggles.children].forEach((b, i) => b.setAttribute("aria-pressed", String(i === mode)));
      board.hidden = !shown || mode === 3;
      scroll.hidden = mode !== 3;
      units.hidden = mode > 1 || codes.size < 2;
      if (!board.hidden) rank();
    }
    if (!("veiled" in document.body.dataset) && sheet.showModal) {
      [...labels, word("明细", "Table")].forEach((label, i) => {
        const b = button(label, () => { mode = i; update(); }, label);
        b.disabled = i < 2 && !codes.size;
        toggles.append(b);
      });
      units.addEventListener("change", update);
      toolbar.append(toggles, units);
      scroll.before(board);
      document.body.append(sheet);
      mobile.addEventListener("change", closeProfile);
    }
    search.addEventListener("input", update);
    update();
  }

  // Each filter works on existing rows so sort, links and hidden amounts stay intact.
  function filters(rows, choices) {
    const tabs = html("div", "scope-tabs");
    for (const [label, match] of choices) {
      const count = rows.filter(match).length;
      const item = button(label, () => {
        for (const row of rows) row.hidden = !match(row);
        for (const tab of tabs.children) tab.setAttribute("aria-pressed", String(tab === item));
      }, label, html("small", "", String(count)));
      item.setAttribute("aria-pressed", String(!tabs.children.length));
      tabs.append(item);
    }
    return tabs;
  }
  const all = [word("全部", "All"), () => true];
  const balances = document.querySelector("table.list.accounts");
  const types = document.querySelector("table.list.types");
  if (types) {
    const card = types.closest(".card");
    card.classList.add("distribution");
    card.closest(".grid").prepend(card);
    const rows = [...types.tBodies[0].rows];
    const n = row => Number(row.querySelector("[data-n]")?.dataset.n);
    const total = rows.find(r => r.dataset.name === "total");
    if (total && n(total) > 0) {
      card.querySelector("h2")?.append(html("small", "", " · " + total.cells[0].textContent.trim() + " " + total.cells[1].textContent.trim()));
      total.hidden = true;
      for (const row of rows) {
        if (row === total) continue;
        const bar = html("progress");
        bar.max = n(total);
        bar.value = n(row);
        bar.setAttribute("aria-label", row.cells[0].textContent);
        row.cells[0].append(bar);
      }
    }
  }
  const activity = document.getElementById("activity-data");
  if (activity && types) {
    const grid = types.closest(".grid");
    const days = new Map([...activity.content.querySelectorAll("a")].map(a => [a.dataset.date, a]));
    const dates = [...days.keys()];
    const day = 86400000;
    const iso = t => new Date(t).toISOString().slice(0, 10);
    const first = Date.parse(dates[0]), last = Date.parse(dates.at(-1));
    const metric = (label, value) => html("div", "", html("small", "", label), html("strong", "", Number(value).toLocaleString("en")));
    const facts = html("div", "activity-counts",
      metric(word("交易", "Transactions"), [...days.values()].reduce((n,a) => n + Number(a.dataset.count), 0)),
      metric(word("交易日", "Active days"), days.size),
      metric(word("收付款方", "Payees"), activity.dataset.payees));
    const heat = html("div", "activity-heat");
    const period = html("span");
    const step = (label, glyph, sign) => button(label, () => {
      if (calendar) {
        const date = new Date(end);
        end = Date.UTC(date.getUTCFullYear(), date.getUTCMonth() + sign + 1, 0);
      } else end += sign * weeks * 7 * day;
      draw();
    }, glyph);
    const prev = step(word("向前", "Earlier"), "‹", -1);
    const next = step(word("向后", "Later"), "›", 1);
    const controls = html("div", "heat-controls", prev, period, next);
    const selected = html("div", "heat-day");
    const key = html("div", "heat-key", "0");
    for (let i = 0; i < 6; i++) {
      const swatch = html("i");
      swatch.dataset.level = i;
      key.append(swatch);
    }
    key.append("5+");
    const card = html("section", "card whole footprints", html("div", "heat-head",
      html("h2", "", word("交易足迹", "Transaction activity")), controls), facts, heat, html("div", "heat-head", selected, key));
    grid.prepend(card);
    let end = last, weeks, calendar;
    const monthly = () => card.clientWidth < 640 || dates[0].slice(0, 7) === dates.at(-1).slice(0, 7);
    const span = () => Math.min(Math.ceil(((last - first) / day + 7) / 7),
      card.clientWidth < 640 ? 13 : card.clientWidth < 960 ? 26 : 52);
    function draw() {
      calendar = monthly();
      weeks = span();
      const sunday = end + (7 - new Date(end).getUTCDay()) % 7 * day;
      const start = sunday - (weeks * 7 - 1) * day;
      prev.disabled = start <= first;
      next.disabled = end >= last;
      period.textContent = iso(Math.max(start, first)) + " – " + iso(Math.min(sunday, last));
      heat.classList.toggle("month-grid", calendar);
      const month = iso(end).slice(0, 7);
      if (calendar) {
        prev.disabled = month <= dates[0].slice(0, 7);
        next.disabled = month >= dates.at(-1).slice(0, 7);
        period.textContent = month;
      }
      controls.hidden = calendar && document.querySelector('#bar [name="time"]')?.value === month
        && prev.disabled && next.disabled;
      prev.hidden = next.hidden = prev.disabled && next.disabled;
      heat.style.setProperty("--weeks", weeks);
      heat.replaceChildren();
      const week = word(["一","二","三","四","五","六","日"], ["M","T","W","T","F","S","S"]);
      let active;
      function choose(cell, label, link) {
        active?.setAttribute("aria-pressed", "false");
        active = cell;
        cell.setAttribute("aria-pressed", "true");
        const open = link.cloneNode(false);
        open.textContent = word("查看流水", "View journal") + " →";
        selected.replaceChildren(label, open);
      }
      let initial;
      function addDay(stamp) {
        const date = iso(stamp), link = days.get(date);
        const label = date + " · " + (link?.dataset.count || 0) + word(" 笔", " transactions");
        const cell = link ? button(label, () => choose(cell, label, link)) : html("i");
        if (calendar) cell.textContent = String(new Date(stamp).getUTCDate());
        cell.title = label;
        cell.dataset.level = Math.min(5, Number(link?.dataset.count || 0));
        if (link && (!initial || date > initial.date)) initial = { date, cell };
        heat.append(cell);
      }
      if (calendar) {
        for (const name of week) heat.append(html("small", "", name));
        const [before, after] = aroundMonth(month);
        heat.append(...before);
        for (let t = Date.parse(month + "-01"); iso(t).startsWith(month); t += day) addDay(t);
        heat.append(...after);
      } else {
        for (let row = 0; row < 7; row++) {
          heat.append(html("small", "", week[row]));
          for (let w = 0; w < weeks; w++) {
            const stamp = start + (7 * w + row) * day;
            if (stamp < first || stamp > last) heat.append(html("span"));
            else addDay(stamp);
          }
        }
      }
      selected.textContent = word("这段时间没有交易", "No transactions in this period");
      initial?.cell.click();
    }
    draw();
    new ResizeObserver(() => {
      if (calendar !== monthly() || weeks !== span()) {
        end = last;
        draw();
      }
    }).observe(card);
    const distribution = types.closest(".card");
    grid.append(distribution);
    distribution.querySelector("h2")?.append(html("small", "", word("（含系统汇总）", " (including generated entries)")));
  }

  if (balances) {
    const rows = [...balances.tBodies[0].rows];
    const roots = [...new Set(rows.map(r => r.dataset.name.split(":")[0]))];
    const recent = Date.parse(root.dataset.today) - 29 * 86400000;
    const panel = balances.closest(".card");
    panel.classList.add("activity");
    const usage = new Map([...(activity?.content.querySelectorAll("[data-account]") || [])].map(e => [e.dataset.account, e]));
    const active = r => {
      const day = Date.parse(r.cells[1].textContent);
      return day >= recent && day <= Date.parse(root.dataset.today);
    };
    const tabs = filters(rows, [all, [word("近 30 天", "Last 30 days"), active],
      ...roots.map(name => [name === "Assets" ? word("资产", name) : name === "Liabilities" ? word("负债", name) : name, r => r.dataset.name.split(":")[0] === name])]);
    const scroll = balances.closest(".scroll");
    scroll.before(tabs);
    if (activity) {
      const cards = html("div", "activity-accounts");
      const days = activity.content.querySelectorAll("a");
      const index = s => Number(s.slice(0, 4)) * 12 + Number(s.slice(5, 7)) - 1;
      const first = index(days[0].dataset.date), last = index(days[days.length - 1].dataset.date);
      const label = i => Math.floor(i / 12) + "-" + String(i % 12 + 1).padStart(2, "0");
      const stride = Math.ceil((last - first + 1) / 12);
      const size = Math.ceil((last - first + 1) / stride);
      const entries = new Map();
      for (const r of rows) {
        const data = usage.get(r.dataset.name);
        const bars = Array(size).fill(0);
        for (const e of data?.children || []) {
          bars[Math.floor((index(e.dataset.month) - first) / stride)] += Number(e.dataset.count);
        }
        const high = Math.max(1, ...bars);
        const link = r.querySelector("a").cloneNode(false);
        const title = data?.dataset.title || r.dataset.name;
        link.title = r.dataset.name;
        const count = Number(data?.dataset.count || 0);
        const chart = html("div", "usage-bars");
        for (const [i, value] of bars.entries()) {
          const bar = html("i");
          const begin = first + i * stride;
          const end = Math.min(last, begin + stride - 1);
          bar.title = label(begin) + (begin === end ? "" : " – " + label(end)) + " · " + value;
          bar.style.height = (value / high * 100) + "%";
          chart.append(bar);
        }
        link.append(html("div", "usage-head", html("strong", "", title),
          html("b", "", count + word(" 笔", " entries"))),
          html("small", "", data ? word("最近交易 ", "Last transaction ") + data.dataset.last : word("期间无交易", "No transactions in period")),
          chart, html("small", "usage-head", label(first), html("span", "", first === last ? "" : label(last))));
        const balance = html("div", "usage-head", word("原币余额", "Units"), html("span", "", ...[...r.cells[r.cells.length-1].childNodes].map(e => e.cloneNode(true))));
        link.append(balance);
        if (r.cells.length > 3 && r.cells[2].textContent) link.append(html("span", r.cells[2].className, r.cells[2].textContent));
        entries.set(r, link);
      }
      const sorted = rows.slice().sort((a,b) => Number(usage.get(b.dataset.name)?.dataset.count || 0) - Number(usage.get(a.dataset.name)?.dataset.count || 0));
      cards.append(...sorted.map(r => entries.get(r)));
      tabs.addEventListener("click", () => {
        for (const [row, link] of entries) link.hidden = row.hidden;
      });
      const heading = panel.querySelector("h2");
      const tableLabel = word("余额表", "Balances");
      const toggle = button(tableLabel, () => {
        scroll.hidden = !scroll.hidden;
        cards.hidden = !scroll.hidden;
        toggle.textContent = scroll.hidden ? tableLabel : word("返回卡片", "Cards");
        toggle.title = toggle.textContent;
        toggle.setAttribute("aria-label", toggle.textContent);
      }, tableLabel);
      heading.textContent = word("账户活跃度", "Account activity");
      heading.after(toggle);
      scroll.hidden = true;
      tabs.after(cards);
    }
  }

  const events = document.querySelector("[data-event-source]");
  if (events) eventTimeline(events, word, button, icon);
  const documents = document.querySelector("[data-remove] table.documents");
  if (documents) documentDesk(documents, word, button, icon);
  const plan = document.getElementById("renewals")?.parentElement;
  if (plan) planning(plan, word, button);
  const claims = document.querySelector(".claims:has(> .waiting)");
  if (claims) {
    claimStages(claims, word, button);
    for (const body of claims.querySelectorAll("[data-batch]")) {
      const cells = body.rows[0].cells;
      const paid = cells[4].querySelector("[data-n]");
      const advanced = cells[3].querySelector("[data-n]");
      if (!paid || !advanced || paid.dataset.currency !== advanced.dataset.currency ||
          !(Number(advanced.dataset.n) > 0) || !(Number(paid.dataset.n) >= 0)) continue;
      const meter = html("progress");
      meter.max = Number(advanced.dataset.n);
      meter.value = Number(paid.dataset.n);
      meter.setAttribute("aria-label", cells[4].dataset.label);
      cells[4].append(meter);
    }
  }

  const contacts = document.querySelector(".contacts:has(> .person)");
  if (contacts) {
    const people = [...contacts.querySelectorAll(":scope > .person")];
    const bar = filters(people, [all,
      [word("待收", "Receivable"), p => !!p.querySelector(".owes")],
      [word("待还", "Payable"), p => !!p.querySelector(".owed")]]);
    contacts.querySelector("h2").after(bar);
    for (const person of people) {
      const name = person.querySelector("summary b");
      const initials = html("span", "initial", [...name.textContent][0]);
      initials.setAttribute("aria-hidden", "true");
      name.before(initials);
    }
  }

  for (const table of document.querySelectorAll(".journal")) {
    let date;
    for (const row of table.tBodies) {
      const day = row.querySelector(".date")?.textContent;
      if (day && day !== date) row.classList.add("new-day");
      date = day;
    }
  }

  // Reuse each form's native disclosure so the button also works without scripting.
  for (const item of document.querySelectorAll(".subs > .adding, .opening, .loan-entry, .checking > details")) {
    const summary = item.querySelector(":scope > summary");
    if (!summary) continue;
    summary.classList.add("action-summary");
    if (summary.firstChild?.nodeType === Node.TEXT_NODE) summary.firstChild.textContent = summary.firstChild.textContent.replace(/^＋\s*/, "");
    summary.prepend(icon(item.closest(".checking") ? "M4 12l5 5L20 6" : "M5 12h14M12 5v14"));
  }

  if (HTMLElement.prototype.showPopover) suggestions();
  if (!window.HTMLDialogElement?.prototype.showModal) return;
  root.classList.add("has-picker");
  const cal = word("选择日期", "Choose date");
  const dateIcon = "M4 5h16v16H4zM4 10h16M8 3v4m8-4v4";
  const time = document.querySelector(".when input");
  if (time) time.before(button(word("选择月份", "Choose month"), e => open(time, e.currentTarget), icon(dateIcon)));

  function open(field, anchor) {
    const pop = html("dialog", "picker");
    pop.setAttribute("aria-label", field.getAttribute("aria-label") || field.labels?.[0]?.firstChild?.textContent?.trim() || field.name || cal);
    const close = () => pop.close();
    pop.addEventListener("close", () => {
      pop.remove();
      anchor.focus({ preventScroll: true });
    });
    pop.addEventListener("click", e => {
      const r = pop.getBoundingClientRect();
      if (e.target === pop && (e.clientX < r.left || e.clientX > r.right || e.clientY < r.top || e.clientY > r.bottom)) close();
    });
    pop.addEventListener("keydown", e => {
      e.stopPropagation();
      const arrows = { ArrowLeft: -1, ArrowRight: 1, ArrowUp: -1, ArrowDown: 1 };
      if (!Object.hasOwn(arrows, e.key) || !e.target.closest(".options")) return;
      e.preventDefault();
      const items = [...pop.querySelectorAll(".options button")];
      const step = arrows[e.key] * (/Up|Down/.test(e.key) ? Number(pop.dataset.cols) : 1);
      items[items.indexOf(e.target) + step]?.focus();
    });
    function pick(value) {
      close();
      if (field.value === value) return;
      field.value = value;
      for (const type of ["input", "change"]) field.dispatchEvent(new Event(type, { bubbles: true }));
    }
    const optionsGrid = html("div", "options");
    // months can be picked as a range: the first tap is where it starts, the second where it ends
    let from = "";
    function tap(value) {
      if (pop.dataset.range === undefined) return pick(value);
      if (!from) {
        from = value;
        for (const b of optionsGrid.querySelectorAll("button")) b.setAttribute("aria-pressed", String(b.title === value));
        pop.querySelector(".calendar-hint").textContent = word(`从 ${value} 起，再选结束月份`, `From ${value}: now pick the last month`);
        return;
      }
      pick(from <= value ? `${from} - ${value}` : `${value} - ${from}`);
    }
    function choice(text, value, disabled, label = text) {
      const b = button(label, () => tap(value), text);
      b.disabled = disabled;
      b.setAttribute("aria-pressed", String(field.value === value));
      optionsGrid.append(b);
      return b;
    }
    if (field.tagName === "SELECT") {
      pop.dataset.cols = "1";
      for (const o of field.options) {
        if (!o.hidden) choice(o.label, o.value, o.matches(":disabled"));
      }
      pop.append(optionsGrid);
    } else {
      const month = field === time || field.getAttribute("type") === "month";
      pop.dataset.cols = month ? "3" : "7";
      const two = n => String(n).padStart(2, "0");
      const today = root.dataset.today;
      const current = [field.value, field.placeholder, today].find(s => /^\d{4}(-\d\d){0,2}$/.test(s));
      let [year, m = 1] = current.split("-").map(Number);
      const title = html("strong");
      title.setAttribute("aria-live", "polite");
      const move = n => {
        m += month ? 12 * n : n;
        if (m > 12) { m -= 12; year++; }
        if (m < 1) { m += 12; year--; }
        draw();
      };
      const prev = button(word("上一页", "Previous"), () => move(-1), "‹");
      const next = button(word("下一页", "Next"), () => move(1), "›");
      pop.append(html("div", "calendar-head", prev, title, next), optionsGrid);
      function draw() {
        const prefix = String(year).padStart(4, "0") + "-" + two(m);
        title.textContent = month ? year : prefix;
        prev.disabled = year <= 1 && (month || m === 1);
        next.disabled = year >= 9999 && (month || m === 12);
        optionsGrid.replaceChildren();
        if (!month) {
          for (const day of zh ? "一二三四五六日" : "MTWTFSS") optionsGrid.append(html("small", "", day));
        }
        const first = new Date(prefix + "-01T00:00:00Z");
        const [before, after] = month ? [[], []] : aroundMonth(prefix);
        optionsGrid.append(...before);
        const days = month ? 12 : new Date(first.setUTCMonth(m, 0)).getUTCDate();
        const check = field.cloneNode(false);
        for (let i = 1; i <= days; i++) {
          const value = (month ? prefix.slice(0, 4) : prefix) + "-" + two(i);
          check.value = value;
          const b = choice(i + (month && zh ? "月" : ""), value, !check.validity.valid, value);
          if (today.startsWith(value)) b.setAttribute("aria-current", "date");
        }
        optionsGrid.append(...after);
      }
      draw();
      const footer = html("div", "calendar-foot");
      function shortcut(name, value) {
        const test = field.cloneNode(false);
        test.value = value;
        if (test.validity.valid) footer.append(button(name, () => pick(value), name));
      }
      // nearest first: today, then the days before it
      shortcut(month ? word("本月", "This month") : word("今天", "Today"), month ? today.slice(0, 7) : today);
      if (field.closest("form.adding")) {
        const yesterday = new Date(today + "T00:00:00Z");
        yesterday.setUTCDate(yesterday.getUTCDate() - 1);
        shortcut(word("昨天", "Yesterday"), yesterday.toISOString().slice(0, 10));
        yesterday.setUTCDate(yesterday.getUTCDate() - 1);
        shortcut(word("前天", "Two days ago"), yesterday.toISOString().slice(0, 10));
      }
      if (field === time) {
        // the time filter takes more than a month: the one before, a quarter, a year, a range
        const [ty, tm] = today.split("-").map(Number);
        shortcut(word("上月", "Last month"), tm === 1 ? `${ty - 1}-12` : `${ty}-${two(tm - 1)}`);
        shortcut(word("本季度", "This quarter"), `${ty}-Q${Math.ceil(tm / 3)}`);
        shortcut(word("今年", "This year"), String(ty));
        footer.append(button(word("整年", "Whole year"), () => pick(String(year)), word("整年", "Whole year")));
        const range = button(word("选择范围", "Pick a range"), () => {
          const on = pop.toggleAttribute("data-range");
          range.setAttribute("aria-pressed", String(on));
          from = "";
          hint.textContent = on ? word("先选开始月份", "Pick the first month") : "";
          for (const b of optionsGrid.querySelectorAll("button")) b.setAttribute("aria-pressed", String(!on && field.value === b.title));
        }, word("选择范围", "Pick a range"));
        range.setAttribute("aria-pressed", "false");
        footer.append(range);
      }
      // no time at all is a choice of its own, said as what it shows
      if (!field.required) shortcut(field === time ? word("全部时间", "All time") : word("清除", "Clear"), "");
      const hint = html("p", "calendar-hint");
      hint.setAttribute("aria-live", "polite");
      pop.append(footer, hint);
    }
    const cancel = word("取消", "Cancel");
    pop.append(button(cancel, close, cancel));
    document.body.append(pop);
    pop.showModal();
    if (innerWidth > 600) {
      // under the field it sets, where there is one to see, not under the small button beside it
      const rect = (field.offsetParent ? field.closest(".when") || field : anchor).getBoundingClientRect();
      pop.style.left = Math.max(8, Math.min(innerWidth - pop.offsetWidth - 8, rect.left)) + "px";
      pop.style.top = Math.max(8, Math.min(innerHeight - pop.offsetHeight - 8, rect.bottom + 5)) + "px";
    }
    (optionsGrid.querySelector('[aria-pressed=true]:enabled') || optionsGrid.querySelector(":enabled"))?.focus();
  }

  const selector = 'select:not([multiple]):not([size]), input:is([type=date],[type=month]):not([readonly])';
  document.addEventListener("mousedown", e => {
    if (e.button === 0 && e.target.matches(selector)) e.preventDefault();
  }, true);
  document.addEventListener("click", e => {
    const day = e.target.closest(".adding [data-open=days]");
    const field = day ? document.querySelector(".adding input[name=date]") : e.target;
    if (!field?.matches(selector) || field.matches(":disabled")) return;
    e.preventDefault();
    e.stopPropagation();
    open(field, day || field);
  }, true);
  document.addEventListener("keydown", e => {
    if (!e.target.matches(selector) || !(e.key === " " || e.key === "Enter" || (e.altKey && e.key === "ArrowDown"))) return;
    e.preventDefault();
    e.stopPropagation();
    open(e.target, e.target);
  }, true);
}

// Keep the datalists as live data sources, including those updated after choosing a payee.
function suggestions() {
  const box = html("div", "suggestions");
  box.id = "field-suggestions";
  box.setAttribute("role", "listbox");
  box.setAttribute("popover", "manual");
  let field, index;
  function enhance(input) {
    if (!input.matches("input[list]")) return;
    input.dataset.suggestions = input.getAttribute("list");
    input.removeAttribute("list");
    input.autocomplete = "off";
    input.setAttribute("role", "combobox");
    input.setAttribute("aria-autocomplete", "list");
    input.setAttribute("aria-expanded", "false");
    input.setAttribute("aria-controls", box.id);
  }
  document.body.append(box);
  document.querySelectorAll("input[list]").forEach(enhance);
  new MutationObserver(records => {
    for (const record of records) {
      if (record.target === box) continue;
      if (record.type === "attributes") enhance(record.target);
      if (field && record.target.id === field.dataset.suggestions) show(field);
      for (const node of record.addedNodes) {
        if (node.nodeType !== 1 || node === box) continue;
        enhance(node);
        node.querySelectorAll("input[list]").forEach(enhance);
      }
    }
    if (field && (!field.isConnected || !field.dataset.suggestions)) hide();
  }).observe(document.body, { subtree: true, childList: true, attributeFilter: ["list"] });

  function hide() {
    if (!field) return;
    field.setAttribute("aria-expanded", "false");
    field.removeAttribute("aria-activedescendant");
    field = null;
    box.hidePopover();
  }
  function place() {
    if (!field) return;
    const r = field.getBoundingClientRect(), v = window.visualViewport;
    const top = v?.offsetTop || 0, bottom = top + (v?.height || innerHeight);
    if (r.bottom <= top || r.top >= bottom) return hide();
    // Leave the amount keys accessible while choosing a payee or narration.
    const above = (field.closest(".adding.simple .text") && r.top - top >= 170) ||
      (bottom - r.bottom < 170 && r.top - top > bottom - r.bottom);
    const width = Math.min(innerWidth - 16, field.form === form ? r.width : Math.max(r.width, 200));
    box.style.width = width + "px";
    box.style.left = Math.max(8, Math.min(innerWidth - width - 8, r.left)) + "px";
    box.style.maxHeight = Math.min(300, Math.max(0, (above ? r.top - top : bottom - r.bottom) - 14)) + "px";
    box.style.top = (above ? r.top - box.offsetHeight - 6 : r.bottom + 6) + "px";
  }
  function show(input) {
    const source = document.getElementById(input.dataset.suggestions);
    if (!source?.options || input.readOnly || input.disabled || document.activeElement !== input) return hide();
    const q = input.value.trim().toLowerCase();
    const options = [];
    for (const o of source.options) {
      if (!o.value || o.disabled || !o.value.toLowerCase().includes(q)) continue;
      const row = html("div", "", o.value);
      // under a field of the bar the list is as wide as the field: a name too long for it loses its middle, not its last part
      const last = o.value.lastIndexOf(":");
      if (input.form === form && last > 0) {
        row.replaceChildren(html("span", "", o.value.slice(0, last)), html("span", "", o.value.slice(last)));
        row.title = o.value;
      }
      row.id = box.id + "-" + options.length;
      row.setAttribute("role", "option");
      options.push(row);
    }
    if (!options.length || (options.length === 1 && options[0].textContent === input.value && input.form !== form)) return hide();
    field = input;
    box.classList.toggle("of-bar", input.form === form);
    index = -1;
    field.removeAttribute("aria-activedescendant");
    field.setAttribute("aria-expanded", "true");
    box.replaceChildren(...options);
    const parent = field.closest("dialog[open]") || document.body;
    if (box.parentNode !== parent) parent.append(box);
    if (!box.matches(":popover-open")) box.showPopover();
    box.scrollTop = 0;
    place();
  }
  function choose(row) {
    const input = field;
    hide();
    if (!input) return;
    if (input.value === row.textContent && input.form !== form) return;
    input.value = row.textContent;
    for (const type of ["input", "change"]) input.dispatchEvent(new Event(type, { bubbles: true }));
    hide();
  }
  box.addEventListener("mousedown", e => e.preventDefault());
  box.addEventListener("click", e => {
    const row = e.target.closest("[role=option]");
    if (row) choose(row);
  });
  for (const type of ["focusin", "input", "click"]) document.addEventListener(type, e => {
    if (e.target.matches("input[data-suggestions]") && (type !== "click" || field !== e.target)) show(e.target);
  });
  document.addEventListener("focusout", e => { if (e.target === field) hide(); });
  document.addEventListener("keydown", e => {
    if (composing(e) || e.metaKey || e.ctrlKey || !e.target.matches("input[data-suggestions]")) return;
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      if (!field) show(e.target);
      if (!field) return;
      box.children[index]?.removeAttribute("aria-selected");
      const n = box.children.length;
      index = e.key === "ArrowDown" ? (index + 1) % n : (index <= 0 ? n : index) - 1;
      const row = box.children[index];
      row.setAttribute("aria-selected", "true");
      field.setAttribute("aria-activedescendant", row.id);
      row.scrollIntoView({ block: "nearest" });
    } else if (field && e.key === "Enter" && index >= 0) choose(box.children[index]);
    else if (field && e.key === "Escape") hide();
    else return;
    e.preventDefault();
    e.stopPropagation();
  }, true);
  document.addEventListener("scroll", e => { if (e.target !== box) place(); }, true);
  window.visualViewport?.addEventListener("resize", place);
  window.visualViewport?.addEventListener("scroll", place);
}
