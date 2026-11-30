# CI only (renames system files): starts the Windows programs on a machine without the Visual C++
# Redistributable, as a clean Windows install is, and fails if one can't load (2.6.0 to 2.8.2
# needed MSVCP140.dll, which the installer doesn't bring). -Control names a program that must
# fail to load here, to prove the check sees it.
param([Parameter(Mandatory)][string]$Stage, [string]$Control = '')
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true') { throw 'CI only: this renames files in System32' }
$Stage = (Resolve-Path $Stage).Path
if ($Control) { $Control = (Resolve-Path $Control).Path }

Add-Type -Namespace W -Name K -MemberDefinition @'
[DllImport("kernel32.dll")] public static extern uint SetErrorMode(uint mode);
'@
# No message box for a missing DLL: the process ends with STATUS_DLL_NOT_FOUND instead.
[void][W.K]::SetErrorMode(0x8003)

$sys = "$env:SystemRoot\System32"
$moved = @()
$path = $env:PATH
$tmp = Join-Path $env:RUNNER_TEMP 'clean-pc'
New-Item -ItemType Directory -Force $tmp | Out-Null

# Starts it with nothing but Windows on PATH; its exit code, or 'running' after the wait.
function Start-Clean([string]$exe, [int]$wait) {
  $env:PATH = "$sys;$env:SystemRoot"
  $env:WRAITHGRID_USER_DATA_DIR = Join-Path $tmp ([guid]::NewGuid())
  $env:WRAITHGRID_SERVER_URL = 'http://127.0.0.1:9'
  try {
    $p = [Diagnostics.Process]::Start((New-Object Diagnostics.ProcessStartInfo -Property @{
          FileName = $exe; UseShellExecute = $false; WorkingDirectory = (Split-Path $exe) }))
    if ($p.WaitForExit($wait * 1000)) { return ('0x{0:X8}' -f $p.ExitCode) }
    return 'running'
  } finally {
    if ($p -and -not $p.HasExited) { & "$sys\taskkill.exe" /T /F /PID $p.Id | Out-Null }
    $env:PATH = $path
  }
}

$bad = @()
try {
  foreach ($f in Get-ChildItem "$sys\*" -Include 'msvcp140*.dll', 'vcruntime140*.dll', 'concrt140.dll', 'vcomp140.dll') {
    & "$sys\takeown.exe" /F $f.FullName /A | Out-Null
    & "$sys\icacls.exe" $f.FullName /grant '*S-1-5-32-544:F' | Out-Null
    Rename-Item $f.FullName "$($f.Name).away"
    $moved += $f.FullName
  }
  Write-Host "away: $($moved.Count) Visual C++ runtime files"
  if (Test-Path "$sys\msvcp140.dll") { throw 'msvcp140.dll is still there' }

  if ($Control) {
    $r = Start-Clean $Control 15
    Write-Host "control $Control -> $r"
    if ($r -ne '0xC0000135') { $bad += "the control did not fail to load ($r): this check proves nothing" }
  }
  # The window stays open; the host ends by itself (no WRAITHGRID_HOST), but must load.
  $r = Start-Clean "$Stage\Wraithgrid.exe" 20
  Write-Host "Wraithgrid.exe -> $r"
  if ($r -ne 'running') { $bad += "Wraithgrid.exe did not stay open ($r)" }
  $r = Start-Clean "$Stage\resources\wraithgrid-host.exe" 10
  Write-Host "wraithgrid-host.exe -> $r"
  if ($r -like '0xC*') { $bad += "wraithgrid-host.exe did not load ($r)" }
} finally {
  foreach ($f in $moved) { Rename-Item "$f.away" (Split-Path $f -Leaf) }
}
if ($bad) { $bad | ForEach-Object { Write-Host "::error::$_" }; exit 1 }

# Not taskkill's exit code.
exit 0
