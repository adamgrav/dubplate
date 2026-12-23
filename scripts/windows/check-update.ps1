# Update a disposable copy of a packaged app with its own supervisor. Run it on
# a signed-in Windows desktop, because the new app has to show a window.
# With -Fails, the new app cannot start and the previous copy has to come back.
param(
    [Parameter(Mandatory)][string]$Tests,
    [Parameter(Mandatory)][string]$Archive,
    [switch]$Fails
)
$ErrorActionPreference = 'Stop'
$box = Join-Path ([IO.Path]::GetTempPath()) "dubplate-update-$PID"
$root = "$box\Dubplate"
$updates = "$box\Local\Dubplate\Updates"
function Running { Get-Process Dubplate -ErrorAction SilentlyContinue | Where-Object { $_.Path -like "$box\*" } }
New-Item -ItemType Directory "$box\Local" | Out-Null
& "$env:SystemRoot\System32\tar.exe" -xf $Archive -C $box
if ($Fails) {
    # Windows looks beside the app first, so a damaged library stops the new app.
    # The supervisor runs from another folder and is not affected.
    Set-Content "$root\dwmapi.dll" 'damaged'
    $Archive = "$box\broken.zip"
    & "$env:SystemRoot\System32\tar.exe" -a -cf $Archive -C $box Dubplate
    Remove-Item "$root\dwmapi.dll"
    # Skip the error dialog. Programs started from here inherit this.
    Add-Type -Namespace Win -Name Errors -MemberDefinition '[DllImport("kernel32.dll")] public static extern uint SetErrorMode(uint mode);'
    $null = [Win.Errors]::SetErrorMode(0x8003)
}
# Make the installed copy differ, or there would be nothing to update.
$file = [IO.File]::Open("$root\Dubplate.exe", 'Append')
$file.WriteByte(0)
$file.Close()
Set-Content "$root\previous.txt" 'previous'
$env:LOCALAPPDATA = "$box\Local"
$env:DUBPLATE_TEST_ROOT = $root
$env:DUBPLATE_TEST_ZIP = $Archive
try {
    # Wait for this program alone. The updated app outlives it.
    $run = Start-Process $Tests -PassThru -WindowStyle Hidden -ArgumentList '--ignored --exact update::backend::tests::packaged_upgrade'
    $null = $run.Handle
    $run.WaitForExit()
    if ($run.ExitCode) { throw 'The update could not be handed over' }
    $log = "$updates\apply.log"
    $end = (Get-Date).AddSeconds(50)
    do {
        Start-Sleep -Milliseconds 500
        $text = if (Test-Path $log) { Get-Content -Raw $log } else { '' }
        $done = $text -match 'retired previous bundle|rollback restored|rollback failed|nothing changed'
    } until ($done -or (Get-Date) -gt $end)
    Start-Sleep 2
    Write-Output $text
    $old = Test-Path "$root\previous.txt"
    if (-not (Test-Path "$root\Dubplate.exe") -or -not (Test-Path "$root\install.json")) { throw 'The app is incomplete' }
    if ($old -ne [bool]$Fails) { throw "Unexpected copy in place, previous=$old" }
    if (-not $Fails -and -not (Running)) { throw 'The updated app is not running' }
    if ($Fails -and $text -notmatch 'rollback restored') { throw 'The new app started, or no update ran' }
    if ($Fails) { Write-Output 'Verified that the previous copy returned' } else { Write-Output 'Verified update and restart' }
} finally {
    Running | Stop-Process -Force
    Start-Sleep 1
    Remove-Item -Recurse -Force $box -ErrorAction SilentlyContinue
}
