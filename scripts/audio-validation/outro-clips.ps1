# Synthetic clips for the outro-caption evaluation: the caption actually spoken, and ordinary non-technical speech.
param([string]$Out = "$PSScriptRoot\..\..\..\evidence\stt-corpus")
$ErrorActionPreference = "Stop"
Add-Type -AssemblyName System.Speech
New-Item -ItemType Directory -Force $Out | Out-Null
$format = New-Object System.Speech.AudioFormat.SpeechAudioFormatInfo(16000, [System.Speech.AudioFormat.AudioBitsPerSample]::Sixteen, [System.Speech.AudioFormat.AudioChannel]::Mono)
$clips = @(
    @{ id = "es-outro-spoken";  voice = "Microsoft Sabina Desktop"; lang = "es-MX"; say = "Gracias por ver el video" },
    @{ id = "en-outro-spoken";  voice = "Microsoft Zira Desktop";   lang = "en-US"; say = "Thanks for watching" },
    @{ id = "es-chat-plain";    voice = "Microsoft Sabina Desktop"; lang = "es-MX"; say = "Hola, buenos días. Gracias por venir, ¿empezamos con las presentaciones?" },
    @{ id = "en-chat-plain";    voice = "Microsoft Zira Desktop";   lang = "en-US"; say = "Hello, good morning. Thank you for coming, shall we start with introductions?" }
)
foreach ($clip in $clips) {
    $speaker = New-Object System.Speech.Synthesis.SpeechSynthesizer
    $speaker.SelectVoice($clip.voice)
    $speaker.SetOutputToWaveFile("$Out\$($clip.id).wav", $format)
    $speaker.SpeakSsml("<speak version='1.0' xmlns='http://www.w3.org/2001/10/synthesis' xml:lang='$($clip.lang)'>$($clip.say)</speak>")
    $speaker.Dispose()
}
$clips | ForEach-Object { Get-Item "$Out\$($_.id).wav" } | ForEach-Object { "{0} {1:N1}s" -f $_.BaseName, (($_.Length - 46) / 32000) }
