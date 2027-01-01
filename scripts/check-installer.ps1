# Puts the NSIS installer through the updates users actually run, built by
# cargo-packager around a tiny stand-in Conrod.exe (no app build needed):
#   a. the real 1.0.7 installer, silently
#   b. this build over it, with the old Tauri updater's flags
#      (/P /UPDATE /R /ARGS <token>)
#   c. two updates to higher versions, with the new updater's flags (/P /R)
#   d. a silent uninstall
# Every run has a hard timeout, so a hang is a failure naming the step, and
# after each step the install folder, the registry, the Start menu shortcut,
# leftover files from the previous version, the relaunch and the marker files
# in %USERPROFILE%\.conrod are all asserted.
param(
  [string]$OldInstallerUrl = 'https://github.com/24th-Frame-Media/conrod/releases/download/v1.0.7/Conrod-1.0.7-win64-setup.exe'
)

$ErrorActionPreference = 'Stop'
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

$root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$work = Join-Path $root 'pkgcheck'
$instDir = Join-Path $env:LOCALAPPDATA 'Conrod'
$uninstKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Conrod'
$manuKey = 'HKCU:\Software\kapsikkum\Conrod'
$env:CONROD_STUB_LOG = Join-Path $work 'started.txt'

function Fail([string]$Step, [string]$Msg) { throw "FAIL [$Step] $Msg" }

