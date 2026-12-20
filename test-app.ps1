<#
  test-app.ps1 - Kiem thu nhanh Sidebar Widgets tren may Windows that.
  Cach chay (PowerShell, trong thu muc co SidebarWidgets.exe):
      powershell -ExecutionPolicy Bypass -File .\test-app.ps1
  Tuy chon:
      -ExePath  "C:\duong\dan\SidebarWidgets.exe"   (mac dinh: tim trong thu muc script, roi %LocalAppData%\Programs\SidebarWidgets)
      -Seconds  15                                   (thoi gian do RAM/CPU)
      -KillLeftovers                                 (neu co tien trinh sot lai thi tu dong dung chung)
  Ket qua in ra man hinh va luu vao test-report.txt. Script KHONG sua/xoa gi cua app.
#>
param(
  [string]$ExePath = "",
  [int]$Seconds = 15,
  [switch]$KillLeftovers
)
$ErrorActionPreference = "Stop"
$report = New-Object System.Collections.Generic.List[string]
function Say([string]$t, [string]$c = "Gray") { Write-Host $t -ForegroundColor $c; $report.Add($t) }
$fails = 0; $warns = 0
function Pass([string]$t) { Say "  [PASS] $t" "Green" }
function Fail([string]$t) { $script:fails++; Say "  [FAIL] $t" "Red" }
function Warn([string]$t) { $script:warns++; Say "  [WARN] $t" "Yellow" }

# ---------- 0. Tim tep chay ----------
if (-not $ExePath) {
  $cands = @(
    (Join-Path $PSScriptRoot "SidebarWidgets.exe"),
    (Join-Path $PSScriptRoot "SidebarWidgetsApp.exe"),
    (Join-Path $env:LOCALAPPDATA "Programs\SidebarWidgets\SidebarWidgets.exe")
  )
  foreach ($c in $cands) { if (Test-Path $c) { $ExePath = $c; break } }
}
if (-not $ExePath -or -not (Test-Path $ExePath)) { Say "Khong tim thay SidebarWidgets.exe. Dung -ExePath de chi duong dan." "Red"; exit 2 }
$ExePath = (Resolve-Path $ExePath).Path
$procName = [IO.Path]::GetFileNameWithoutExtension($ExePath)
Say "=== KIEM THU SIDEBAR WIDGETS ===" "Cyan"
Say "Tep: $ExePath"
Say ("Windows: " + [Environment]::OSVersion.Version + "   CPU luong: " + [Environment]::ProcessorCount)
Say ("Ngay gio: " + (Get-Date -Format "yyyy-MM-dd HH:mm:ss"))

$dataDir = Join-Path $env:LOCALAPPDATA "LeftSidebarWidgets"

function Get-AppProcs {
  # tien trinh cua app + trinh duyet con do app mo (nhan dien qua thu muc ho so cua app)
  $main = @(Get-Process -Name $procName -ErrorAction SilentlyContinue)
  $kids = @()
  try {
    $kids = @(Get-CimInstance Win32_Process -ErrorAction Stop | Where-Object {
      $_.CommandLine -and $_.CommandLine -match [regex]::Escape("LeftSidebarWidgets") -and $_.Name -match "msedge|chrome|coccoc|browser|msedgewebview2"
    })
  } catch {}
  return @{ Main = $main; Kids = $kids }
}

# ---------- 1. Khong chay san ----------
$pre = Get-AppProcs
if ($pre.Main.Count -gt 0) {
  Say "App dang chay san. Dang gui lenh dong de bat dau tu trang thai sach..." "Yellow"
  & $ExePath /quit | Out-Null
  $t0 = Get-Date
  while ((Get-Process -Name $procName -ErrorAction SilentlyContinue) -and ((Get-Date) - $t0).TotalSeconds -lt 10) { Start-Sleep -Milliseconds 300 }
  if (Get-Process -Name $procName -ErrorAction SilentlyContinue) { Say "Khong dong duoc ban dang chay. Hay thoat app bang khay he thong roi chay lai script." "Red"; exit 2 }
}

