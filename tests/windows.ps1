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
'passed'
