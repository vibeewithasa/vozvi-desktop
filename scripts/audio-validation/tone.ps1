# Plays a generated sine tone (no file, no recording) to ONE chosen output device, without
# changing any Windows audio setting. Used by amplitude.mjs.
#   -Hz / -Amp / -Seconds : tone parameters (amplitude is a fraction of full scale, 16-bit PCM mono)
#   -Device               : start of the device name as Windows reports it (waveOut truncates
#                           names to 31 characters); empty = the Windows default (wave mapper)
#   -Player waveout       : legacy winmm waveOut API (default)
#   -Player mediaplayer   : WPF MediaPlayer (Media Foundation) on the default device, from a
#                           temporary WAV file that is deleted afterwards
param([double]$Hz = 440, [double]$Amp = 0.05, [double]$Seconds = 2, [string]$Device = '', [string]$Player = 'waveout')

$rate = 44100
$n = [int]($rate * $Seconds)
$pcm = New-Object byte[] ($n * 2)
for ($i = 0; $i -lt $n; $i++) {
  $v = [int16][math]::Round([math]::Sin(2 * [math]::PI * $Hz * $i / $rate) * $Amp * 32767)
  [BitConverter]::GetBytes($v).CopyTo($pcm, $i * 2)
}

if ($Player -eq 'mediaplayer') {
  $f = Join-Path $env:TEMP 'vozvi-tone-mp.wav'
  $hdr = New-Object System.IO.MemoryStream
  $w = New-Object System.IO.BinaryWriter($hdr)
  $w.Write([Text.Encoding]::ASCII.GetBytes('RIFF')); $w.Write([int](36 + $pcm.Length)); $w.Write([Text.Encoding]::ASCII.GetBytes('WAVEfmt '))
  $w.Write([int]16); $w.Write([int16]1); $w.Write([int16]1); $w.Write([int]$rate); $w.Write([int]($rate * 2)); $w.Write([int16]2); $w.Write([int16]16)
  $w.Write([Text.Encoding]::ASCII.GetBytes('data')); $w.Write([int]$pcm.Length); $w.Write($pcm); $w.Flush()
  [IO.File]::WriteAllBytes($f, $hdr.ToArray())
  Add-Type -AssemblyName PresentationCore
  $mp = New-Object System.Windows.Media.MediaPlayer
  $mp.Open([uri]$f); $mp.Volume = 1.0; $mp.Play()
  Start-Sleep -Milliseconds ([int]($Seconds * 1000 + 300))
  $mp.Close()
  Remove-Item $f -ErrorAction SilentlyContinue
  return
}

Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class WaveOutTone {
  [StructLayout(LayoutKind.Sequential)] struct WAVEFORMATEX { public ushort tag, channels; public uint rate, avg; public ushort align, bits, cb; }
  [StructLayout(LayoutKind.Sequential)] struct WAVEHDR { public IntPtr data; public uint len, rec; public IntPtr user; public uint flags, loops; public IntPtr next, res; }
  [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Auto)] struct WAVEOUTCAPS { public ushort mid, pid; public uint ver; [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 32)] public string name; public uint formats; public ushort channels, reserved; public uint support; }
  [DllImport("winmm.dll")] static extern int waveOutGetNumDevs();
  [DllImport("winmm.dll", CharSet = CharSet.Auto)] static extern int waveOutGetDevCaps(IntPtr dev, ref WAVEOUTCAPS caps, int size);
  [DllImport("winmm.dll")] static extern int waveOutOpen(out IntPtr h, int dev, ref WAVEFORMATEX f, IntPtr cb, IntPtr inst, int flags);
  [DllImport("winmm.dll")] static extern int waveOutPrepareHeader(IntPtr h, IntPtr hdr, int size);
  [DllImport("winmm.dll")] static extern int waveOutWrite(IntPtr h, IntPtr hdr, int size);
  [DllImport("winmm.dll")] static extern int waveOutUnprepareHeader(IntPtr h, IntPtr hdr, int size);
  [DllImport("winmm.dll")] static extern int waveOutClose(IntPtr h);
  public static int Find(string prefix) {
    if (string.IsNullOrEmpty(prefix)) return -1; // WAVE_MAPPER: the Windows default
    for (int i = 0; i < waveOutGetNumDevs(); i++) {
      var c = new WAVEOUTCAPS();
      waveOutGetDevCaps((IntPtr)i, ref c, Marshal.SizeOf(c));
      if (c.name != null && prefix.StartsWith(c.name, StringComparison.Ordinal)) return i;
      if (c.name != null && c.name.StartsWith(prefix.Length > 31 ? prefix.Substring(0, 31) : prefix, StringComparison.Ordinal)) return i;
    }
    return -2;
  }
  public static int Play(int dev, byte[] pcm, int rate, int ms) {
    var f = new WAVEFORMATEX { tag = 1, channels = 1, rate = (uint)rate, avg = (uint)(rate * 2), align = 2, bits = 16, cb = 0 };
    IntPtr h; int r = waveOutOpen(out h, dev, ref f, IntPtr.Zero, IntPtr.Zero, 0);
    if (r != 0) return r;
    IntPtr buf = Marshal.AllocHGlobal(pcm.Length); Marshal.Copy(pcm, 0, buf, pcm.Length);
    int sz = Marshal.SizeOf(typeof(WAVEHDR)); IntPtr hdr = Marshal.AllocHGlobal(sz);
    Marshal.StructureToPtr(new WAVEHDR { data = buf, len = (uint)pcm.Length }, hdr, false);
    waveOutPrepareHeader(h, hdr, sz); waveOutWrite(h, hdr, sz);
    System.Threading.Thread.Sleep(ms + 200);
    waveOutUnprepareHeader(h, hdr, sz); waveOutClose(h);
    Marshal.FreeHGlobal(hdr); Marshal.FreeHGlobal(buf);
    return 0;
  }
}
'@

$dev = [WaveOutTone]::Find($Device)
if ($dev -eq -2) { Write-Output 'device-not-found'; exit 3 }
$r = [WaveOutTone]::Play($dev, $pcm, $rate, [int]($Seconds * 1000))
if ($r -ne 0) { Write-Output "waveOut-error-$r"; exit 4 }
