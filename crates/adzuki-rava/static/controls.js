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
  const fold = button(word("折叠侧栏", "Toggle sidebar"), () => {
    const compact = root.classList.toggle("compact");
    localStorage.setItem("rava-compact", String(compact));
    fold.setAttribute("aria-expanded", String(!compact));
  }, icon("M12 6l-6 6 6 6m6-12-6 6 6 6"));
  fold.setAttribute("aria-expanded", String(!root.classList.contains("compact")));
  head.before(html("div", "brand", logo, html("strong", "", "Rava"), fold));
  const theme = button(word("切换深浅色", "Toggle theme"), () => {
    root.dataset.theme = getComputedStyle(root).colorScheme === "dark" ? "light" : "dark";
    localStorage.setItem("rava-theme", root.dataset.theme);
  }, icon("M21 12a9 9 0 1 1-9-9 7 7 0 0 0 9 9Z"));
  theme.className = "theme";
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
  if (window.HTMLDialogElement && !document.querySelector("form.adding, .entry-source, .review .foot") && ["overview", "journal", "accounts"].every(k => pages.has(k))) {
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

  // Reuse the current route's icon even on a detail page without a selected nav item.
  const route = form.action.split("/").filter(Boolean).at(-1);
  const mark = pageIcons[route] || pageIcons[document.querySelector(".pages [aria-current]")?.dataset.page];
  if (mark) {
    const emblem = icon(mark);
    emblem.classList.add("page-mark");
    form.querySelector("h1").prepend(emblem);
    for (const state of document.querySelectorAll("main > .nothing, main > .statements, [data-history-problem], .sync .main:only-child p.card, .grid > .nothing, .statements > .nothing")) {
      state.classList.add("empty-state");
      state.prepend(emblem.cloneNode(true));
    }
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
    const update = () => {
      const match = search.value.trim().toLocaleLowerCase();
      for (const row of rows) row.hidden = !row.dataset.name.toLocaleLowerCase().includes(match);
      const shown = rows.filter(row => !row.hidden).length;
      count.textContent = shown ? shown + " / " + rows.length : word("没有匹配项", "No matches");
    };
    payees.closest(".scroll").before(html("div", "payee-search", icon(pageIcons.query), search, count));
    search.addEventListener("input", update);
    update();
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
    function choice(text, value, disabled, label = text) {
      const b = button(label, () => pick(value), text);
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
        const offset = month ? 0 : (first.getUTCDay() + 6) % 7;
        const days = month ? 12 : new Date(first.setUTCMonth(m, 0)).getUTCDate();
        const check = field.cloneNode(false);
        for (let i = 1; i <= days; i++) {
          const value = (month ? prefix.slice(0, 4) : prefix) + "-" + two(i);
          check.value = value;
          const b = choice(i + (month && zh ? "月" : ""), value, !check.validity.valid, value);
          if (i === 1) b.style.gridColumnStart = offset + 1;
          if (today.startsWith(value)) b.setAttribute("aria-current", "date");
        }
      }
      draw();
      const footer = html("div", "calendar-foot");
      function shortcut(name, value) {
        const test = field.cloneNode(false);
        test.value = value;
        if (test.validity.valid) footer.append(button(name, () => pick(value), name));
      }
      if (!field.required) shortcut(word("清除", "Clear"), "");
      if (field.closest("form.adding")) {
        const yesterday = new Date(today + "T00:00:00Z");
        yesterday.setUTCDate(yesterday.getUTCDate() - 1);
        shortcut(word("昨天", "Yesterday"), yesterday.toISOString().slice(0, 10));
        yesterday.setUTCDate(yesterday.getUTCDate() - 1);
        shortcut(word("前天", "Two days ago"), yesterday.toISOString().slice(0, 10));
      }
      shortcut(month ? word("本月", "This month") : word("今天", "Today"), month ? today.slice(0, 7) : today);
      pop.append(footer);
    }
    const cancel = word("取消", "Cancel");
    pop.append(button(cancel, close, cancel));
    document.body.append(pop);
    pop.showModal();
    if (innerWidth > 600) {
      const rect = anchor.getBoundingClientRect();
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
    const above = bottom - r.bottom < 170 && r.top - top > bottom - r.bottom;
    const width = Math.min(innerWidth - 16, Math.max(r.width, 200));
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
      row.id = box.id + "-" + options.length;
      row.setAttribute("role", "option");
      options.push(row);
    }
    if (!options.length || (options.length === 1 && options[0].textContent === input.value && input.form !== form)) return hide();
    field = input;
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
    if (e.target.matches("[role=option]")) choose(e.target);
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
