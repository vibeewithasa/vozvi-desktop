# Renders stt-corpus.json to 16 kHz mono WAV files with the installed Windows voices.
param([string]$Out = "$PSScriptRoot\..\..\src-tauri\target\stt-corpus")
$ErrorActionPreference = "Stop"
Add-Type -AssemblyName System.Speech
New-Item -ItemType Directory -Force $Out | Out-Null
$corpus = Get-Content -Raw -Encoding UTF8 "$PSScriptRoot\stt-corpus.json" | ConvertFrom-Json
$format = New-Object System.Speech.AudioFormat.SpeechAudioFormatInfo(16000, [System.Speech.AudioFormat.AudioBitsPerSample]::Sixteen, [System.Speech.AudioFormat.AudioChannel]::Mono)
$voices = @{ es = @("es-MX", "Microsoft Sabina Desktop"); en = @("en-US", "Microsoft Zira Desktop") }
foreach ($item in @($corpus.items) + @($corpus.parts)) {
    if ($item.silence) { continue }
    $text = if ($item.say) { $item.say } else { $item.reference }
    $text = [System.Security.SecurityElement]::Escape($text) -replace '\[(\d+)\]', '<break time="$1ms"/>'
    $language, $voice = $voices[$item.lang]
    $speaker = New-Object System.Speech.Synthesis.SpeechSynthesizer
    $speaker.SelectVoice($voice)
    $speaker.SetOutputToWaveFile("$Out\$($item.id).wav", $format)
    $speaker.SpeakSsml("<speak version='1.0' xmlns='http://www.w3.org/2001/10/synthesis' xml:lang='$language'>$text</speak>")
    $speaker.Dispose()
}
Get-ChildItem $Out -Filter *.wav | ForEach-Object { "{0} {1:N1}s" -f $_.BaseName, (($_.Length - 46) / 32000) }
