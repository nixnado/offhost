'use strict';
const path = require('node:path');
const {execFile} = require('node:child_process');
const {promisify} = require('node:util');
const execute = promisify(execFile);
const {parseReport, targetArgs} = require('./report');

function activate(context, vscode = require('vscode')) {
    const collection = vscode.languages.createDiagnosticCollection('offhost');
    const output = vscode.window.createOutputChannel('Offhost');
    let busy = false;
    async function check() {
        if (!vscode.workspace.isTrusted || busy) return;
        const folders = vscode.workspace.workspaceFolders || [];
        if (!folders.length) return vscode.window.showWarningMessage('Open a Cargo workspace first.');
        const folder = folders.length === 1 ? folders[0] : await vscode.window.showWorkspaceFolderPick();
        if (!folder) return;
        busy = true;
        collection.clear();
        output.clear();
        output.show(true);
        output.appendLine('Checking ' + folder.name);
        try {
            const config = vscode.workspace.getConfiguration('offhost', folder.uri);
            const targets = config.get('targets', []);
            const args = ['offhost', '--json', '--parallel', String(config.get('parallel', 1)),
                ...targetArgs(targets)];
            if (config.get('allTargets', true)) args.push('--all-targets');
            const options = {cwd: folder.uri.fsPath, windowsHide: true, maxBuffer: 64 * 1024 * 1024};
            let result;
            try {
                result = await execute('cargo', args, options);
            } catch (err) {
                if (![1, 2].includes(err.code) || !err.stdout) throw err;
                result = err;
            }
            const {report, outcome} = parseReport(result.stdout, result.code ?? 0, targets);
            const files = new Map();
            for (const row of report.targets) {
                output.appendLine(row.target + '  ' + row.outcome + '  ' + (row.reason || row.checked.join(', ')));
                for (const d of row.diagnostics) {
                    output.appendLine(d.rendered || d.message);
                    if (!d.file || !d.line) continue;
                    const file = path.resolve(folder.uri.fsPath, d.file);
                    const line = d.line - 1;
                    const severity = d.level === 'error' ? vscode.DiagnosticSeverity.Error :
                        vscode.DiagnosticSeverity.Warning;
                    const diagnostic = new vscode.Diagnostic(new vscode.Range(line, 0, line, 1),
                        d.message + ' [' + row.target + ']', severity);
                    diagnostic.source = 'offhost';
                    diagnostic.code = d.code ?? undefined;
                    if (!files.has(file)) files.set(file, []);
                    files.get(file).push(diagnostic);
                }
            }
            for (const [file, diagnostics] of files) collection.set(vscode.Uri.file(file), diagnostics);
            output.appendLine('Overall result: ' + outcome);
            if (report.targets.some(row => row.outcome === 'unchecked'))
                vscode.window.showWarningMessage('Offhost could not check every target. See Offhost output.');
        } catch (err) {
            output.appendLine(err.stderr || err.message);
            vscode.window.showErrorMessage('Offhost check incomplete. See Offhost output.');
        } finally {
            busy = false;
        }
    }
    context.subscriptions.push(collection, output,
        vscode.commands.registerCommand('offhost.check', check),
        vscode.commands.registerCommand('offhost.clear', () => collection.clear()));
}
module.exports = {activate};
