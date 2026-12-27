'use strict';
const fs = require('node:fs');
const path = require('node:path');
const {spawnSync} = require('node:child_process');
const {randomUUID} = require('node:crypto');
const {parseReport, targetArgs} = require('../editors/vscode/report');

const input = name => process.env['INPUT_' + name.toUpperCase()] || '';
// Step outputs exist only inside a workflow. Without them the log and exit code still report.
const output = text => process.env.GITHUB_OUTPUT && fs.appendFileSync(process.env.GITHUB_OUTPUT, text);
function enabled(name, fallback) {
    const value = input(name) || fallback;
    if (!['true', 'false'].includes(value)) throw Error('Invalid boolean input for ' + name);
    return value === 'true';
}

// Compiler and build script text can contain lines the runner would obey as commands.
function show(text) {
    if (!text.trim()) return;
    const token = randomUUID();
    console.log('::stop-commands::' + token + '\n' + text.trimEnd() + '\n::' + token + '::');
}

// The same error on several targets is shown once, with all of their names.
function diagnostics(report) {
    const found = new Map();
    for (const row of report.targets) {
        for (const d of row.diagnostics) {
            const text = d.rendered || d.level + ': ' + d.message;
            found.set(text, [...(found.get(text) || []), row.target]);
        }
    }
    return [...found].map(([text, targets]) => targets.join(', ') + '\n' + text.trimEnd() + '\n').join('\n');
}

function run() {
    const targets = input('targets').split(/\s+/).filter(Boolean);
    const parallel = input('parallel') || '1';
    if (!/^[123]$/.test(parallel)) throw Error('Expected parallel between 1 and 3');
    const args = ['offhost', '--json', '--parallel', parallel, ...targetArgs(targets)];
    if (enabled('all-targets', 'false')) args.push('--all-targets');
    if (enabled('locked', 'true')) args.push('--locked');
    const result = spawnSync('cargo', args, {
        cwd: input('working-directory') || '.', encoding: 'utf8', maxBuffer: 64 * 1024 * 1024
    });
    if (result.error) throw result.error;
    show(result.stderr);
    if (!result.stdout.trim()) throw Error('No report. Check cargo offhost --version and the workspace.');
    const {report, outcome} = parseReport(result.stdout, result.status, targets);
    const dir = fs.mkdtempSync(path.join(process.env.RUNNER_TEMP, 'offhost-'));
    const file = path.join(dir, 'report.json');
    fs.writeFileSync(file, result.stdout);
    output('report=' + file + '\noutcome=' + outcome + '\n');
    const lines = report.targets.map(row => row.target + '  ' + row.outcome +
        '  (' + row.checked.length + ' checked, ' + row.diagnostics.length + ' diagnostics)');
    show(diagnostics(report));
    console.log(lines.join('\n'));
    show(report.targets.filter(row => row.reason).map(row => row.target + ': ' + row.reason).join('\n'));
    if (process.env.GITHUB_STEP_SUMMARY)
        fs.appendFileSync(process.env.GITHUB_STEP_SUMMARY, '### Offhost\n\n    ' + lines.join('\n    ') + '\n');
    process.exitCode = result.status;
}
try { run(); } catch (err) {
    output('outcome=unchecked\n');
    console.error('Offhost could not complete. ' + err.message.split('\n')[0]);
    process.exitCode = 2;
}
