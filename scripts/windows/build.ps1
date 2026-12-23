# Build the release programs on Windows with Rust and the Visual Studio C++
# tools. They need no runtime download and contain no local folder names.
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
Set-Location $root
$env:CARGO_ENCODED_RUSTFLAGS = @(
    '-Ctarget-feature=+crt-static'
    "--remap-path-prefix=$env:USERPROFILE=~"
    "--remap-path-prefix=$root=dubplate"
) -join [char]0x1f
# Build them separately so the installer leaves out what only the app needs.
foreach ($package in 'dubplate-desktop', 'dubplate-setup') {
    cargo build --locked --profile packaged --target-dir target -p $package
    if ($LASTEXITCODE) { exit $LASTEXITCODE }
}
Write-Output "Built $root\target\packaged\dubplate-desktop.exe and dubplate-setup.exe"
