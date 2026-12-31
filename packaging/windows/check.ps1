# Installs the app as a person would, starts it from there and asks its
# built-in model to write a file, which it allows. Then it removes the app.
#
# Usage: packaging/windows/check.ps1 INSTALLER PICTURE
#
#   PICTURE  where to put a picture of the screen, a .png file
#
# For a machine that is thrown away afterwards: it installs a program and
# types on the keyboard.
param(
  [Parameter(Mandatory)] [string] $Installer,
  [Parameter(Mandatory)] [string] $Picture
)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Windows.Forms, System.Drawing

function Save-Screen {
  $area = [System.Windows.Forms.SystemInformation]::VirtualScreen
  $image = New-Object System.Drawing.Bitmap $area.Width, $area.Height
  [System.Drawing.Graphics]::FromImage($image).CopyFromScreen($area.Location, [System.Drawing.Point]::Empty, $area.Size)
  $image.Save([IO.Path]::GetFullPath($Picture))
}

$setup = Start-Process -Wait -PassThru $Installer '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART'
if ($setup.ExitCode -ne 0) { throw "the installer ended with $($setup.ExitCode)" }
$home_of_app = "$env:LOCALAPPDATA\Programs\Acton AI"
$exe = "$home_of_app\acton-ai-desktop.exe"
if (-not (Test-Path "$env:APPDATA\Microsoft\Windows\Start Menu\Programs\Acton AI.lnk")) {
  throw 'there is no entry in the Start menu'
}
# A program with a window prints nowhere by itself. See src/console.rs.
$printed = & $exe --version | Out-String
if ($printed -notmatch '^acton-ai-desktop \d') { throw "--version printed '$printed'" }

$folder = Join-Path ([IO.Path]::GetTempPath()) ([IO.Path]::GetRandomFileName())
New-Item -ItemType Directory $folder | Out-Null
$app = Start-Process -PassThru $exe "--scripted --workspace `"$folder`""
try {
  foreach ($try in 1..60) {
    $app.Refresh()
    if ($app.HasExited) { throw "the app ended with $($app.ExitCode)" }
    if ($app.MainWindowHandle -ne 0) { break }
    Start-Sleep 1
  }
  if ($app.MainWindowHandle -eq 0) { throw 'no window opened' }
  Start-Sleep 8
  $shell = New-Object -ComObject WScript.Shell
  $shell.AppActivate($app.Id) | Out-Null
  $shell.SendKeys('write proof.txt')
  $shell.SendKeys('{ENTER}')
  # F6 goes to the question and Enter presses its first button. Before the
  # question is there, neither does anything.
  foreach ($try in 1..30) {
    Start-Sleep 2
    $shell.SendKeys('{F6}')
    Start-Sleep 1
    $shell.SendKeys('{ENTER}')
    Start-Sleep 1
    if (Test-Path "$folder\proof.txt") { break }
  }
  Start-Sleep 3
  if (-not (Test-Path "$folder\proof.txt")) { throw 'no tool wrote the file' }
} finally {
  Save-Screen
  if (-not $app.HasExited) {
    $app.CloseMainWindow() | Out-Null
    if (-not $app.WaitForExit(15000)) { $app.Kill() }
  }
}

$gone = Start-Process -Wait -PassThru "$home_of_app\unins000.exe" '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART'
if ($gone.ExitCode -ne 0) { throw "the uninstaller ended with $($gone.ExitCode)" }
if (Test-Path $exe) { throw 'the app is still there after it was removed' }
Write-Output 'the app installs, opens its window, writes a file with a tool, and goes away again'