# ---------- 2. Mo app ----------
Say "`n[1] Mo app (che do /background, app doi ~6 giay roi moi gan hinh nen vao desktop)" "Cyan"
$sw = [Diagnostics.Stopwatch]::StartNew()
$p = Start-Process -FilePath $ExePath -ArgumentList "/background" -PassThru
Start-Sleep -Seconds 8
$p.Refresh()
if ($p.HasExited) { Fail ("App thoat ngay sau khi mo (ma thoat " + $p.ExitCode + "). Xem app.log: " + (Join-Path $dataDir "app.log")) }
else { Pass ("App dang chay (PID " + $p.Id + ")") }

# ---------- 3. Kiem tra cac cua so/widget ----------
Say "`n[2] Kiem tra cua so da tao" "Cyan"
Add-Type @"
using System; using System.Runtime.InteropServices;
public static class W32 {
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern IntPtr FindWindowW(string cls, string title);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
}
"@
function Check-Win([string]$cls, [string]$label, [bool]$mustVisible) {
  $h = [W32]::FindWindowW($cls, $null)
  if ($h -eq [IntPtr]::Zero) { Warn "$label ($cls): khong thay (co the dang tat trong cai dat)"; return }
  $vis = [W32]::IsWindowVisible($h)
  $r = New-Object W32+RECT; [void][W32]::GetWindowRect($h, [ref]$r)
  $sz = "{0}x{1}" -f ($r.R - $r.L), ($r.B - $r.T)
  if ($mustVisible -and -not $vis) { Fail "$label ($cls): co nhung dang an ($sz)" } else { Pass "$label ($cls): co, kich thuoc $sz, hien=$vis" }
}
Check-Win "LeftSidebarWidgetsHost"   "Cua so chu an (khay he thong + timer, khong bao gio hien)" $false
Check-Win "LeftSidebar4KWallpaperHost" "Cua so hinh nen (chi co khi da chon hinh nen va dung Media Foundation)" $false
if (Test-Path (Join-Path $dataDir "settings.ini")) { Pass "settings.ini da duoc tao" } else { Warn "Chua thay settings.ini" }
Say "  (Luu y: script khong nhin duoc hinh anh. Do muot cua video nen phai tu xem bang mat.)" "DarkGray"

# ---------- 4. Do RAM/CPU ----------
Say "`n[3] Do RAM va CPU trong $Seconds giay (moi 1 giay)" "Cyan"
$cores = [Environment]::ProcessorCount
$samples = @()
$prev = @{}
for ($i = 0; $i -lt $Seconds; $i++) {
  $a = Get-AppProcs
  $all = @($a.Main) + @($a.Kids | ForEach-Object { Get-Process -Id $_.ProcessId -ErrorAction SilentlyContinue })
  $all = @($all | Where-Object { $_ })
  $ramMain = 0.0; $ramKids = 0.0; $cpuSec = 0.0
  foreach ($x in $all) {
    $isMain = ($x.ProcessName -eq $procName)
    $ws = $x.WorkingSet64 / 1MB
    if ($isMain) { $ramMain += $ws } else { $ramKids += $ws }
    $tot = $x.TotalProcessorTime.TotalSeconds
    if ($prev.ContainsKey($x.Id)) { $cpuSec += [math]::Max(0, $tot - $prev[$x.Id]) }
    $prev[$x.Id] = $tot
  }
  if ($i -gt 0) { $samples += [pscustomobject]@{ Main = $ramMain; Kids = $ramKids; Cpu = 100.0 * $cpuSec / $cores } }
  Start-Sleep -Seconds 1
}
if ($samples.Count -gt 0) {
  $maxMain = ($samples | Measure-Object Main -Maximum).Maximum
  $maxTot  = ($samples | ForEach-Object { $_.Main + $_.Kids } | Measure-Object -Maximum).Maximum
  $avgCpu  = ($samples | Measure-Object Cpu -Average).Average
  $maxCpu  = ($samples | Measure-Object Cpu -Maximum).Maximum
  Say ("  RAM app chinh (dinh): {0:N1} MB" -f $maxMain)
  Say ("  RAM tong gom trinh duyet con (dinh): {0:N1} MB   (muc tieu <= 150 MB)" -f $maxTot)
  Say ("  CPU trung binh: {0:N1}%   dinh: {1:N1}%  (tren toan bo {2} luong)" -f $avgCpu, $maxCpu, $cores)
  if ($maxTot -le 150) { Pass "RAM tong <= 150 MB" } elseif ($maxMain -le 150) { Warn ("RAM app chinh dat nhung tong vuot 150 MB ({0:N0} MB): thuong do video/web nhung" -f $maxTot) } else { Fail ("RAM app chinh vuot 150 MB ({0:N0} MB)" -f $maxMain) }
  if ($avgCpu -le 5) { Pass "CPU trung binh <= 5%" } elseif ($avgCpu -le 15) { Warn "CPU trung binh hoi cao" } else { Fail "CPU trung binh cao (> 15%)" }
}

