const {test} = require('node:test');
const assert = require('node:assert/strict');
const {spawnSync} = require('node:child_process');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const {parseReport, targetArgs} = require('../../editors/vscode/report');
const {activate} = require('../../editors/vscode/extension');
const linux = 'x86_64-unknown-linux-gnu';
const missing = 'offhost-missing-platform';

function fixture(t) {
    const root = fs.mkdtempSync(path.join(os.tmpdir(), 'offhost test '));
    t.after(() => fs.rmSync(root, {recursive: true, force: true, maxRetries: 3}));
    fs.writeFileSync(path.join(root, 'Cargo.toml'),
        '[package]\nname="probe"\nversion="0.1.0"\nedition="2024"\n[workspace]\n');
    fs.mkdirSync(path.join(root, 'src'));
    fs.writeFileSync(path.join(root, 'src/lib.rs'), 'pub const VALUE: u8 = false;\n');
    return root;
}

test('rejects incomplete evidence, bad input and contradictory exit codes', () => {
    const row = {target: linux, outcome: 'passed', checked: [], diagnostics: [], reason: null, reason_code: null};
    const text = () => JSON.stringify({format: 2, targets: [row]});
    assert.throws(() => parseReport(text(), 0));
    row.checked.push('probe lib probe');
    assert.equal(parseReport(text(), 0, [linux, linux]).outcome, 'passed');
    for (const change of [{checked: [null]}, {checked: [' ']}, {target: 123},
        {reason_code: 'incomplete_build'}, {diagnostics: [{level: 'error', message: 'broken'}]}]) {
        const bad = JSON.stringify({format: 2, targets: [{...row, ...change}]});
        assert.throws(() => parseReport(bad, 0));
    }
    const extra = JSON.stringify({format: 2, targets: [row, {...row, target: missing}]});
    assert.throws(() => parseReport(extra, 0, [linux]));
    assert.throws(() => parseReport(text(), 2));
    assert.throws(() => parseReport(text(), 0, [missing]));
    assert.throws(() => targetArgs(['--config']));
    assert.throws(() => parseReport('', 0));
});

test('action preserves failures, missing targets and successes', t => {
    const root = fixture(t);
    function check(targets, status, expected) {
        const file = path.join(root, 'output');
        fs.writeFileSync(file, '');
        const result = spawnSync(process.execPath, [path.resolve(__dirname, '../../scripts/action.cjs')], {
            cwd: root, encoding: 'utf8',
            env: {...process.env, CARGO_NET_OFFLINE: 'true', INPUT_TARGETS: targets,
                INPUT_LOCKED: 'false', 'INPUT_WORKING-DIRECTORY': root, RUNNER_TEMP: root,
                GITHUB_OUTPUT: file, GITHUB_STEP_SUMMARY: path.join(root, 'summary')}
        });
        assert.equal(result.status, status, result.stderr);
        const outputs = fs.readFileSync(file, 'utf8').trim().split('\n');
        assert.equal(outputs[1], 'outcome=' + expected);
        return {log: result.stdout, report: JSON.parse(fs.readFileSync(outputs[0].slice(7), 'utf8'))};
    }
    const {log, report} = check(linux + '\n' + missing, 1, 'failed');
    assert.equal(report.targets[1].outcome, 'unchecked');
    assert.match(log, /error\[E0308\]/);
    assert.match(log, /src.lib\.rs:1/);
    assert.ok(log.includes(report.targets[1].reason));
    // Project text must not be able to issue workflow commands.
    const [, token] = log.match(/^::stop-commands::(\S+)$/m);
    assert.ok(log.indexOf('stop-commands') < log.indexOf('E0308'));
    assert.ok(log.indexOf('E0308') < log.indexOf('\n::' + token + '::'));
    check(missing, 2, 'unchecked');
    fs.writeFileSync(path.join(root, 'src/lib.rs'), 'pub const VALUE: u8 = 1;\n');
    assert.doesNotMatch(check(linux, 0, 'passed').log, /error/);
});

