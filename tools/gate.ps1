# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at http://mozilla.org/MPL/2.0/.
# ---------------------------------------------------------------------------
# gate.ps1 - the one command that says "this tree may leave the machine".
#
# The five checks every release commit in this repo records, in the order
# that fails fastest, as one script:
#
#   1. cargo fmt --check          formatting
#   2. cargo clippy -D warnings   the lints, strict (the Cargo.toml denies
#                                 plus the warns, which -D makes fatal)
#   3. cargo test                 the windowless tests
#   4. cargo build --release      the binary the e2e harness drives
#   5. cargo test --test e2e      the real window: typed input, dialogs,
#                                 pixels, the clipboard, theme, single
#                                 instance (tests/e2e.rs, #[ignore]d: it
#                                 needs a desktop, so the gate runs it
#                                 with --ignored)
#
# Run it by hand (tools/gate.ps1) or let the pre-push hook run it: both
# paths are this script, so there is no "what did the hook do" question.
#
#   -SkipE2E      the fast path: steps 1-4 only. Before a commit, or when
#                 the desktop is in a state the harness cannot drive
#                 (locked - see the plan's rule 12).
#   -Installer    also compile installer\setup.iss (Inno Setup 7, which
#                 must be installed) into
#                 target\release\rusty-notepad-<version>-setup.exe. Not
#                 part of the default gate: it needs a tool the crate
#                 does not, and the install/uninstall cycle is a hand
#                 check - the harness cannot drive an installer. Run it
#                 when cutting a release.
#
# The hook refuses a push when this fails. `git push --no-verify` overrides
# it - that is git's own escape hatch, and it should stay visible rather
# than become a flag here.
#
# The crate and binary names are read from Cargo.toml, so this file is the
# same in every repo that carries it.
# ---------------------------------------------------------------------------

param(
    [switch]$SkipE2E,
    [switch]$Installer
)
$ErrorActionPreference = 'Stop'

$crate = (Select-String -Path Cargo.toml -Pattern '^name = "(.+)"$' | Select-Object -First 1).Matches[0].Groups[1].Value
$exe = "target\release\$crate.exe"
$script:failed = $null

function Step($name, [scriptblock]$body) {
    Write-Host "`n=== $name" -ForegroundColor Cyan
    & $body
    if ($LASTEXITCODE -ne 0) { $script:failed = $name; throw "exit $LASTEXITCODE" }
}

try {
    Step 'cargo fmt --check' { cargo fmt --check }
    Step 'cargo clippy --all-targets -- -D warnings' { cargo clippy --all-targets -- -D warnings }
    Step 'cargo test' { cargo test }
    Step 'cargo build --release' { cargo build --release }
    if (-not $SkipE2E) {
        Step 'e2e harness (the real window)' { cargo test --test e2e -- --ignored --nocapture }
    } else {
        Write-Host "`n(e2e skipped: -SkipE2E)"
    }
} catch {
    Write-Host "`nGATE FAILED at: $script:failed" -ForegroundColor Red
    Write-Host "Nothing was pushed. Fix and re-run; git push --no-verify overrides."
    exit 1
}

$setup = $null
if ($Installer) {
    Write-Host "`n=== installer (Inno Setup)" -ForegroundColor Cyan
    $iscc = Join-Path $env:LOCALAPPDATA 'Programs\Inno Setup 7\ISCC.exe'
    if (-not (Test-Path $iscc)) {
        Write-Host "`nGATE FAILED at: installer (Inno Setup 7 not found at $iscc)" -ForegroundColor Red
        exit 1
    }
    & $iscc installer\setup.iss | Select-Object -Last 2 | ForEach-Object { Write-Host "  $_" }
    if ($LASTEXITCODE -ne 0) { Write-Host "`nGATE FAILED at: installer" -ForegroundColor Red; exit 1 }
    $setup = (Get-ChildItem target\release\rusty-notepad-*-setup.exe | Sort-Object LastWriteTime | Select-Object -Last 1)
}

$size = [int]((Get-Item $exe).Length / 1024)
Write-Host "`nGATE PASSED - $size KiB release binary." -ForegroundColor Green
if ($setup) {
    $ssize = [int]($setup.Length / 1024)
    Write-Host "             + $($setup.Name) ($ssize KiB)." -ForegroundColor Green
}
exit 0
