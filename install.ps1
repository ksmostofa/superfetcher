# Installs the latest Superfetcher for this user, after checking its checksum.
#   irm https://superfetcher.pages.dev/install.ps1 | iex
$ErrorActionPreference = 'Stop'; $ProgressPreference = 'SilentlyContinue'
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
$arch = if ($env:PROCESSOR_ARCHITECTURE -eq 'ARM64' -or $env:PROCESSOR_ARCHITEW6432 -eq 'ARM64') { 'aarch64' } elseif ([Environment]::Is64BitOperatingSystem) { 'x86_64' } else { 'i686' }
$file = "superfetcher-$arch-pc-windows-msvc.zip"
$from = if ($env:SUPERFETCHER_FROM) { $env:SUPERFETCHER_FROM } else { 'https://github.com/ksmostofa/superfetcher/releases/latest/download' }
$to = "$env:LOCALAPPDATA\Programs\Superfetcher"
$tmp = Join-Path ([IO.Path]::GetTempPath()) ([guid]::NewGuid())
New-Item -ItemType Directory $tmp | Out-Null
Invoke-WebRequest -UseBasicParsing "$from/$file" -OutFile "$tmp\$file"
Invoke-WebRequest -UseBasicParsing "$from/SHA256SUMS" -OutFile "$tmp\SHA256SUMS"
$line = Get-Content "$tmp\SHA256SUMS" | Where-Object { $_ -match " [ *]?$([regex]::Escape($file))$" }
$want = if ($line) { ($line -split ' ')[0] }
if (-not $want -or (Get-FileHash "$tmp\$file" -Algorithm SHA256).Hash -ne $want) { throw 'The download does not match its checksum. Nothing was installed.' }
Expand-Archive "$tmp\$file" "$tmp\out" -Force
New-Item -ItemType Directory -Force $to | Out-Null
Copy-Item "$tmp\out\superfetcher.exe" $to -Force
$path = [Environment]::GetEnvironmentVariable('Path', 'User')
if (";$path;" -notlike "*;$to;*") { [Environment]::SetEnvironmentVariable('Path', ("$path;$to").Trim(';'), 'User'); $env:Path += ";$to" }
& "$to\superfetcher.exe" --version
& "$to\superfetcher.exe" setup
Write-Host "`nOpen it from the Start menu, or run: superfetcher app"