# Run an installer (or the uninstaller) with a hard timeout.
function Invoke-Step([string]$Step, [string]$File, [string[]]$ArgList, [int]$TimeoutSec) {
  Write-Host "== $Step"
  $quoted = @($ArgList | ForEach-Object { if ($_ -match '\s') { "`"$_`"" } else { $_ } })
  $p = Start-Process -FilePath $File -ArgumentList $quoted -PassThru -NoNewWindow
  if (-not $p.WaitForExit($TimeoutSec * 1000)) {
    & taskkill.exe /T /F /PID $p.Id 2>$null | Out-Null
    Fail $Step "timed out after ${TimeoutSec}s (hung waiting for a click?)"
  }
  $p.WaitForExit()
  $p.Refresh()
  # A GUI process's exit code does not always survive Start-Process; the
  # assertions after each step are what judge the outcome.
  if ($null -ne $p.ExitCode -and $p.ExitCode -ne 0) { Fail $Step "exit code $($p.ExitCode)" }
}

function Assert-Installed([string]$Step, [string]$Version) {
  if (-not (Test-Path "$instDir\Conrod.exe")) { Fail $Step "no Conrod.exe in $instDir" }
  if (-not (Test-Path "$instDir\uninstall.exe")) { Fail $Step "no uninstall.exe in $instDir" }
  $reg = Get-ItemProperty $uninstKey -ErrorAction SilentlyContinue
  if (-not $reg) { Fail $Step "no uninstall registry key" }
  if ($reg.DisplayVersion -ne $Version) { Fail $Step "DisplayVersion is '$($reg.DisplayVersion)', expected $Version" }
  if (-not $reg.InstallLocation.Contains($instDir)) { Fail $Step "InstallLocation is '$($reg.InstallLocation)', expected $instDir" }
  $manuItem = Get-Item $manuKey -ErrorAction SilentlyContinue
  $recorded = if ($manuItem) { $manuItem.GetValue('') } else { $null }
  if ($recorded -ne $instDir) { Fail $Step "recorded install dir is '$recorded', expected $instDir" }
  $links = @(Get-ChildItem "$env:APPDATA\Microsoft\Windows\Start Menu\Programs" -Recurse -Filter 'Conrod.lnk' -ErrorAction SilentlyContinue)
  if ($links.Count -ne 1) { Fail $Step "expected exactly one Start menu shortcut, found $($links.Count)" }
}

function Assert-Gone([string]$Step, [string]$Path, [string]$What) {
  if (Test-Path $Path) { Fail $Step "$What still present: $Path" }
}

function Assert-StubLog([string]$Step, [string]$Token) {
  # The stand-in overwrites this file on every relaunch, with the path of the
  # copy that ran and its arguments, so a stale or missing relaunch shows.
  if (-not (Test-Path $env:CONROD_STUB_LOG)) { Fail $Step "stand-in was not relaunched (no log)" }
  $log = Get-Content $env:CONROD_STUB_LOG -Raw
  if (-not $log.Contains($instDir)) { Fail $Step "relaunch did not run the installed copy: $log" }
  if ($Token) {
    if (-not $log.Contains("args=[$Token]")) { Fail $Step "relaunch args not handed on (expected /ARGS $Token): $log" }
  } elseif (-not $log.Contains('args=[]')) {
    Fail $Step "unexpected relaunch args: $log"
  }
}

$markerHashes = @{}
function Assert-Markers([string]$Step) {
  foreach ($path in $markerHashes.Keys) {
    if (-not (Test-Path $path)) { Fail $Step "marker file deleted: $path" }
    $now = (Get-FileHash $path -Algorithm SHA256).Hash
    if ($now -ne $markerHashes[$path]) { Fail $Step "marker file changed: $path" }
  }
}

function Next-Version([string]$V) {
  if ($V -match '^(\d+)\.(\d+)\.(\d+)-([A-Za-z]+)\.(\d+)$') {
    $p = @($Matches[1], $Matches[2], $Matches[3], $Matches[4], ([int]$Matches[5] + 1))
    return "$($p[0]).$($p[1]).$($p[2])-$($p[3]).$($p[4])"
  }
  if ($V -match '^(\d+)\.(\d+)\.(\d+)$') {
    $p = @($Matches[1], $Matches[2], [int]$Matches[3] + 1)
    return "$($p[0]).$($p[1]).$($p[2])"
  }
  throw "cannot derive a higher version from $V"
}

# Stand-in resources, removed again at the end.
$nested = Join-Path $root 'crates\conrod-ui\resources\pkgcheck'

# Cargo.toml holds the base version the installers are built at; the later
# ones are built by bumping it (and Cargo.lock to match) and put back after.
$tomlPath = Join-Path $root 'Cargo.toml'
$lockPath = Join-Path $root 'Cargo.lock'
$origToml = [IO.File]::ReadAllText($tomlPath)
$origLock = [IO.File]::ReadAllText($lockPath)
if ($origToml -notmatch '(?ms)^\[workspace\.package\].*?^version = "([^"]+)"') {
  throw 'no [workspace.package] version in Cargo.toml'
}
$script:curVersion = $Matches[1]
$v1 = $script:curVersion
$v2 = Next-Version $v1
$v3 = Next-Version $v2

function Set-Version([string]$New) {
  $old = 'version = "' + $script:curVersion + '"'
  foreach ($path in @($tomlPath, $lockPath)) {
    $text = [IO.File]::ReadAllText($path)
    if (-not $text.Contains($old)) { throw "expected '$old' in $path" }
    [IO.File]::WriteAllText($path, $text.Replace($old, 'version = "' + $New + '"'))
  }
  $script:curVersion = $New
}

New-Item -ItemType Directory -Force $work, (Join-Path $root 'target\release') | Out-Null

try {
  # The stand-in: writes where it ran and its command line, then exits.
  $stubSrc = Join-Path $work 'stub.cs'
  @'
using System;
using System.IO;
class Stub {
  static void Main(string[] args) {
    string log = Environment.GetEnvironmentVariable("CONROD_STUB_LOG");
    if (string.IsNullOrEmpty(log))
      log = Path.Combine(AppDomain.CurrentDomain.BaseDirectory, "started.txt");
    Directory.CreateDirectory(Path.GetDirectoryName(log));
    File.WriteAllText(log,
      AppDomain.CurrentDomain.BaseDirectory + "Conrod.exe args=[" +
      string.Join(" ", args) + "]\n");
  }
}
'@ | Set-Content $stubSrc -Encoding ASCII
  $csc = "$env:WINDIR\Microsoft.NET\Framework64\v4.0.30319\csc.exe"
  if (-not (Test-Path $csc)) { Fail 'build stand-in' "csc.exe not found at $csc" }
  Write-Host '== build the stand-in Conrod.exe'
  & $csc /nologo /target:winexe "/out:$(Join-Path $root 'target\release\Conrod.exe')" $stubSrc
  if ($LASTEXITCODE -ne 0) { Fail 'build stand-in' "csc.exe exit code $LASTEXITCODE" }

  # cargo-packager around the stand-in, real [package.metadata.packager] and
  # real installer.nsi. A dummy DLL per version goes where release.yml stages
  # the VC++ runtime, so a dropped file is visible after an update.
  function Build-Installer([string]$Version) {
    $step = "build installer $Version"
    Write-Host "== $step"
    Get-ChildItem (Join-Path $root 'target\release') -Filter 'conrod-stub-*.dll' |
      Remove-Item -Force
    Set-Content (Join-Path $root "target\release\conrod-stub-$Version.dll") "stand-in payload for $Version"
    # Folders as ExifTool has them: some hold only another folder, and one is
    # gone in the next version. The uninstaller must leave none of them.
    Remove-Item $nested -Recurse -Force -ErrorAction SilentlyContinue
    foreach ($dir in @('lib\Image\ExifTool', 'lib\File', "only-$Version\deeper")) {
      New-Item -ItemType Directory -Force (Join-Path $nested $dir) | Out-Null
      Set-Content (Join-Path $nested "$dir\file.txt") 'stand-in resource'
    }
    Set-Version $Version
    # Out-Host, or cargo's output comes back as this function's return value.
    & cargo packager --release -f nsis | Out-Host
    if ($LASTEXITCODE -ne 0) { Fail $step "cargo packager exit code $LASTEXITCODE" }
    $built = Get-ChildItem (Join-Path $root 'target\release') -Filter "*${Version}*x64-setup.exe" |
      Select-Object -First 1
    if (-not $built) { Fail $step "cargo packager produced no installer for $Version" }
    $copy = Join-Path $work "setup-$Version.exe"
    Copy-Item $built.FullName $copy -Force
    $stage = Join-Path $work "$Version\Conrod"
    New-Item -ItemType Directory -Path $stage | Out-Null
    Copy-Item (Join-Path $root 'target\release\Conrod.exe') $stage
    & python (Join-Path $PSScriptRoot 'package-windows.py') $copy (Join-Path $work "$Version\portable.zip") | Out-Host
    if ($LASTEXITCODE -ne 0) { Fail $step 'Windows package check failed' }
    return $copy
  }
  $setup1 = Build-Installer $v1
  $setup2 = Build-Installer $v2
  $setup3 = Build-Installer $v3

  # a. The real 1.0.7 installer, silently.
  $oldSetup = Join-Path $work 'Conrod-1.0.7-win64-setup.exe'
  Write-Host "== download the 1.0.7 installer"
  Invoke-WebRequest -Uri $OldInstallerUrl -OutFile $oldSetup -TimeoutSec 600
  Invoke-Step 'a: install 1.0.7 silently' $oldSetup @('/S') 300
  Assert-Installed 'a: install 1.0.7 silently' '1.0.7'
  if (-not (Test-Path "$instDir\resources\exiftool\ExifTool.exe")) {
    Fail 'a: install 1.0.7 silently' '1.0.7 resources missing (the leftover probe for step b)'
  }

  # Marker files in the data folder no installer may touch.
  $dataDir = Join-Path $env:USERPROFILE '.conrod\pkgcheck'
  New-Item -ItemType Directory -Force "$dataDir\sub" | Out-Null
  Set-Content "$dataDir\marker.txt" 'do not delete' -NoNewline
  Set-Content "$dataDir\sub\nested.txt" 'nor this' -NoNewline
  foreach ($f in @("$dataDir\marker.txt", "$dataDir\sub\nested.txt")) {
    $markerHashes[$f] = (Get-FileHash $f -Algorithm SHA256).Hash
  }

  # b. This build over 1.0.7, with the old Tauri updater's flags.
  Remove-Item $env:CONROD_STUB_LOG -Force -ErrorAction SilentlyContinue
  $token = 'relaunched-by-old-updater'
  Invoke-Step "b: update 1.0.7 -> $v1 (/P /UPDATE /R /ARGS)" $setup1 @('/P', '/UPDATE', '/R', '/ARGS', $token) 180
  Assert-Installed "b: update 1.0.7 -> $v1 (/P /UPDATE /R /ARGS)" $v1
  Assert-Gone "b: update 1.0.7 -> $v1 (/P /UPDATE /R /ARGS)" "$instDir\resources\exiftool\ExifTool.exe" 'leftover from 1.0.7'
  if (-not (Test-Path "$instDir\conrod-stub-$v1.dll")) { Fail 'b' "staged DLL for $v1 not installed" }
  if (-not (Test-Path "$instDir\resources\README.txt")) { Fail 'b' 'shipped resources not installed' }
  Assert-StubLog 'b' $token
  Assert-Markers 'b'

  # c. Two updates with the new updater's flags; a dropped DLL each time
  # proves the previous version was uninstalled, not overwritten.
  foreach ($pair in @(@($setup2, $v1, $v2), @($setup3, $v2, $v3))) {
    $setup, $from, $to = $pair
    $step = "c: update $from -> $to (/P /R)"
    Remove-Item $env:CONROD_STUB_LOG -Force -ErrorAction SilentlyContinue
    Invoke-Step $step $setup @('/P', '/R') 180
    Assert-Installed $step $to
    Assert-Gone $step "$instDir\conrod-stub-$from.dll" "leftover from $from"
    if (-not (Test-Path "$instDir\conrod-stub-$to.dll")) { Fail $step "staged DLL for $to not installed" }
    Assert-Gone $step "$instDir\resources\pkgcheck\only-$from" "empty folders from $from"
    if (-not (Test-Path "$instDir\resources\pkgcheck\lib\Image\ExifTool\file.txt")) { Fail $step 'nested resources not installed' }
    Assert-StubLog $step ''
    Assert-Markers $step
  }

  # d. A silent uninstall removes everything it installed, and the empty
  # folders an older version left there. The uninstaller
  # relaunches a copy of itself from a temp folder and the launcher exits at
  # once, so wait for the removal itself, not the process.
  New-Item -ItemType Directory -Force "$instDir\resources\left-by-older\empty" | Out-Null
  Invoke-Step 'd: uninstall silently' "$instDir\uninstall.exe" @('/S') 180
  $deadline = (Get-Date).AddSeconds(120)
  while (((Test-Path $instDir) -or (Test-Path $uninstKey)) -and (Get-Date) -lt $deadline) {
    Start-Sleep -Milliseconds 500
  }
  if (Test-Path $instDir) {
    Write-Host "still in $instDir after the uninstall:"
    Get-ChildItem $instDir -Recurse -Force | ForEach-Object { Write-Host "  $($_.FullName)" }
  }
  Write-Host "uninstall registry key present: $(Test-Path $uninstKey)"
  Assert-Gone 'd: uninstall silently' $instDir 'install folder'
  Assert-Gone 'd: uninstall silently' $uninstKey 'uninstall registry key'
  $links = @(Get-ChildItem "$env:APPDATA\Microsoft\Windows\Start Menu\Programs" -Recurse -Filter 'Conrod.lnk' -ErrorAction SilentlyContinue)
  if ($links.Count -ne 0) { Fail 'd: uninstall silently' "Start menu shortcut left behind: $($links.FullName -join ', ')" }
  Assert-Markers 'd: uninstall silently'

  Write-Host "installer check passed (1.0.7 -> $v1 -> $v2 -> $v3 -> uninstalled)"
} finally {
  [IO.File]::WriteAllText($tomlPath, $origToml)
  [IO.File]::WriteAllText($lockPath, $origLock)
  Remove-Item $nested -Recurse -Force -ErrorAction SilentlyContinue
}
