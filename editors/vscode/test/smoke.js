// Inside VS Code: opens a fictional ledger with an unopened account and waits for adzuki's diagnostic.
const fs = require('node:fs');
const path = require('node:path');
const vscode = require('vscode');

async function run() {
  await vscode.workspace.getConfiguration('adzuki').update('path', process.env.ADZUKI, vscode.ConfigurationTarget.Global);
  const file = path.join(process.env.ADZUKI_WORKSPACE, 'main.beancount');
  fs.writeFileSync(
    file,
    '2024-01-01 open Assets:Cash\n2024-01-02 * "Lunch"\n  Expenses:Food  12 CNY\n  Assets:Cash\n',
  );
  const doc = await vscode.workspace.openTextDocument(file);
  await vscode.window.showTextDocument(doc);
  if (doc.languageId !== 'beancount') throw new Error(`language is ${doc.languageId}`);
  const deadline = Date.now() + 30000;
  while (Date.now() < deadline) {
    const ds = vscode.languages.getDiagnostics(doc.uri);
    if (ds.length > 0) {
      console.log(`smoke: line ${ds[0].range.start.line + 1}: ${ds[0].message}`);
      return;
    }
    await new Promise((r) => setTimeout(r, 200));
  }
  throw new Error('no diagnostic from adzuki');
}

module.exports = { run };
