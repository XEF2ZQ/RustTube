# Before/after numbers in normal use (no diagnostics, no redirected output): wake-ups
# and processor time of the old and the new build in one mode. Each run gets its own
# throwaway profile, volume 0, and is closed afterwards.
#   .\measure-wakeups.ps1 -Mode audio -Old old\rusttube.exe -New new\rusttube.exe
# Needs libmpv-2.dll next to each rusttube.exe, and python (it writes the test profile).
param([ValidateSet('idle', 'audio', 'video')][string]$Mode, [string]$Old, [string]$New, [int]$Seconds = 7)
$ErrorActionPreference = 'Stop'
Add-Type @'
using System; using System.Runtime.InteropServices;
public class F {
  [DllImport("user32.dll")] public static extern bool ShowWindowAsync(IntPtr h, int c);
  [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr h);
  [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("kernel32.dll")] static extern bool QueryProcessCycleTime(IntPtr p, out ulong c);
  [DllImport("kernel32.dll")] static extern bool QueryThreadCycleTime(IntPtr t, out ulong c);
  [DllImport("kernel32.dll")] static extern IntPtr GetCurrentThread();
  public static double Cycles(IntPtr p) { ulong c; QueryProcessCycleTime(p, out c); return c; }
  // cycles are counted at a fixed rate: find it by keeping this thread busy
  public static double PerMs() {
    ulong a, b; var sw = System.Diagnostics.Stopwatch.StartNew(); QueryThreadCycleTime(GetCurrentThread(), out a);
    while (sw.Elapsed.TotalMilliseconds < 250) { }
    QueryThreadCycleTime(GetCurrentThread(), out b); return (b - a) / sw.Elapsed.TotalMilliseconds;
  }
}
'@
$seed = @'
import sqlite3, sys, json
c = sqlite3.connect(sys.argv[1] + "/rusttube.db")
c.execute("CREATE TABLE IF NOT EXISTS kv (key TEXT PRIMARY KEY, value TEXT NOT NULL)")
c.execute("INSERT INTO kv VALUES ('settings', ?)", [json.dumps(dict(volume=0.0, check_updates=False, default_quality=1080, autoplay_next=False, sponsorblock=False, background_play=True, audio_only=sys.argv[2] == "audio", start_page="history"))])
c.commit()
'@
$perMs = (1..3 | ForEach-Object { [F]::PerMs() } | Measure-Object -Maximum).Maximum
"cycle counter: {0:n0} per ms" -f $perMs
function Snap($id) { $n = 0.0; Get-CimInstance Win32_PerfRawData_PerfProc_Thread -Filter "IDProcess=$id" | ForEach-Object { $n += [double]$_.ContextSwitchesPersec }; $n }
function Measure-State($p, $label) {
    $sw = [Diagnostics.Stopwatch]::StartNew()
    $a = Snap $p.Id; $c0 = [F]::Cycles($p.Handle) / $perMs; $t0 = $sw.Elapsed.TotalSeconds
    Start-Sleep $Seconds
    $c1 = [F]::Cycles($p.Handle) / $perMs; $s = $sw.Elapsed.TotalSeconds - $t0; $b = Snap $p.Id
    '{0,-28} {1,7:n1} ms/s {2,8:n0} wakes/s' -f $label, (($c1 - $c0) / $s), (($b - $a) / $s)
}
foreach ($build in @(@('old', $Old), @('new', $New)) | Where-Object { $_[1] }) {
    $data = Join-Path $env:TEMP ('rusttube-final-' + [guid]::NewGuid().ToString('N').Substring(0, 8)); New-Item -ItemType Directory $data | Out-Null
    $seed | python - $data $Mode
    $env:RUSTTUBE_DATA_DIR = $data; Remove-Item env:STREAMTUBE_PERF -ErrorAction SilentlyContinue
    $sp = @{ FilePath = $build[1]; PassThru = $true }
    if ($Mode -ne 'idle') { $sp.ArgumentList = 'https://www.youtube.com/watch?v=aqz-KE-bpKQ' }
    $p = Start-Process @sp
    try {
        Start-Sleep $(if ($Mode -eq 'idle') { 6 } else { 11 })
        $p.Refresh()
        Measure-State $p "$($build[0]) $Mode visible"
        if ($Mode -ne 'video') {
            [void][F]::ShowWindowAsync($p.MainWindowHandle, 6); Start-Sleep 2
            Measure-State $p "$($build[0]) $Mode minimized=$([F]::IsIconic($p.MainWindowHandle))"
        }
    } finally {
        $p.Refresh()
        if (-not $p.HasExited) { [void][F]::PostMessageW($p.MainWindowHandle, 0x10, [IntPtr]::Zero, [IntPtr]::Zero); if (-not $p.WaitForExit(5000)) { Stop-Process -Id $p.Id -Force } }
        Remove-Item $data -Recurse -Force -ErrorAction SilentlyContinue
    }
}
