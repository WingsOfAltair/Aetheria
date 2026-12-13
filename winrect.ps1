Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public class W {
  public struct RECT { public int left, top, right, bottom; }
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr h);
}
'@
$p = Get-Process -Name aetheria -ErrorAction SilentlyContinue | Select-Object -First 1
if ($p) {
  $h = $p.MainWindowHandle
  $wr = New-Object W+RECT
  $cr = New-Object W+RECT
  [void][W]::GetWindowRect($h, [ref]$wr)
  [void][W]::GetClientRect($h, [ref]$cr)
  Write-Output ("window {0}x{1}  client {2}x{3}  dpi {4}" -f ($wr.right-$wr.left), ($wr.bottom-$wr.top), ($cr.right-$cr.left), ($cr.bottom-$cr.top), [W]::GetDpiForWindow($h))
} else { Write-Output "no aetheria process" }