# ---------- 5. Kiem tra nhat ky ----------
Say "`n[4] Nhat ky app.log (cac dong co loi)" "Cyan"
$log = Join-Path $dataDir "app.log"
if (Test-Path $log) {
  $bad = @(Get-Content $log -Tail 200 -ErrorAction SilentlyContinue | Where-Object { $_ -match "(?i)error|fail|loi|crash|exception" })
  if ($bad.Count -eq 0) { Pass "Khong co dong loi nao trong 200 dong cuoi" } else { Warn ("{0} dong nghi la loi, 10 dong cuoi:" -f $bad.Count); $bad | Select-Object -Last 10 | ForEach-Object { Say "    $_" "DarkYellow" } }
} else { Say "  Chua co app.log (binh thuong neu app chua ghi gi)" "DarkGray" }

# ---------- 6. Dong app va kiem tra tien trinh sot ----------
Say "`n[5] Gui lenh dong app (/quit) va kiem tra tien trinh con sot lai" "Cyan"
& $ExePath /quit | Out-Null
$t0 = Get-Date
while ((Get-Process -Name $procName -ErrorAction SilentlyContinue) -and ((Get-Date) - $t0).TotalSeconds -lt 12) { Start-Sleep -Milliseconds 300 }
Start-Sleep -Seconds 3   # cho trinh duyet con kip tat
$left = Get-AppProcs
if ($left.Main.Count -eq 0) { Pass ("App da thoat hoan toan sau {0:N1} giay" -f ((Get-Date) - $t0).TotalSeconds) } else { Fail ("Tien trinh {0} VAN CHAY sau lenh dong (PID: {1})" -f $procName, (($left.Main | ForEach-Object Id) -join ",")) }
if ($left.Kids.Count -eq 0) { Pass "Khong con msedgewebview2/trinh duyet con nao cua app" }
else {
  Fail ("Con {0} tien trinh trinh duyet con cua app:" -f $left.Kids.Count)
  $left.Kids | ForEach-Object { Say ("    PID {0}  {1}" -f $_.ProcessId, $_.Name) "DarkYellow" }
}
if (($left.Main.Count -gt 0) -or ($left.Kids.Count -gt 0)) {
  if ($KillLeftovers) {
    foreach ($m in $left.Main) { Stop-Process -Id $m.Id -Force -ErrorAction SilentlyContinue }
    foreach ($k in $left.Kids) { Stop-Process -Id $k.ProcessId -Force -ErrorAction SilentlyContinue }
    Say "  Da dung cac tien trinh sot (-KillLeftovers)." "Yellow"
  } else { Say "  Chay lai voi -KillLeftovers de tu dong dung chung." "Yellow" }
}
# msedgewebview2 cua ung dung khac khong tinh (chi tinh cai co 'LeftSidebarWidgets' trong dong lenh)

# ---------- 7. Tong ket ----------
Say "`n=== TONG KET ===" "Cyan"
if ($fails -eq 0) { Say ("KET QUA: PASS  ({0} canh bao)" -f $warns) "Green" } else { Say ("KET QUA: FAIL  ({0} loi, {1} canh bao)" -f $fails, $warns) "Red" }
Say "Nho tu kiem bang mat: bam X khong thoat app; chuot phai khay > Thoat co thoat; video/anh nen hien dung, muot, nam duoi bieu tuong desktop; mo game/cua so toan man hinh thi nen tu tam dung." "DarkGray"
$out = Join-Path (Get-Location) "test-report.txt"
$report | Out-File -FilePath $out -Encoding utf8
Say "Da luu bao cao: $out" "DarkGray"
if ($fails -gt 0) { exit 1 } else { exit 0 }
