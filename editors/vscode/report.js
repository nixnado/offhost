'use strict';

const isTriple = value => typeof value === 'string' && /^[a-zA-Z0-9][a-zA-Z0-9_.-]*$/.test(value);
const nonempty = value => typeof value === 'string' && value.trim().length > 0;

// Both integrations consume the same CLI contract. Never infer success from silence.
function parseReport(text, code, requested = []) {
    const report = JSON.parse(text);
    if (report?.format !== 2 || !Array.isArray(report.targets) || !report.targets.length)
        throw Error('Expected a nonempty offhost format 2 report');
    const names = new Set();
    let outcome = 'passed';
    for (const row of report.targets) {
        if (!isTriple(row?.target) || names.has(row.target) ||
            !Array.isArray(row.diagnostics) || !Array.isArray(row.checked) || !row.checked.every(nonempty) ||
            !row.diagnostics.every(d => ['warning', 'error'].includes(d?.level) && nonempty(d.message)) ||
            !['passed', 'failed', 'unchecked'].includes(row.outcome))
            throw Error('Invalid offhost target report');
        names.add(row.target);
        if (row.outcome === 'passed' && (!row.checked.length || row.reason !== null ||
            row.reason_code !== null || row.diagnostics.some(d => d.level === 'error')))
            throw Error('Missing or contradictory evidence for a pass');
        if (row.outcome === 'failed' || outcome === 'passed') outcome = row.outcome;
    }
    if ((requested.length && new Set(requested).size !== names.size) || requested.some(t => !names.has(t)) ||
        code !== {passed: 0, failed: 1, unchecked: 2}[outcome])
        throw Error('Target list or exit code disagrees with the report');
    return {report, outcome};
}

function targetArgs(targets) {
    return targets.flatMap(t => {
        if (!isTriple(t))
            throw Error('Expected Rust target triples');
        return ['--target', t];
    });
}
module.exports = {parseReport, targetArgs};
