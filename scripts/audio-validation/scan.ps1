param([string]$Since)
$s = [datetime]::Parse($Since).ToLocalTime()
$ext = '^\.(wav|pcm|raw|flac|mp3|ogg|opus|m4a|aac|webm)$'
$appDirs = @("$env:LOCALAPPDATA\com.vozvi.desktop", "$env:APPDATA\com.vozvi.desktop")
$shallow = @($env:TEMP, "$env:USERPROFILE\Documents", "$env:USERPROFILE\Desktop", "$env:USERPROFILE\Downloads", "C:\Projects\Vozvi\vozvi-desktop")
$touchedApp = @(); $audio = @()
foreach ($d in $appDirs) { if (Test-Path $d) { $touchedApp += Get-ChildItem $d -Recurse -Force -File -ErrorAction SilentlyContinue | Where-Object { $_.LastWriteTime -gt $s } } }
foreach ($d in $appDirs) { if (Test-Path $d) { $audio += Get-ChildItem $d -Recurse -Force -File -ErrorAction SilentlyContinue | Where-Object { $_.Extension -match $ext -and $_.LastWriteTime -gt $s } } }
foreach ($d in $shallow) { $audio += Get-ChildItem $d -Force -File -ErrorAction SilentlyContinue | Where-Object { $_.Extension -match $ext -and $_.LastWriteTime -gt $s -and $_.Name -ne 'vozvi-h06-tone.wav' } }
"audioTypeFilesWritten=$($audio.Count) appDataFilesTouched=$($touchedApp.Count) appDataBytesTouched=$(($touchedApp | Measure-Object Length -Sum).Sum)"
