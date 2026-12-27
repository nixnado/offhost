[CmdletBinding()]
param(
    [ValidateSet('build','test','test-real','fmt','lint','check','install','clean','differential','bench','package','help')]
    [string] $Task = 'help'
)
$ErrorActionPreference = 'Stop'

function Invoke-OffhostStep {
    $program, $arguments = $args
    & $program @arguments
    if ($LASTEXITCODE -ne 0) { throw "$($args[0]) failed with exit code $LASTEXITCODE" }
}

function Invoke-OffhostPython {
    foreach ($name in 'py','python','python3') {
        $exe = Get-Command $name -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
        if (!$exe) { continue }
        $prefix = @()
        if ($name -eq 'py') { $prefix = @('-3') }
        # Windows PowerShell turns redirected stderr into an error, which would end the search at
        # the Microsoft Store placeholder.
        & {
            $ErrorActionPreference = 'Continue'
            & $exe.Source @prefix -c 'import sys; sys.exit(sys.version_info.major != 3)' 2>$null
        }
        if ($LASTEXITCODE -eq 0) {
            Invoke-OffhostStep $exe.Source @prefix -B @args
            return
        }
    }
    throw 'Install Python 3 and make py, python or python3 available on PATH.'
}

Push-Location $PSScriptRoot
try {
    switch ($Task) {
        help { 'Tasks: build, test, test-real, fmt, lint, check, install, clean, differential, bench, package' }
        build { Invoke-OffhostStep cargo build --all-targets --locked }
        fmt { Invoke-OffhostStep cargo fmt --all }
        { $_ -in 'lint','check' } {
            Invoke-OffhostStep cargo fmt --all '--' --check
            Invoke-OffhostStep cargo clippy --all-targets --locked '--' -D warnings
        }
        { $_ -in 'test','check' } { Invoke-OffhostStep cargo test --locked }
        check { Invoke-OffhostPython tests/portability/test_compare.py }
        'test-real' { Invoke-OffhostStep cargo test --locked --test cli '--' --ignored }
        install { Invoke-OffhostStep cargo install --path . --locked }
        clean { Invoke-OffhostStep cargo clean }
        differential {
            Invoke-OffhostStep cargo build --locked
            Invoke-OffhostPython tests/portability/compare.py
        }
        bench {
            Invoke-OffhostStep cargo build --locked
            Invoke-OffhostStep cargo fetch --locked --manifest-path tests/portability/Cargo.toml
            Invoke-OffhostPython tests/portability/bench.py
        }
        package { Invoke-OffhostPython scripts/package.py }
    }
} finally {
    Pop-Location
}
