# Native queries are confined to these adapters. All decisions below also run
# with inert providers in the offline fixtures.
function Read-UiaRoot([long]$handle) {
  return [System.Windows.Automation.AutomationElement]::FromHandle([IntPtr]::new($handle))
}

function Same-UiaElement($left, $right) {
  return $null -ne $left -and $null -ne $right -and
    [System.Windows.Automation.Automation]::Compare($left, $right)
}

function Read-UiaParent($element) {
  return [System.Windows.Automation.TreeWalker]::RawViewWalker.GetParent($element)
}

function Read-UiaFocus() {
  return [System.Windows.Automation.AutomationElement]::FocusedElement
}

function Read-UiaProcessBirth($scope, [long]$processId) {
  return [DccMcpNativeUi]::VerifiedProcessBirth($scope.pid, $scope.born, $processId)
}

function Read-UiaProcessName([long]$processId) {
  return [string](Get-Process -Id $processId -ErrorAction Stop).ProcessName
}

function Read-UiaChildLink([long]$parent, [long]$child) {
  return [DccMcpNativeUi]::IsChild([IntPtr]::new($parent), [IntPtr]::new($child))
}

function Read-UiaWindow($scope, [long]$processId, [long]$handle) {
  $hwndValue = [IntPtr]::new($handle)
  [uint32]$nativePid = 0
  $thread = [DccMcpNativeUi]::GetWindowThreadProcessId($hwndValue, [ref]$nativePid)
  if ($thread -eq 0 -or $nativePid -ne $processId) { return $null }
  $kind = [DccMcpNativeUi]::WindowKind([IntPtr]::new($scope.hwnd), $scope.pid, $hwndValue, $nativePid)
  if ([string]::IsNullOrEmpty($kind)) { return $null }
  return @{ thread = $thread; kind = $kind }
}

function New-UiaScope($scope) {
  $ids = @($scope.process_ids)
  $handles = @($scope.window_handles)
  if ($ids.Count -ne 1 -or $handles.Count -ne 1 -or [long]$ids[0] -le 0 -or
      [long]$handles[0] -le 0 -or [long]$scope.host_born -le 0 -or [long]$scope.host_thread -le 0) {
    throw "Invalid UIA window scope."
  }
  return @{
    pid = [long]$ids[0]; hwnd = [long]$handles[0]
    born = [long]$scope.host_born; thread = [long]$scope.host_thread
    processes = @{}; anchors = @{}; processNames = @{}; links = @{}
    hostElement = $null; hostId = $null; filtered = $false
  }
}

function Same-UiaOwner($a, $b) {
  return $null -ne $a -and $null -ne $b -and $a.pid -eq $b.pid -and
    $a.hwnd -eq $b.hwnd -and $a.born -eq $b.born -and
    $a.thread -eq $b.thread -and $a.kind -ceq $b.kind
}

# Check the actual child HWND before looking up any foreign process. Only a
# matching, visible WebView child with a live ancestry to this host can pass.
function Get-UiaAnchor([long]$processId, [long]$handle) {
  $scope = $script:uiaScope
  if ($null -eq $scope -or $processId -le 0 -or $handle -le 0) { return $null }
  if ($scope.anchors.ContainsKey($handle)) {
    $existing = $scope.anchors[$handle]
    if ($existing.pid -ne $processId) { return $null }
    return $existing
  }
  if ($scope.processes.ContainsKey($processId) -and $scope.processes[$processId] -le 0) { return $null }
  $window = Read-UiaWindow $scope $processId $handle
  if ($null -eq $window -or ($window.kind -ceq "webview") -ne ($processId -ne $scope.pid)) { return $null }
  if ($handle -eq $scope.hwnd -and ($window.kind -cne "host" -or $scope.thread -ne $window.thread)) { return $null }
  if (-not $scope.processes.ContainsKey($processId)) {
    $scope.processes[$processId] = [long](Read-UiaProcessBirth $scope $processId)
  }
  $birth = $scope.processes[$processId]
  if ($birth -le 0 -or ($processId -eq $scope.pid -and $birth -ne $scope.born)) { return $null }
  $anchor = @{ pid=$processId; hwnd=$handle; thread=$window.thread; kind=$window.kind; born=$birth }
  $scope.anchors[$handle] = $anchor
  return $anchor
}

# An HWND-less control can inherit only the nearest native anchor of its own
# process on this branch. Never search another branch for a matching PID.
function Get-UiaNodeOwner($info, $parent) {
  $processId = [long]$info.ProcessId
  $handle = Exact-Root-Uia-Window-Handle ([long]$info.NativeWindowHandle)
  if ($handle -eq 0) {
    if ($null -ne $parent -and $processId -gt 0 -and $parent.pid -eq $processId) {
      if ($parent.kind -ceq "webview" -and $info.ControlType.ProgrammaticName -ceq "ControlType.Document" -and
          ($info.IsOffscreen -ne $false -or -not (Bounds-Are-Valid $info.BoundingRectangle))) { return $null }
      return $parent
    }
    return $null
  }
  $owner = Get-UiaAnchor $processId $handle
  if ($null -eq $owner) { return $null }
  if ($owner.kind -ceq "webview" -and
      ($info.IsOffscreen -ne $false -or -not (Bounds-Are-Valid $info.BoundingRectangle))) { return $null }
  # Two WebViews can share a process and an application window. A nested
  # native transition must also belong to the immediate authorized branch.
  if ($null -ne $parent -and $parent.hwnd -ne $handle -and $parent.kind -ne "host" -and
      ($parent.kind -eq "webview" -or $owner.kind -eq "webview")) {
    if ($parent.kind -eq "webview" -and $parent.pid -ne $owner.pid) { return $null }
    $key = "{0}/{1}" -f $parent.hwnd, $handle
    if (-not $script:uiaScope.links.ContainsKey($key)) {
      if (-not (Read-UiaChildLink $parent.hwnd $handle)) { return $null }
      $script:uiaScope.links[$key] = @($parent.hwnd, $handle)
    }
  }
  return $owner
}

