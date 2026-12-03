// Downloads VS Code 1.147.0 (or uses the one VSCODE_PATH names) and runs test/smoke.js in it with this extension:
// adzuki's binary is ADZUKI.
const path = require('node:path');
const { runTests } = require('@vscode/test-electron');

async function main() {
  const root = path.resolve(__dirname, '..');
  const workspace = require('node:fs').mkdtempSync(path.join(require('node:os').tmpdir(), 'adzuki-vscode-'));
  try {
    await runTests({
      version: '1.147.0',
      vscodeExecutablePath: process.env.VSCODE_PATH || undefined,
      extensionDevelopmentPath: root,
      extensionTestsPath: path.join(__dirname, 'smoke.js'),
      launchArgs: [workspace, '--disable-extensions', '--disable-workspace-trust'],
      extensionTestsEnv: { ADZUKI_WORKSPACE: workspace },
    });
  } catch (e) {
    console.error('smoke: failed', e);
    process.exit(1);
  }
}

main();
