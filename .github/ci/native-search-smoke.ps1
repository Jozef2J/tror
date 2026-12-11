$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing
Add-Type @'
using System;
using System.Runtime.InteropServices;
using System.Text;
public static class NativeSearchSmoke {
    public delegate bool EnumProc(IntPtr hwnd, IntPtr param);
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left, Top, Right, Bottom; }
    [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc callback, IntPtr param);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetWindowText(IntPtr hwnd, StringBuilder text, int count);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hwnd, out RECT rect);
    [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] public static extern void mouse_event(uint flags, uint dx, uint dy, uint data, UIntPtr extra);
    [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
    public static IntPtr Find(uint target, bool search) {
        IntPtr result = IntPtr.Zero;
        EnumWindows((hwnd, unused) => {
            uint pid;
            GetWindowThreadProcessId(hwnd, out pid);
            if (pid != target || !IsWindowVisible(hwnd)) return true;
            var title = new StringBuilder(512);
            GetWindowText(hwnd, title, title.Capacity);
            var text = title.ToString();
            bool isSearch = text.StartsWith("Find") || text.StartsWith("Поиск");
            if (text.Contains("TrorPad") && isSearch == search) { result = hwnd; return false; }
            return true;
        }, IntPtr.Zero);
        return result;
    }
}
'@
[NativeSearchSmoke]::SetProcessDPIAware() | Out-Null
$out = Join-Path $PWD 'native-search-smoke'
New-Item -ItemType Directory -Force $out | Out-Null
$sample = Join-Path $env:RUNNER_TEMP 'tror-native-search.txt'
Set-Content $sample 'price price cost'
$stderr = Join-Path $out 'stderr.txt'
$env:RUST_BACKTRACE = '1'
$mesa = Join-Path $env:RUNNER_TEMP 'mesa.7z'
$stage = Join-Path $env:RUNNER_TEMP 'native-search-renderer'
Invoke-WebRequest -Uri 'https://github.com/pal1000/mesa-dist-win/releases/download/26.3.1/mesa3d-26.3.1-release-msvc.7z' -OutFile $mesa
if ((Get-FileHash $mesa -Algorithm SHA256).Hash -ne '64e84cf13d67dd354640bf443ed0445e6a83afd06a5729f0750b3744d633b3f1') { throw 'Mesa checksum mismatch' }
& 7z x $mesa "-o$stage" 'x64/*' -y | Out-Null
if ($LASTEXITCODE -ne 0) { throw 'Mesa extraction failed' }
$testExe = Join-Path $stage 'x64/trorpad.exe'
Copy-Item (Join-Path $PWD 'target/release/trorpad.exe') $testExe
$env:GALLIUM_DRIVER = 'llvmpipe'
$proc = Start-Process -RedirectStandardError $stderr -FilePath $testExe -ArgumentList ('"' + $sample + '"') -PassThru
function Wait-Window([bool]$search) {
    for ($i = 0; $i -lt 80; $i++) {
        $hwnd = [NativeSearchSmoke]::Find($proc.Id, $search)
        if ($hwnd -ne [IntPtr]::Zero) { return $hwnd }
        if ($proc.HasExited) {
            $proc.WaitForExit()
            Get-Content $stderr -ErrorAction SilentlyContinue | Write-Host
            throw "TrorPad exited (code $($proc.ExitCode), waiting for search=$search)."
        }
        Start-Sleep -Milliseconds 250
    }
    throw "Native window not found (search=$search)."
}
function Rect($hwnd) {
    $r = New-Object NativeSearchSmoke+RECT
    if (-not [NativeSearchSmoke]::GetWindowRect($hwnd, [ref]$r)) { throw 'GetWindowRect failed' }
    return $r
}
function Capture($hwnd, [string]$name) {
    $r = Rect $hwnd
    $bmp = [Drawing.Bitmap]::new(($r.Right - $r.Left), ($r.Bottom - $r.Top))
    $g = [Drawing.Graphics]::FromImage($bmp)
    try {
        $g.CopyFromScreen($r.Left, $r.Top, 0, 0, $bmp.Size)
        $bmp.Save((Join-Path $out ($name + '.png')), [Drawing.Imaging.ImageFormat]::Png)
    } finally { $g.Dispose(); $bmp.Dispose() }
}
function Click-Toggle($hwnd, [double]$scale) {
    $r = Rect $hwnd
    [NativeSearchSmoke]::SetForegroundWindow($hwnd) | Out-Null
    [NativeSearchSmoke]::SetCursorPos(($r.Left + [int](19 * $scale)), ($r.Top + [int](27 * $scale))) | Out-Null
    [NativeSearchSmoke]::mouse_event(2, 0, 0, 0, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds 80
    [NativeSearchSmoke]::mouse_event(4, 0, 0, 0, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds 600
}
try {
    $main = Wait-Window $false
    [NativeSearchSmoke]::SetForegroundWindow($main) | Out-Null
    Start-Sleep -Milliseconds 500
    [System.Windows.Forms.SendKeys]::SendWait('^h')
    $find = Wait-Window $true
    Start-Sleep -Milliseconds 700
    $scale = [NativeSearchSmoke]::GetDpiForWindow($find) / 96.0
    if ($scale -le 0) { throw 'Invalid window DPI' }
    $expanded = Rect $find
    Capture $find 'expanded'
    for ($i = 0; $i -lt 3; $i++) {
        Click-Toggle $find $scale
        $collapsed = Rect $find
        if ([Math]::Abs(($expanded.Bottom - $expanded.Top) - ($collapsed.Bottom - $collapsed.Top) - 42*$scale) -gt 4) {
            throw "Unexpected expanded/collapsed height at DPI $scale"
        }
        if ([Math]::Abs($collapsed.Left - $expanded.Left) -gt 2 -or [Math]::Abs($collapsed.Top - $expanded.Top) -gt 2) { throw 'Native window moved while collapsing' }
        Capture $find "collapsed-$i"
        Click-Toggle $find $scale
        $next = Rect $find
        if ([Math]::Abs($next.Left - $expanded.Left) -gt 2 -or [Math]::Abs($next.Top - $expanded.Top) -gt 2 -or [Math]::Abs($next.Bottom - $expanded.Bottom) -gt 2) { throw 'Native window geometry changed across repeated expansion' }
        Capture $find "expanded-$i"
    }
    Write-Host "Native search geometry passed at DPI scale $scale"
} finally {
    if (!$proc.HasExited) { Stop-Process -Id $proc.Id -Force }
}
