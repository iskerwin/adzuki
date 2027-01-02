// Browser-only regressions for a locally served build/web. See docs/browser.md.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";

const playwright = createRequire(import.meta.url)(process.env.PLAYWRIGHT_PACKAGE || "playwright");
const [engine = "chromium", port = "5099"] = process.argv.slice(2);
const root = new URL("http://127.0.0.1:" + Number(port));
const browser = await playwright[engine].launch({ executablePath: process.env.BROWSER_PATH });
try {
  const context = await browser.newContext({ baseURL: root.href, locale: "en-US" });
  const page = await context.newPage();
  const errors = [];
  page.on("pageerror", (error) => errors.push(error.message));
  page.setDefaultTimeout(10000);
  const at = (s) => page.locator(s);
  const go = async (path) => {
    const response = await page.goto(path);
    assert.equal(response.status(), 200, path);
  };
  await go("/journal/?time=2026&refund=1");
  const example = page.getByText("Try an example", { exact: true });
  await example.waitFor();
  await page.reload();
  await example.click();
  await at(".journal").waitFor();
  assert.equal(new URL(page.url()).search, "?time=2026");
  if (engine === "chromium") {
    const client = await page.context().newCDPSession(page);
    await client.send("Page.enable");
    await Promise.all([
      page.waitForEvent("framenavigated", (frame) => frame === page.mainFrame()),
      client.send("Page.reload", { ignoreCache: true }),
    ]);
    await at(".journal").waitFor();
    assert.equal(new URL(page.url()).search, "?time=2026");
    await client.detach();
  }
  await page.reload();
  await at(".journal").waitFor();
  assert(await at(".journal tbody").count() > 100);

  const navLinks = () => at(".pages nav a").evaluateAll(links => links.map(a => a.href));
  const desktopLinks = await navLinks();
  await page.setViewportSize({ width: 390, height: 690 });
  const more = at(".dock button");
  await more.waitFor();
  assert(await at(".head .menu").isHidden());
  await page.evaluate(() => window.scrollTo(0, 500));
  await more.click();
  await at(".page-menu .pages").waitFor();
  assert.deepEqual(await navLinks(), desktopLinks);
  assert.equal(await at(".dock [data-page=accounts]").getAttribute("href"),
    await at(".page-menu [data-page=accounts]").getAttribute("href"));
  await at(".menu-title button").click();
  await at("header .pages").waitFor({ state: "attached" });
  assert.equal(await page.evaluate(() => window.scrollY), 500);
  await page.setViewportSize({ width: 1440, height: 844 });
  await page.evaluate(() => window.scrollTo(0, 0));
  await at(".show button[aria-pressed]").last().click();
  await at(".journal input.pick").first().check();
  assert.deepEqual(await page.evaluate(() => {
    const entry = document.createElement("div");
    for (const [expense, currency] of [["9007199254740993.01", "USD"], ["-0.02", "USD"], ["-0.003", "HKD"]]) {
      const line = document.createElement("span");
      Object.assign(line.dataset, { expense, currency });
      entry.append(line);
    }
    return window.netExpenses([entry]);
  }), ["9,007,199,254,740,992.99 USD", "−0.003 HKD"]);
  assert.equal(await at(".pick-lines details").count(), 1);
  await at(".pick-lines summary").click();
  assert(await at(".pick-lines details b").first().isVisible());
  for (const width of [1440, 390, 320]) {
    await page.setViewportSize({ width, height: 844 });
    for (const y of [0, 2500, 0]) {
      await page.evaluate((top) => window.scrollTo(0, top), y);
      const r = await at(".batch").boundingBox();
      assert(r && r.y >= 0 && r.y + r.height <= 844 && r.x + r.width <= width + 1, JSON.stringify(r));
    }
  }
  await page.setViewportSize({ width: 844, height: 390 });
  await at(".pick-head button").first().click();
  await at(".pick-sheet[open]").waitFor();
  await at(".batch input[name=mark]").fill("#checked");
  await Promise.all([page.waitForEvent("load"), at(".batch button.main").click()]);
  await at(".undo").waitFor();
  const undo = await at(".undo").boundingBox(), save = await at(".pick-head").boundingBox();
  assert(undo && save && undo.y >= 0 && undo.y + undo.height <= save.y && save.y + save.height <= 390);
  await Promise.all([page.waitForEvent("load"), at(".undo").click()]);
  await at(".journal").waitFor();
  assert(!await at(".journal").getByText("#checked").count());
  await page.setViewportSize({ width: 390, height: 844 });
  const entry = await at(".journal .date a").first().getAttribute("href");
  await go(entry);
  const fields = at(".entry-fields input"), raw = at(".entry-source textarea");
  await fields.first().waitFor();
  const original = await raw.inputValue();
  assert.match(original, /Lunch/);
  await fields.nth(2).fill("Audit");
  assert.equal(await raw.inputValue(), original.replace("午饭 Lunch", "Audit"));
  await fields.nth(2).press("Control+s");
  await at(".journal").waitFor();
  assert.match(await at(".journal").innerText(), /Audit/);
  await at(".pending").waitFor();
  await Promise.all([page.waitForEvent("load"), at(".undo").click()]);
  await at(".journal").getByText("午饭 Lunch", { exact: true }).first().waitFor();
  await go(entry);
  await at(".switch-entry").click();
  for (const who of ["", '"" ', '"Cafe" ']) {
    const text = '2026-01-01 ! ' + who + '"Tea" #tag ^link  \n  Expenses:Food  5 CNY\n  Assets:Cash\n';
    await raw.fill(text);
    await at(".switch-entry").click();
    await fields.nth(2).fill('Tea "hot" \\');
    assert.equal(await raw.inputValue(), text.replace("Tea", 'Tea \\"hot\\" \\\\'));
    await at(".switch-entry").click();
    await raw.fill(text + '  memo: "keep"\n');
    assert(await at(".switch-entry").isHidden());
  }
  await raw.fill(original);
  await go("/account/Assets:Cash/?account=Expenses:Food:Groceries");
  await page.setViewportSize({ width: 1440, height: 844 });
  const choices = at(".suggestions:popover-open [role=option]");
  const time = at(".when input");
  await time.click();
  assert.equal(await choices.first().innerText(), "2026");
  await Promise.all([page.waitForEvent("load"), choices.first().click()]);
  assert.equal(await at(".bar h1").textContent(), "Assets:Cash");
  assert.equal(await at(".bar input[name=account]").inputValue(), "Expenses:Food:Groceries");
  assert.equal(await at("input[list]").count(), 0);
  const account = at(".bar input[name=account]");
  await account.fill("Checking");
  await account.press("ArrowDown");
  await Promise.all([page.waitForEvent("load"), account.press("Enter")]);
  assert.equal(await at(".bar h1").textContent(), "Assets:Bank:Checking");
  assert.equal(await account.inputValue(), "");
  assert.equal(await time.inputValue(), "2026");
  await page.setViewportSize({ width: 390, height: 690 });
  await at(".filters").click();
  await account.fill("Savings");
  await Promise.all([page.waitForEvent("load"), choices.first().click()]);
  assert.equal(await at(".bar h1").textContent(), "Assets:Bank:Savings");
  await go("/journal/");
  const search = at(".find input[type=search]");
  await search.fill("unsubmitted");
  await at(".find form a.button").click();
  const month = at(".month h2");
  const first = await month.textContent();
  await at(".month .turn a").last().click();
  await page.waitForFunction(title => document.querySelector(".month h2")?.textContent !== title, first);
  await at(".find form a.button").click();
  await month.waitFor({ state: "detached" });
  assert.equal(await search.inputValue(), "unsubmitted");
  // A date range can include opening balances and a later page resets on opening the calendar.
  for (const query of ["time=2026-02", "page=2", "time=2026-01-01"]) {
    await go("/journal/?" + query);
    await at(".find form a.button").click();
    await month.waitFor();
    const snapshot = () => page.evaluate(() => [
      location.search,
      document.querySelector(".journal")?.dataset.total,
      [...document.querySelectorAll(".journal tbody")].map(t => t.dataset.id || t.dataset.entry),
      new FormData(document.querySelector(".find form")).get("time"),
    ]);
    const opened = await snapshot();
    await page.reload();
    await month.waitFor();
    assert.deepEqual(await snapshot(), opened);
  }
  await go("/payees/");
  assert.equal(await at(".frequent button").count(), 0);
  const searchPayees = at(".payee-search input");
  await searchPayees.fill("no-match-17be9");
  assert(await at(".payee-ring").isHidden());
  await searchPayees.fill("");
  await page.setViewportSize({ width: 1440, height: 844 });
  const boardHeights = () => at(".payee-panel, .payee-ranks").evaluateAll(nodes => nodes.map(n => n.offsetHeight));
  const [composition, ranking] = await boardHeights();
  assert(composition > 0 && composition === ranking && ranking < 844);
  const units = at(".payee-tools select");
  // The example can have a single currency. A unit with no postings must clear
  // the previous distribution immediately, even without a search or a tab click.
  const originalCurrency = await units.inputValue();
  await units.evaluate(select => {
    select.add(new Option("TEST", "TEST"));
  });
  await units.selectOption("TEST", { force: true });
  assert.deepEqual(await boardHeights(), [composition, ranking]);
  assert((await at(".payee-ranks h2").textContent()).endsWith("TEST"));
  assert(await at(".payee-ring").isHidden());
  await units.selectOption(originalCurrency, { force: true });
  assert(await at(".payee-ring").isVisible());
  await page.setViewportSize({ width: 390, height: 690 });
  await at(".payee-ranks button").first().click();
  const profile = at(".profile-body:visible");
  await profile.waitFor();
  await profile.locator(".payee-modes button").last().click();
  assert(await profile.locator(".profile-month").count() > 0);
  await profile.locator(".profile-head button").first().click();
  await at(".payee-tools .payee-modes button").last().click();
  assert(await at("table.payees").isVisible());
  await go("/statistics/");
  assert(await at(".distribution progress").count() > 0);
  await at(".activity-heat button").first().click();
  const date = await at(".activity-heat [aria-pressed=true]").getAttribute("title");
  assert((await at(".heat-day a").getAttribute("href")).includes(date.slice(0, 10)));
  await at(".activity-accounts a").first().waitFor();
  await at(".activity .scope-tabs button").last().click();
  assert.equal(await at(".activity .scope-tabs [aria-pressed=true]").count(), 1);
  const monthKey = date.slice(0, 7);
  await go("/statistics/?time=" + monthKey);
  await at(".activity-heat button").first().waitFor();
  assert.equal(await at(".month-grid small").count(), 7);
  assert.equal(await at(".month-grid [data-level]").count(), new Date(Date.UTC(+monthKey.slice(0, 4), +monthKey.slice(5), 0)).getUTCDate());
  assert(await at(".heat-controls").isHidden());
  for (const selector of [".activity-heat [title]", ".usage-bars i"]) {
    const titles = await at(selector).evaluateAll(nodes => nodes.map(node => node.title));
    assert(titles.length && titles.every(title => title.startsWith(monthKey)));
  }
  await page.setViewportSize({ width: 1440, height: 900 });
  await go("/income-statement/");
  for (const width of [1440, 390, 320]) {
    await page.setViewportSize({ width, height: 844 });
    const height = () => at("#chart").evaluate(e => e.offsetHeight);
    const before = await height();
    const views = at("#chart > .tools:first-child > .tabs:first-child button");
    assert.equal(await views.count(), 4);
    for (const tab of await views.all()) {
      await tab.click();
      assert.equal(await height(), before);
    }
    for (const shape of await at(".chart-mode button").all()) {
      await shape.click();
      assert.equal(await height(), before);
    }
  }
  await page.setViewportSize({ width: 1440, height: 900 });
  // A disposable rule in the example ledger, undone before the next page.
  await go("/planning/");
  const addBudget = at(".limits .adding > summary");
  await addBudget.click();
  await at(".limits .adding input[name=account]").waitFor();
  assert(await addBudget.evaluate(el => {
    const field = el.parentElement.querySelector("input[name=account]").getBoundingClientRect();
    const panel = el.closest(".limits").getBoundingClientRect();
    return field.x >= panel.x && field.right <= panel.right + 1 && field.top < innerHeight;
  }));
  await addBudget.click();
  const added = await page.evaluate(() => send("/edit/subscription", {
    do: "new", name: "Calendar check", every: "monthly", amount: "12", currency: "CNY",
    account: "Expenses:Food:Groceries", funding: "Assets:Cash", payee: "",
    date: document.documentElement.dataset.today, trial: "", next: "", entries: [], manual: false, varies: false,
  }));
  assert.equal(added.status, 200, added.error);
  await page.reload();
  await at(".renew-panel").waitFor();
  await at(".renew-units button").filter({ hasText: "CNY" }).click();
  await at(".renew-rank button").filter({ hasText: "Calendar check" }).click();
  assert(await at('.sub[data-name="Calendar check"][open]').isVisible());
  await page.setViewportSize({ width: 320, height: 760 });
  const panelHeight = () => at(".renew-panel").evaluate(e => e.offsetHeight);
  const annualHeight = await panelHeight();
  await at(".renew-panel .tabs button").last().click();
  await at(".renew-days button:enabled").first().click();
  assert(await at(".renew-list button").count());
  assert.equal(await panelHeight(), annualHeight);
  assert(await page.evaluate(() => document.documentElement.scrollWidth <= 320));
  await Promise.all([page.waitForEvent("load"), at(".undo").click()]);
  assert.equal(await at('.sub[data-name="Calendar check"]').count(), 0);
  await page.setViewportSize({ width: 1440, height: 900 });
  await go("/accounts/");
  // Two reminders in the same row, with the first reconciliation form expanded.
  assert(await page.evaluate(() => {
    const fixture = document.createElement("div");
    fixture.className = "accounts faced";
    fixture.style.width = "36rem";
    fixture.innerHTML = '<div class="groups"><div class="group f-blue"></div></div>';
    const group = fixture.querySelector(".group");
    group.innerHTML = '<div class="due-row"><a class="one">Bank</a><button class="reminder">Check</button></div>'.repeat(2);
    group.firstChild.insertAdjacentHTML("beforeend", '<div class="balances" style="height:12rem"></div>');
    document.body.append(fixture);
    const [a, b] = [...group.querySelectorAll(".one")].map(e => e.getBoundingClientRect());
    const badge = group.lastChild.querySelector(".reminder").getBoundingClientRect();
    fixture.remove();
    return a.top === b.top && b.left > a.left && badge.top >= b.top && badge.bottom <= b.bottom;
  }));
  const directory = at(".accounts .groups a.one:visible");
  await directory.first().click();
  await at(".account-peek h3").waitFor();
  await at(".head a.add").click();
  const floating = page.frameLocator(".entry-window");
  await floating.locator("input[name=sum]").fill("12.34");
  // Check the statement while the sheet is open, not only the card after closing.
  const statementY = await page.evaluate(() => {
    scrollTo({ top: 120, behavior: "instant" });
    return scrollY;
  });
  for (const selector of [".further", ".currency", ".paid", ".day"]) {
    await floating.locator(selector).click();
    const sheet = floating.locator("dialog[open]");
    await sheet.waitFor();
    assert(await sheet.evaluate(el => el.contains(document.activeElement)));
    assert.equal(await page.evaluate(() => scrollY), statementY, selector);
    await page.keyboard.press("Escape");
    await sheet.waitFor({ state: "hidden" });
    assert.equal(await page.evaluate(() => scrollY), statementY, selector);
  }
  const handle = at(".entry-grip");
  const corner = await handle.boundingBox();
  await page.mouse.move(corner.x + 24, corner.y + 18);
  await page.mouse.down();
  await page.mouse.move(corner.x + 140, corner.y + 40);
  await page.mouse.up();
  assert((await handle.boundingBox()).x > corner.x + 100);
  await at(".entry-handle button").first().click();
  await directory.nth(1).click();
  await at(".account-peek h3").waitFor();
  assert.equal(await at(".peek-bar a").getAttribute("href"), await directory.nth(1).evaluate(a => a.href));
  assert.equal(new URL(page.url()).pathname, "/accounts/");
  await page.setViewportSize({ width: 390, height: 844 });
  await at(".entry-handle button").nth(1).click();
  assert.equal(await floating.locator("input[name=sum]").inputValue(), "12.34");
  assert.equal(await floating.locator('form.adding a[href$="/import/"]').getAttribute("target"), "_top");
  await floating.locator(".middle > .cells .cell").first().click();
  await floating.locator(".acts .main").click();
  await at(".entry-refresh").waitFor();
  assert.equal(new URL(page.url()).pathname, "/accounts/");
  await at(".account-peek h3").waitFor();
  await at(".peek-bar button").click();
  assert.equal(await at(".account-peek, .entry-window").count(), 0);
  await Promise.all([page.waitForEvent("load"), at(".undo").click()]);
  await go("/add/");
  await at("form.adding.simple").waitFor();
  await page.setViewportSize({ width: 390, height: 690 });
  // The card follows the visible viewport a moment after the window has changed.
  await at("form.adding").evaluate(async form => {
    while (Math.round(form.getBoundingClientRect().bottom) !== 690) await new Promise(requestAnimationFrame);
  });
  // Editing text, adding tags and showing the device keyboard in a sheet must
  // not move the amount or the keypad in the underlying entry.
  const cardPositions = () => at("form.adding").evaluate(form =>
    [".sum", ".text", ".choices", ".keys", ".acts"].map(selector => {
      const r = form.querySelector(selector).getBoundingClientRect();
      return [r.top, r.height];
    }));
  const initialCard = await cardPositions();
  const entryWho = at('.text input[name=payee]');
  await entryWho.fill("Regression");
  assert(await at(".keys").isVisible());
  assert.deepEqual(await cardPositions(), initialCard);
  await entryWho.press("Enter");
  assert(await at('.text input[name=narration]').evaluate(el => el === document.activeElement));
  await at(".further").click();
  await at("#further input[name=marks]").fill("#test");
  await page.evaluate(() => {
    Object.defineProperty(visualViewport, "height", { configurable: true, value: 360 });
    visualViewport.dispatchEvent(new Event("resize"));
  });
  assert.deepEqual(await cardPositions(), initialCard);
  await page.evaluate(() => {
    delete visualViewport.height;
    visualViewport.dispatchEvent(new Event("resize"));
  });
  await at("#further .main.close").click();
  assert.deepEqual(await cardPositions(), initialCard);
  await entryWho.fill("");
  for (const offset of [44, -44]) {
    await page.evaluate(value => {
      Object.defineProperty(visualViewport, "offsetTop", { configurable: true, value });
      visualViewport.dispatchEvent(new Event("scroll"));
    }, offset);
    assert.equal((await at("form.adding").boundingBox()).y, 0);
  }
  await page.setViewportSize({ width: 667, height: 375 });
  await at("form.adding.long").waitFor();
  assert.equal(await at("form.adding").evaluate(form => {
    form.scrollTop = 100;
    window.dispatchEvent(new Event("resize"));
    return form.scrollTop;
  }), 100);
  // A new version that is still being downloaded, or never comes, doesn't keep the opener waiting.
  const updating = await context.newPage();
  await updating.addInitScript(() => { navigator.serviceWorker.register = () => new Promise(() => {}); });
  await updating.goto("/open/");
  await updating.getByRole("heading", { name: "Kept in this browser" }).waitFor({ timeout: 10000 });
  await updating.close();
  await page.context().setOffline(true);
  for (const path of ["/holdings/", "/journal/", "/query/?query_string=SELECT+account%2C+sum(position)+GROUP+BY+account"]) {
    await go(path);
    const links = await at("a[download]").all();
    assert.equal(links.length, path === "/journal/" ? 1 : 2);
    for (const link of links) {
      const [download] = await Promise.all([page.waitForEvent("download"), link.click()]);
      const bytes = readFileSync(await download.path());
      assert(bytes.length > 0);
      assert.match(download.suggestedFilename(), /\.(xlsx|csv|beancount)$/);
      if (download.suggestedFilename().endsWith(".xlsx")) assert.equal(bytes.subarray(0, 2).toString(), "PK");
      else assert.match(bytes.toString(), /Assets:/);
    }
  }
  await at("a[download]").first().evaluate((link) => { link.href = "/overview/"; });
  await at("a[download]").first().click();
  await at(".export-error").waitFor();
  // Insert a configured claims form before the deferred edit handlers run.
  await page.addInitScript(() => document.addEventListener("readystatechange", () => {
    if (location.pathname !== "/claims/" || document.readyState !== "interactive") return;
    const claims = document.createElement("div");
    claims.className = "grid rows claims";
    const rows = ["12.50", "-2.30", "20.25"].map((n, i) => '<tr><td class="take"><input type="checkbox" name="advance" data-currency="' + (i === 2 ? "USD" : "EUR") + '" data-n="' +
      n + '"></td><td>2026-01-01</td><td>Taxi</td><td></td><td></td><td class="sum">' + n + '</td></tr>');
    claims.innerHTML = '<form class="card whole waiting" data-stage="waiting"><h2>Waiting</h2>' +
      '<div class="scroll"><table class="plans stacked"><thead><tr><td class="take"><input data-all type="checkbox"></td>' +
      '<th>Date</th><th>Payee</th><th>Category</th><th>Voucher</th><th>Amount</th></tr></thead><tbody>' + rows.join("") +
      '</tbody></table></div><div class="tools"><button class="main">Claim</button><input name="link" aria-label="Claim" value="reimburse-1">' +
      '<output></output><small class="claim-warning" hidden>One currency</small></div><div class="said"></div></form>' +
      '<section data-stage="settled"><details><summary>Settled 1</summary><div class="scroll"><table>' +
      '<tbody data-batch="done"><tr><th>Done</th><td>2025</td><td>Company</td><td></td><td></td><td></td></tr></tbody></table></div></details></section>';
    document.querySelector("main").prepend(claims);
  }));
  await page.setViewportSize({ width: 320, height: 680 });
  await go("/claims/");
  const pending = at(".claim-picking");
  await pending.locator("[data-all]").check();
  assert(await pending.locator(".main").isDisabled());
  assert(await pending.locator(".claim-warning").isVisible());
  await pending.locator("[name=advance]").last().uncheck();
  assert(await pending.locator(".main").isEnabled());
  assert(await pending.locator(".claim-warning").isHidden());
  assert.equal(await pending.locator("output").textContent(), "10.20 EUR");
  await pending.locator("[name=advance]").nth(1).uncheck();
  await pending.locator("h2 button").click();
  assert.equal(await pending.locator("[name=advance]:visible").count(), 1);
  await at(".claim-stages button").last().click();
  await at(".claim-search input").fill("missing");
  assert(await at("[data-batch=done]").isHidden());
  await at(".claim-stages button").first().click();
  assert.equal(await pending.locator("output").textContent(), "12.50 EUR");
  await pending.locator(".claim-count button").click();
  assert(await pending.locator(".main").isDisabled());
  assert.equal(await pending.locator("[name=advance]:visible").count(), 3);

  // The example has no event directives. A draft must not write to the ledger.
  await page.setViewportSize({ width: 390, height: 844 });
  await go("/events/");
  await at(".event-fields").waitFor();
  assert(await at("[data-event-source]").isHidden());
  const eventFields = at(".event-fields input");
  await eventFields.nth(1).fill("location");
  await eventFields.last().fill('A "quoted" place');
  const eventDay = await eventFields.first().inputValue();
  const draftDirty = at(".event-fields[data-dirty]");
  assert.equal(await draftDirty.count(), 1);
  await page.evaluate(() => Object.defineProperty(navigator, "clipboard", {
    value: { writeText: async value => { window.copiedEvent = value; } },
  }));
  await at(".event-actions button:not(.main)").click();
  assert.equal(await page.evaluate(() => window.copiedEvent), eventDay + ' event "location" "A \\"quoted\\" place"');
  assert.equal(await draftDirty.count(), 0);
  await page.addInitScript(() => document.addEventListener("DOMContentLoaded", () => {
    if (location.pathname !== "/events/") return;
    document.documentElement.dataset.today = "2026-01-01";
    document.querySelector("[data-event-source]").innerHTML =
      '<div data-event="location"><table><tbody><tr data-name="2025-05-01"><td>2025-05-01</td><td>Paris</td></tr>' +
      '<tr data-name="2026-01-01"><td>2026-01-01</td><td>Lyon</td></tr></tbody></table></div>' +
      '<div data-event="work"><table><tbody><tr data-name="2027-03-01"><td>2027-03-01</td><td>Office</td></tr></tbody></table></div>';
  }, { once: true }));
  await go("/events/");
  await at(".event-stream").waitFor();
  assert(await at(".event-top").evaluate(top => top.firstElementChild.offsetHeight === top.lastElementChild.offsetHeight));
  assert.deepEqual(await at(".event-row strong").allTextContents(), ["Lyon", "Office", "Paris"]);
  await at(".event-kinds button").nth(1).click();
  await at(".event-search input").fill("par");
  assert.deepEqual(await at(".event-row strong").allTextContents(), ["Paris"]);
  await at(".event-top > button").click();
  await at("[data-event-source]").waitFor();
  await at(".event-top > button").click();
  assert.equal(await at(".event-search input").inputValue(), "par");

  // The example ledger ships without attachments. Exercise the real enhancement
  // with unsupported formats so the test needs no document server.
  await page.addInitScript(() => document.addEventListener("DOMContentLoaded", () => {
    if (location.pathname !== "/documents/") return;
    const card = document.createElement("div");
    card.dataset.remove = "";
    card.innerHTML = '<div class="scroll"><table class="list documents"><tbody>' +
      '<tr><td>2026-02-10</td><td><a href="/a.zip">a.zip</a></td><td>Assets:A</td><td>#food</td><td class="belongs" data-linked><div>Cafe</div></td></tr>' +
      '<tr><td>2026-01-20</td><td><a href="/b.zip">b.zip</a></td><td>Assets:B</td><td></td><td class="belongs"></td></tr>' +
      '</tbody></table></div>';
    document.querySelector("main").prepend(card);
  }, { once: true }));
  await page.setViewportSize({ width: 1280, height: 800 });
  await go("/documents/");
  const files = at(".paper-list button");
  await files.first().click();
  await at(".paper-panel .unavailable").waitFor();
  await at(".paper-nav button").nth(1).click();
  assert.equal(await at(".inspected a").first().textContent(), "b.zip");
  await at(".paper-filters input").fill("#food");
  assert.equal(await files.count(), 1);
  await page.setViewportSize({ width: 320, height: 640 });
  await files.first().click();
  await at(".paper-sheet[open] .inspected [data-linked]").waitFor();
  // Native PDF previews render large page images inside a scrolling wrapper.
  assert(await at(".paper-view").evaluate(view => {
    view.innerHTML = '<div class="preview-pages"><img width="1343" alt="page"></div>';
    const pages = view.firstChild;
    return pages.clientWidth > 0 && pages.scrollWidth === pages.clientWidth;
  }));
  await page.keyboard.press("Escape");
  await at(".paper-sheet").waitFor({ state: "hidden" });
  assert.equal(await at(".paper-filters input").inputValue(), "#food");
  assert.deepEqual(errors, []);
  console.log(engine + " browser checks passed");
} finally {
  await browser.close();
}