function Test-UiaExactRoot($element, [long]$handle) {
  if ($null -eq $element) { return $false }
  $info = $element.Current
  return [long]$info.ProcessId -eq $script:uiaScope.pid -and
    (Exact-Root-Uia-Window-Handle ([long]$info.NativeWindowHandle)) -eq $handle -and
    $null -ne (Get-UiaAnchor $script:uiaScope.pid $handle)
}

# Pay for an independent raw-parent walk only at a scope boundary (document,
# focus, renderer transition, action). Ordinary descendants use cached facts.
function Get-UiaPathOwner($element, $root) {
  if ($null -eq $root -or $null -eq $element) { return $null }
  $path = [Collections.Generic.List[object]]::new()
  $current = $element
  for ($depth = 0; $null -ne $current -and $depth -lt 256; $depth++) {
    $path.Add($current)
    if (Same-UiaElement $current $root) {
      $handle = Exact-Root-Uia-Window-Handle ([long]$root.Current.NativeWindowHandle)
      if (-not (Test-UiaExactRoot $current $handle)) { return $null }
      $owner = Get-UiaAnchor $script:uiaScope.pid $handle
      if ($owner.kind -notin @("host","popup","menu")) { return $null }
      for ($idx = $path.Count - 2; $idx -ge 0; $idx--) {
        $owner = Get-UiaNodeOwner $path[$idx].Current $owner
        if ($null -eq $owner) { return $null }
      }
      return $owner
    }
    $current = Read-UiaParent $current
  }
  return $null
}

function Get-ScopedFocus($root) {
  try {
    $focus = Read-UiaFocus
    if ($null -ne $focus -and $null -ne (Get-UiaPathOwner $focus $root)) { return $focus }
  } catch {}
  return $null
}

function Get-ScopedFocusId($root) {
  $focus = Get-ScopedFocus $root
  if ($null -ne $focus) { return Runtime-Id $focus }
  return $null
}

function Mark-UiaBranchRejected() {
  $script:uiaScope.filtered = $true
  $script:snapshotTruncated = $true
}

function Get-UiaSnapshotIdentity($element, $root) {
  $owner = Get-UiaPathOwner $element $root
  if ($null -eq $owner) { throw "Unverified UIA subtree." }
  $info = $element.Current
  return @{
    owner=$owner; rid=(Runtime-Id $element); pid=[long]$info.ProcessId
    handle=(Exact-Root-Uia-Window-Handle ([long]$info.NativeWindowHandle))
    type=[string]$info.ControlType.ProgrammaticName
  }
}

function Test-UiaCachedRoot($original, $cached, $before, $root) {
  if (-not (Same-UiaElement $original $cached) -or (Runtime-Id $cached) -cne $before.rid) { return $false }
  foreach ($info in @($cached.Cached, $cached.Current)) {
    if ([long]$info.ProcessId -ne $before.pid -or
        (Exact-Root-Uia-Window-Handle ([long]$info.NativeWindowHandle)) -ne $before.handle -or
        [string]$info.ControlType.ProgrammaticName -cne $before.type) { return $false }
  }
  return Same-UiaOwner $before.owner (Get-UiaPathOwner $cached $root)
}

# Rebuild, do not trust the first lookups for a second use. A changed native
# owner invalidates the entire observation, including its metadata and hints.
function Confirm-UiaScope() {
  $scope = $script:uiaScope
  $old = $scope.anchors
  $scope.anchors = @{}
  $scope.processes = @{}
  foreach ($anchor in $old.Values) {
    if (-not (Same-UiaOwner $anchor (Get-UiaAnchor $anchor.pid $anchor.hwnd))) { return $false }
  }
  foreach ($link in $scope.links.Values) {
    if (-not (Read-UiaChildLink $link[0] $link[1])) { return $false }
  }
  $fresh = Read-UiaRoot $scope.hwnd
  return (Test-UiaExactRoot $fresh $scope.hwnd) -and (Same-UiaElement $fresh $scope.hostElement) -and
    (Runtime-Id $fresh) -ceq $scope.hostId
}

function Test-UiaActionOwner($root, $target, $expected) {
  try {
    if ($null -eq $expected -or -not (Confirm-UiaScope)) { return $false }
    return Same-UiaOwner $expected (Get-UiaPathOwner $target $root)
  } catch { return $false }
}

function Test-UiaLiveValueOwner($element, $owner) {
  $live = $element.Current
  $cached = $element.Cached
  if ($live.ProcessId -ne $cached.ProcessId -or $live.NativeWindowHandle -ne $cached.NativeWindowHandle) { return $false }
  if ($owner.kind -cne "webview") { return $true }
  return Same-UiaOwner $owner (Get-UiaPathOwner $element $script:traversalRoot)
}
