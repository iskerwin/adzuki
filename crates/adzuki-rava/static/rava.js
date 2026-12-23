// Folds accounts, and applies a new conversion as soon as it is chosen. The pages work without it.
"use strict";

const KEY = "rava-folded";
const folded = new Set(JSON.parse(localStorage.getItem(KEY) ?? "[]"));

// hides the rows under a folded account
function show(tbody) {
  let under = Infinity;
  for (const row of tbody.rows) {
    const depth = Number(row.dataset.depth);
    if (depth <= under) under = Infinity;
    row.hidden = depth > under;
    if (!row.hidden && "parent" in row.dataset && folded.has(row.dataset.account)) under = depth;
  }
}

for (const row of document.querySelectorAll("tr[data-parent]")) {
  const { account } = row.dataset;
  const button = document.createElement("button");
  button.type = "button";
  button.setAttribute("aria-label", account);
  button.setAttribute("aria-expanded", String(!folded.has(account)));
  button.addEventListener("click", () => {
    if (!folded.delete(account)) folded.add(account);
    localStorage.setItem(KEY, JSON.stringify([...folded]));
    button.setAttribute("aria-expanded", String(!folded.has(account)));
    show(row.parentElement);
  });
  row.cells[0].prepend(button);
}
document.querySelectorAll("tbody").forEach(show);

const form = document.querySelector("form");
form?.elements.conversion.addEventListener("change", () => form.requestSubmit());
