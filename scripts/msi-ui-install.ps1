<#
.SYNOPSIS
Installs the Windows MSI through its own dialogs, driven through their windows.

.DESCRIPTION
Starts `msiexec /i <msi> /l*v <log>` with the full UI, chooses Just for me (-Scope user)
or For all users (-Scope machine) in ScopeDlg, presses the Install button that the choice
shows, waits for ExitDlg and presses Finish. Exits with msiexec's exit code, or 1 when a
dialog does not appear in time (msiexec is then stopped and a screenshot saved; the
message names the controls that were shown). With -Expect refuse, the other scope has a
copy: the choice must show its Install button disabled and the note that says to remove
that copy first; it then presses Cancel and Finish, and exits with 0 when msiexec ends
cancelled (1602). The dialogs' controls are found and pressed by msi-dialogs.ps1 (UI
Automation shows them all as panes). It installs for real: scripts/test-msi-install.py
runs it only on a disposable machine (--disposable-machine), and it needs an interactive
desktop and an elevated administrator for -Scope machine (no UAC prompt can be answered).
Windows PowerShell 5.1.
#>
param(
  [Parameter(Mandatory)] [string]$Msi,
  [Parameter(Mandatory)] [ValidateSet('user', 'machine')] [string]$Scope,
  [Parameter(Mandatory)] [string]$Log,
  [Parameter(Mandatory)] [string]$Screenshot,
  [ValidateSet('install', 'refuse')] [string]$Expect = 'install',
  [int]$TimeoutSeconds = 300
)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
. (Join-Path $PSScriptRoot 'msi-dialogs.ps1')

function Save-Screenshot {
  try {
    $bounds = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
    $bitmap = New-Object System.Drawing.Bitmap $bounds.Width, $bounds.Height
    $graphics = [System.Drawing.Graphics]::FromImage($bitmap)
    $graphics.CopyFromScreen($bounds.Location, [System.Drawing.Point]::Empty, $bounds.Size)
    $bitmap.Save($Screenshot, [System.Drawing.Imaging.ImageFormat]::Png)
    $graphics.Dispose(); $bitmap.Dispose()
  } catch { Write-Warning "No screenshot: $_" }
}

# Presses Finish in the closing dialog and returns its texts once msiexec has ended.
function Close-Setup {
  $finish = Wait-DialogControl $process button '^Finish$' $TimeoutSeconds
  $texts = @([MidnightMsiTest.Dialogs]::Texts($finish.Dialog))
  if ($Expect -eq 'install') { Save-Screenshot }
  [MidnightMsiTest.Dialogs]::Press($finish)
  if (-not $process.WaitForExit($TimeoutSeconds * 1000)) { throw 'msiexec did not end after Finish' }
  , $texts
}

$process = Start-Process -FilePath (Join-Path ([Environment]::SystemDirectory) 'msiexec.exe') `
  -ArgumentList @('/i', "`"$Msi`"", '/l*v', "`"$Log`"") -PassThru
try {
  $choice = if ($Scope -eq 'user') { '^Just for me' } else { '^For all users' }
  $option = Wait-DialogControl $process radio $choice $TimeoutSeconds
  Write-Output "ScopeDlg: choosing '$($option.Text)'"
  [MidnightMsiTest.Dialogs]::Press($option)
  Wait-DialogChecked $option
  if ($Expect -eq 'refuse') {
    # One scope at a time: the other scope has a copy, so this choice cannot install.
    $note = Wait-DialogControl $process text 'Remove it in Settings > Apps > Installed apps' $TimeoutSeconds
    Write-Output "ScopeDlg: $($note.Text)"
    if (Get-DialogControl $process.Id button '^Install$') {
      throw "The $Scope choice can install although the other scope has a copy"
    }
    if (-not (Get-DialogControl $process.Id button '^Install$' $false)) {
      throw "ScopeDlg shows no disabled Install button ($(Get-DialogReport $process.Id))"
    }
    Write-Output 'ScopeDlg: the Install button is disabled'
    Save-Screenshot
    [MidnightMsiTest.Dialogs]::Press((Wait-DialogControl $process button '^Cancel$' $TimeoutSeconds))
    $texts = Close-Setup
    Write-Output ("Closing dialog: " + ($texts -join ' | '))
    if (-not ($texts -match 'cancelled')) { throw 'The closing dialog is not the cancellation dialog' }
    if ($process.ExitCode -ne 1602) { throw "msiexec ended with $($process.ExitCode), not 1602 (cancelled)" }
    Write-Output 'msiexec ended cancelled (1602)'
    exit 0
  }
  [MidnightMsiTest.Dialogs]::Press((Wait-DialogControl $process button '^Install$' $TimeoutSeconds))
  Write-Output 'ScopeDlg: Install pressed'
  $texts = Close-Setup
  Write-Output ("Closing dialog: " + ($texts -join ' | '))
  if (-not ($texts -match 'has finished')) { throw 'The closing dialog is not the success dialog' }
  Write-Output "msiexec ended with $($process.ExitCode)"
  exit $process.ExitCode
} catch {
  Write-Output "UI installation failed: $_"
  Save-Screenshot
  if (-not $process.HasExited) { Stop-Process -Id $process.Id -Force }
  exit 1
}
