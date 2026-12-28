# The part of remote.sh that runs on the Windows PC.
param(
    [Parameter(Mandatory)][ValidateSet('test', 'build', 'check')][string]$Action,
    [string]$Version
)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$base = "$env:USERPROFILE\dubplate-dev"
# Leave the PC usable for whoever is at it. Child processes inherit this.
(Get-Process -Id $PID).PriorityClass = 'BelowNormal'
$env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH"
$env:CARGO_TERM_COLOR = 'never'
$env:CARGO_BUILD_JOBS = '8'
Set-Location "$base\src"

function Cargo-Run([string]$Arguments) {
    # Windows PowerShell treats progress on stderr as an error, so merge it in cmd.
    cmd /c "cargo $Arguments 2>&1"
    if ($LASTEXITCODE) { Write-Output "FAILED: cargo $Arguments"; $script:failed = $true }
}

# Run a script on the signed-in desktop, which an SSH session cannot reach.
function Desktop-Run([string]$Command) {
    $name = "dubplate-test-$PID-$(Get-Random)"
    $file = "$base\$name"
    Set-Content "$file.ps1" @"
Set-Location '$base\src'
& { try { $Command } catch { "THROWN: `$_" } } *>&1 | Out-File -Encoding utf8 '$file.txt'
Set-Content '$file.done' 'done'
"@
    $act = New-ScheduledTaskAction -Execute powershell.exe -Argument "-NoProfile -WindowStyle Hidden -ExecutionPolicy Bypass -File $file.ps1"
    $who = New-ScheduledTaskPrincipal -UserId "$env:COMPUTERNAME\$env:USERNAME" -LogonType Interactive
    try {
        $null = Register-ScheduledTask -TaskName $name -Action $act -Principal $who -Force
        Start-ScheduledTask $name
        for ($i = 0; $i -lt 180 -and -not (Test-Path "$file.done"); $i++) { Start-Sleep -Milliseconds 500 }
        if (Test-Path "$file.done") { Get-Content "$file.txt" } else { 'THROWN: timed out' }
    } finally {
        Stop-ScheduledTask $name -ErrorAction SilentlyContinue
        Unregister-ScheduledTask $name -Confirm:$false -ErrorAction SilentlyContinue
        Remove-Item "$file.*" -ErrorAction SilentlyContinue
    }
}

$failed = $false
$packages = '-p dubplate-engine -p dubplate-desktop -p dubplate-setup'
if ($Action -eq 'test') {
    $env:DUBPLATE_FFMPEG = "$base\media"
    Cargo-Run "clippy --locked $packages --all-targets -- -D warnings"
    Cargo-Run "test --locked $packages --no-fail-fast"
}
if ($Action -eq 'build') {
    cmd /c "powershell -NoProfile -ExecutionPolicy Bypass -File scripts\windows\build.ps1 2>&1"
    if ($LASTEXITCODE) { $failed = $true }
}
if ($Action -eq 'check') {
    $zip = "$base\packages\Dubplate-$Version-Windows-x64.zip"
    $box = "$base\zipcheck"
    Remove-Item -Recurse -Force $box -ErrorAction SilentlyContinue
    $null = New-Item -ItemType Directory $box
    & "$env:SystemRoot\System32\tar.exe" -xf $zip -C $box
    $app = Start-Process "$box\Dubplate\Dubplate.exe" -ArgumentList '--self-check' -WorkingDirectory $env:TEMP -Wait -PassThru -NoNewWindow -RedirectStandardOutput "$box\out.txt" -RedirectStandardError "$box\err.txt"
    Get-Content "$box\out.txt", "$box\err.txt"
    if ($app.ExitCode) { Write-Output "FAILED: self-check exited with $($app.ExitCode)"; $failed = $true }
    Remove-Item -Recurse -Force $box

    # The update has to open a window, so this account must be signed in.
    if (-not (Get-Process explorer -IncludeUserName -ErrorAction SilentlyContinue | Where-Object UserName -like "*\$env:USERNAME")) {
        Write-Output "SKIPPED: sign in to the PC as $env:USERNAME, then check the update again"
        exit 3
    }
    Cargo-Run 'test --locked -p dubplate-desktop --no-run'
    $tests = (Get-ChildItem target\debug\deps\dubplate_desktop-*.exe | Sort-Object LastWriteTime | Select-Object -Last 1).FullName
    foreach ($case in @('', 'Verified update and restart'), @('-Fails', 'Verified that the previous copy returned')) {
        $text = Desktop-Run ".\scripts\windows\check-update.ps1 -Tests '$tests' -Archive '$zip' $($case[0])" | Out-String
        Write-Output $text
        if ($text -notmatch $case[1]) { Write-Output "FAILED: check-update $($case[0])"; $failed = $true }
    }
}
if ($failed) { exit 1 }
Write-Output "Finished $Action"
