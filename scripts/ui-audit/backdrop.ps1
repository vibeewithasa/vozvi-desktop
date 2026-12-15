# Shows the floating window over a known backdrop and captures the real screen pixels (DWM composition included).
# DevTools screenshots cannot see the native acrylic; this does. Only touches the process whose id is given and its
# own backdrop form, which is closed before the script ends.
#   powershell -NoProfile -ExecutionPolicy Bypass -File backdrop.ps1 -AppPid <pid> -Kind light|dark|photo|text -Out <png>
param(
    [switch]$Inactive,
    [Parameter(Mandatory)][int]$AppPid,
    [Parameter(Mandatory)][ValidateSet('light', 'dark', 'photo', 'text')][string]$Kind,
    [Parameter(Mandatory)][string]$Out,
    [int]$Width = 480,
    [int]$Height = 560
)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
public static class VozviBackdrop {
    [StructLayout(LayoutKind.Sequential)] public struct Rect { public int L, T, R, B; }
    public delegate bool EnumCallback(IntPtr hwnd, IntPtr argument);
    [DllImport("user32.dll")] static extern bool EnumWindows(EnumCallback callback, IntPtr argument);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr hwnd, out int process);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr hwnd);
    [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr hwnd, out Rect rect);
    [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr hwnd, IntPtr after, int x, int y, int w, int h, uint flags);
    [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte scan, uint flags, UIntPtr extra);
    public static List<long[]> Windows(int pid) {
        var found = new List<long[]>();
        EnumWindows((hwnd, data) => {
            int owner; GetWindowThreadProcessId(hwnd, out owner); Rect r;
            if (owner == pid && IsWindowVisible(hwnd) && GetWindowRect(hwnd, out r) && r.R - r.L >= 200 && r.B - r.T >= 200)
                found.Add(new long[] { hwnd.ToInt64(), (long)(r.R - r.L) * (r.B - r.T) });
            return true;
        }, IntPtr.Zero);
        return found;
    }
}
'@
[void][VozviBackdrop]::SetProcessDPIAware()
$screen = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
$form = New-Object System.Windows.Forms.Form
$form.FormBorderStyle = 'None'; $form.StartPosition = 'Manual'; $form.Bounds = $screen; $form.ShowInTaskbar = $false
# Above the app's own main window, otherwise that window is what shows through the transparent floating window.
$form.TopMost = $true

$form.Add_Paint({
    param($sender, $e)
    $g = $e.Graphics; $g.SmoothingMode = 'AntiAlias'; $w = $screen.Width; $h = $screen.Height
    $mono = New-Object System.Drawing.Font('Consolas', 11)
    switch ($Kind) {
        'light' { $g.Clear([System.Drawing.Color]::FromArgb(245, 245, 247)) }
        'dark' { $g.Clear([System.Drawing.Color]::FromArgb(14, 14, 18)) }
        'text' { $g.Clear([System.Drawing.Color]::White) }
        'photo' {
            $rect = New-Object System.Drawing.Rectangle(0, 0, $w, $h)
            $brush = New-Object System.Drawing.Drawing2D.LinearGradientBrush($rect, [System.Drawing.Color]::FromArgb(255, 120, 60), [System.Drawing.Color]::FromArgb(30, 60, 160), 35)
            $g.FillRectangle($brush, $rect)
            $rng = New-Object System.Random 7
            1..40 | ForEach-Object {
                $c = [System.Drawing.Color]::FromArgb(110, $rng.Next(0, 255), $rng.Next(0, 255), $rng.Next(0, 255))
                $g.FillEllipse((New-Object System.Drawing.SolidBrush $c), $rng.Next(0, $w), $rng.Next(0, $h), $rng.Next(80, 420), $rng.Next(80, 420))
            }
        }
    }
    if ($Kind -in 'text', 'light', 'dark') {
        $ink = if ($Kind -eq 'dark') { [System.Drawing.Brushes]::Gainsboro } else { [System.Drawing.Brushes]::Black }
        for ($y = 20; $y -lt $h; $y += 22) {
            $g.DrawString(('function reconcile(ledger, batch) { return ledger.filter((entry) => batch.has(entry.id)); } // line ' + $y).PadRight(220, '.'), $mono, $ink, 10, $y)
        }
    }
})
$form.Show()
for ($i = 0; $i -lt 10; $i++) { [System.Windows.Forms.Application]::DoEvents(); Start-Sleep -Milliseconds 80 }

$all = [VozviBackdrop]::Windows($AppPid) | Sort-Object { $_[1] }
if ($all.Count -eq 0) { $form.Close(); throw 'No window of the process is visible' }
$floating = $all[0][0]
# HWND_TOPMOST = -1, SWP_SHOWWINDOW = 0x40: put the floating window over the middle of the backdrop.
$x = [int](($screen.Width - $Width) / 2); $y = [int](($screen.Height - $Height) / 2)
[void][VozviBackdrop]::SetWindowPos([IntPtr]$floating, [IntPtr](-1), $x, $y, $Width, $Height, 0x40)
if (-not $Inactive) {
    # Windows only lets the foreground process activate windows; a synthetic Alt press lifts that restriction.
    [VozviBackdrop]::keybd_event(0x12, 0, 0, [UIntPtr]::Zero); [VozviBackdrop]::keybd_event(0x12, 0, 2, [UIntPtr]::Zero)
    [void][VozviBackdrop]::SetForegroundWindow([IntPtr]$floating)
}
for ($i = 0; $i -lt 16; $i++) { [System.Windows.Forms.Application]::DoEvents(); Start-Sleep -Milliseconds 80 }

$pad = 40
$bmp = New-Object System.Drawing.Bitmap(($Width + 2 * $pad), ($Height + 2 * $pad))
$gfx = [System.Drawing.Graphics]::FromImage($bmp)
$gfx.CopyFromScreen(($x - $pad), ($y - $pad), 0, 0, $bmp.Size)
$bmp.Save($Out, [System.Drawing.Imaging.ImageFormat]::Png)
$gfx.Dispose(); $bmp.Dispose(); $form.Close(); $form.Dispose()
Write-Output "saved $Out"
