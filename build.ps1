param([switch]$Test, [switch]$Preview, [switch]$Run)
$ErrorActionPreference = 'Stop'
$oldPath = $env:Path
$oldCargo = $env:CARGO_HOME
$oldRustup = $env:RUSTUP_HOME
Push-Location $PSScriptRoot
try {
    if (Test-Path .tools\cargo\bin\cargo.exe) {
        $env:CARGO_HOME = "$PSScriptRoot\.tools\cargo"
        $env:RUSTUP_HOME = "$PSScriptRoot\.tools\rustup"
        $env:Path = "$env:CARGO_HOME\bin;$PSScriptRoot\.tools\mingw\bin;$env:Path"
    }
    cargo build --locked --release
    if ($LASTEXITCODE) { throw 'Build failed' }
    New-Item -Force -ItemType Directory dist | Out-Null
    Copy-Item -LiteralPath target\release\finalshell-rs.exe -Destination dist\RustShell.exe -Force
    if ((rustc -vV) -match 'host: x86_64-pc-windows-gnu') {
        $loader = Get-ChildItem target\release\build\webview2-com-sys* -Directory | Get-ChildItem -Recurse -Filter WebView2Loader.dll | Where-Object { $_.Directory.Name -eq 'x64' } | Sort-Object LastWriteTime -Descending | Select-Object -First 1
        if (-not $loader) { throw 'Missing x64 WebView2 loader' }
        Copy-Item -LiteralPath $loader.FullName -Destination dist -Force
    }
    Copy-Item ui\vendor\*.LICENSE -Destination dist -Force
    Copy-Item -LiteralPath README.md -Destination dist -Force
    $env:Path = "$PSScriptRoot\dist;$env:Path"
    if ($Test) {
        cargo test --locked --release
        if ($LASTEXITCODE) { throw 'Tests failed' }
    }
    if ($Preview) {
        cargo test --locked --release render_workbench -- --ignored
        if ($LASTEXITCODE) { throw 'Preview failed' }
    }
    if ($Run) { Start-Process -FilePath "$PSScriptRoot\dist\RustShell.exe" }
} finally {
    $env:Path = $oldPath
    $env:CARGO_HOME = $oldCargo
    $env:RUSTUP_HOME = $oldRustup
    Pop-Location
}
