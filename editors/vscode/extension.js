// Starts `adzuki lsp` for Beancount files.
const vscode = require('vscode');
const { LanguageClient } = require('vscode-languageclient/node');

let client;

async function activate(context) {
  const config = vscode.workspace.getConfiguration('adzuki');
  const command = config.get('path') || 'adzuki';
  const ledger = config.get('ledger');
  client = new LanguageClient(
    'adzuki',
    'adzuki',
    { command, args: ['lsp'] },
    {
      documentSelector: [{ language: 'beancount' }],
      initializationOptions: ledger ? { ledger } : {},
    },
  );
  context.subscriptions.push(client);
  await client.start();
}

function deactivate() {
  return client?.stop();
}

module.exports = { activate, deactivate };
