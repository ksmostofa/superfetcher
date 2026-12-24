# On Windows: the one-line install, then a `superfetcher:` link, as from any browser.
$ErrorActionPreference = 'Stop'; $env:SUPERFETCHER_SILENT = '1'
$d = Join-Path $env:TEMP 'web'; New-Item -ItemType Directory -Force $d | Out-Null
$name = 'superfetcher-x86_64-pc-windows-msvc.zip'
Compress-Archive target\quick\superfetcher.exe "$d\$name" -Force
"$((Get-FileHash "$d\$name").Hash.ToLower())  $name" | Set-Content "$d\SHA256SUMS"
$b = New-Object byte[] 3000000; (New-Object Random).NextBytes($b); [IO.File]::WriteAllBytes("$d\linked.bin", $b)
Start-Process python -ArgumentList '-m','http.server','8125','--bind','127.0.0.1' -WorkingDirectory $d -WindowStyle Hidden; foreach ($i in 1..30) { try { $null = Invoke-WebRequest -UseBasicParsing http://127.0.0.1:8125/SHA256SUMS; break } catch { Start-Sleep 1 } }
$env:SUPERFETCHER_FROM = 'http://127.0.0.1:8125'
Get-Content install.ps1 -Raw | Invoke-Expression
if (-not (Test-Path "$([Environment]::GetFolderPath('Programs'))\Superfetcher.lnk")) { throw 'Not in the Start menu' }
if (-not (Get-Item 'HKCU:\Software\Mozilla\NativeMessagingHosts\com.superfetcher.app')) { throw 'Firefox was not told' }
Start-Process 'superfetcher:http://127.0.0.1:8125/linked.bin'
foreach ($i in 1..40) { if (Test-Path "$HOME\Downloads\linked.bin") { break }; Start-Sleep 1 }
if ((Get-FileHash "$HOME\Downloads\linked.bin").Hash -ne (Get-FileHash "$d\linked.bin").Hash) { throw 'The file is not the same' }
Copy-Item "$d\linked.bin" "$d\copied.bin"
& target\quick\superfetcher.exe set clipboard on
if ($LASTEXITCODE) { throw 'The clipboard could not be watched' }
Set-Clipboard 'only words'; Start-Sleep 2; Set-Clipboard 'http://127.0.0.1:8125/copied.bin'
foreach ($i in 1..30) { if (Test-Path "$HOME\Downloads\copied.bin") { break }; Start-Sleep 1 }
if ((Get-FileHash "$HOME\Downloads\copied.bin").Hash -ne (Get-FileHash "$d\linked.bin").Hash) { throw 'What was copied did not come' }

# The icon near the clock: Windows takes it, and Quit in its menu ends the program.
Stop-Process -Name superfetcher -Force; Start-Sleep 1; Remove-Item Env:SUPERFETCHER_SILENT
$p = Start-Process target\quick\superfetcher.exe -ArgumentList 'app','--no-open' -PassThru -WindowStyle Hidden; Start-Sleep 5
& target\quick\superfetcher.exe set tray on
if ($LASTEXITCODE) { throw 'Windows did not take the icon' }
Add-Type @"
using System; using System.Runtime.InteropServices;
public class Win { [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindowW(string c, string n);
  [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr w, uint m, IntPtr a, IntPtr b); }
"@
$w = [Win]::FindWindowW('SuperfetcherTray', 'SuperfetcherTray'); if ($w -eq [IntPtr]::Zero) { throw 'No window for the icon' }
$null = [Win]::PostMessageW($w, 0x8001, [IntPtr]1, [IntPtr]0x205); Start-Sleep 2
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
$s = [Windows.Forms.Screen]::PrimaryScreen.Bounds; $i = New-Object Drawing.Bitmap $s.Width, $s.Height
try { [Drawing.Graphics]::FromImage($i).CopyFromScreen(0, 0, 0, 0, $i.Size); $i.Save("$PWD\screen-windows.png") } catch { "No picture: $_" }
$null = [Win]::PostMessageW($w, 0x111, [IntPtr]5, [IntPtr]0)
if (-not $p.WaitForExit(15000)) { throw 'Quit did not end it' }
'passed'
