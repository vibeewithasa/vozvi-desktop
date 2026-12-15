# Local helper for observer.mjs. Reads process facts only: no audio, no device IDs.
#   -Mode owner  : who listens on the DevTools port, and is that process part of the app's tree?
#   -Mode sample : CPU seconds and working set of the app process and of its descendants
#                  (the WebView2 child processes), reported separately.
param([string]$Mode, [int]$AppPid, [int]$Port = 0)

function Get-Descendants([int]$Root) {
  $kids = @{}
  foreach ($p in Get-CimInstance Win32_Process -Property ProcessId, ParentProcessId) {
    if (-not $kids.ContainsKey([int]$p.ParentProcessId)) { $kids[[int]$p.ParentProcessId] = New-Object System.Collections.Generic.List[int] }
    $kids[[int]$p.ParentProcessId].Add([int]$p.ProcessId)
  }
  $queue = New-Object System.Collections.Generic.Queue[int]; $queue.Enqueue($Root); $seen = @{}
  while ($queue.Count) {
    $id = $queue.Dequeue()
    if ($kids.ContainsKey($id)) { foreach ($c in $kids[$id]) { if (-not $seen.ContainsKey($c)) { $seen[$c] = $true; $queue.Enqueue($c); $c } } }
  }
}

if ($Mode -eq 'owner') {
  $l = @(Get-NetTCPConnection -LocalPort $Port -State Listen -ErrorAction SilentlyContinue)
  $owner = if ($l.Count) { $l[0].OwningProcess } else { 0 }
  $desc = @(Get-Descendants $AppPid)
  [pscustomobject]@{
    listening      = @($l | ForEach-Object { $_.LocalAddress } | Sort-Object -Unique)
    ownerIsAppTree = (($owner -eq $AppPid) -or ($desc -contains $owner))
  } | ConvertTo-Json -Compress
} else {
  $m = Get-Process -Id $AppPid -ErrorAction SilentlyContinue
  $kids = @(Get-Descendants $AppPid | ForEach-Object { Get-Process -Id $_ -ErrorAction SilentlyContinue })
  [pscustomobject]@{
    main     = if ($m) { [pscustomobject]@{ cpuS = $m.TotalProcessorTime.TotalSeconds; wsMb = $m.WorkingSet64 / 1MB } } else { $null }
    children = [pscustomobject]@{
      count = $kids.Count
      cpuS  = ($kids | ForEach-Object { $_.TotalProcessorTime.TotalSeconds } | Measure-Object -Sum).Sum
      wsMb  = (($kids | Measure-Object WorkingSet64 -Sum).Sum) / 1MB
    }
  } | ConvertTo-Json -Compress
}