test('action shows why offhost could not start', t => {
    const root = fixture(t);
    fs.writeFileSync(path.join(root, 'Cargo.toml'), 'not toml');
    const file = path.join(root, 'output');
    const result = spawnSync(process.execPath, [path.resolve(__dirname, '../../scripts/action.cjs')], {
        cwd: root, encoding: 'utf8',
        env: {...process.env, INPUT_TARGETS: linux, 'INPUT_WORKING-DIRECTORY': root,
            RUNNER_TEMP: root, GITHUB_OUTPUT: file}
    });
    assert.equal(result.status, 2);
    assert.match(result.stdout, /Cargo\.toml/);
    assert.match(result.stderr, /No report/);
    assert.equal(fs.readFileSync(file, 'utf8'), 'outcome=unchecked\n');
    // Outside a workflow the real reason must still reach the log.
    const env = {...process.env, INPUT_TARGETS: linux, 'INPUT_WORKING-DIRECTORY': root, RUNNER_TEMP: root};
    delete env.GITHUB_OUTPUT;
    const bare = spawnSync(process.execPath, [path.resolve(__dirname, '../../scripts/action.cjs')],
        {cwd: root, encoding: 'utf8', env});
    assert.equal(bare.status, 2);
    assert.match(bare.stderr, /No report/);
});

function editor(root) {
    const commands = {}, files = new Map(), lines = [];
    const api = {
        workspace: {isTrusted: false, workspaceFolders: [{uri: {fsPath: root}, name: 'probe'}],
            getConfiguration: () => ({get: (key, fallback) => key === 'targets' ? [linux] : fallback})},
        window: {createOutputChannel: () => ({clear() {}, show() {}, appendLine: l => lines.push(l)}),
            showErrorMessage: msg => assert.fail(msg + lines.join('\n'))},
        languages: {createDiagnosticCollection: () => files},
        commands: {registerCommand: (name, fn) => {commands[name] = fn;}},
        Diagnostic: class {constructor(range, message) {this.message = message;}},
        Range: class {}, DiagnosticSeverity: {Error: 0, Warning: 1}, Uri: {file: p => p}
    };
    activate({subscriptions: []}, api);
    return {api, commands, files, lines};
}

test('editor uses workspace trust and shows real Cargo diagnostics', async t => {
    const root = fixture(t);
    const {api, commands, files, lines} = editor(root);
    await commands['offhost.check']();
    assert.equal(lines.length, 0);
    api.workspace.isTrusted = true;
    await commands['offhost.check']();
    assert.equal(files.get(path.join(root, 'src/lib.rs'))[0].code, 'E0308');
    commands['offhost.clear']();
    assert.equal(files.size, 0);
});

test('editor finds files when a member of the workspace is open, also through a link', async t => {
    const root = fixture(t);
    fs.writeFileSync(path.join(root, 'Cargo.toml'), '[workspace]\nmembers=["app"]\nresolver="3"\n');
    fs.mkdirSync(path.join(root, 'app'));
    fs.renameSync(path.join(root, 'src'), path.join(root, 'app/src'));
    fs.writeFileSync(path.join(root, 'app/Cargo.toml'),
        '[package]\nname="probe"\nversion="0.1.0"\nedition="2024"\n');
    // The link leads to the whole workspace. On Windows Cargo refuses one that leads to a member,
    // because it does not resolve the folder it starts in. A junction needs no special rights
    // there, and other systems ignore the type.
    const elsewhere = fs.mkdtempSync(path.join(os.tmpdir(), 'offhost link '));
    t.after(() => fs.rmSync(elsewhere, {recursive: true, force: true, maxRetries: 3}));
    const link = path.join(elsewhere, 'link');
    fs.symlinkSync(root, link, 'junction');
    for (const folder of [path.join(root, 'app'), path.join(link, 'app')]) {
        const {api, commands, files} = editor(folder);
        api.workspace.isTrusted = true;
        await commands['offhost.check']();
        assert.deepEqual([...files.keys()], [path.join(folder, 'src/lib.rs')]);
    }
});
