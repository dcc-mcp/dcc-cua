function Find-Owned-Standard-Menu-Popup(
  [System.Windows.Automation.AutomationElement]$authorizedRoot
) {
  if (-not [bool]$payload.scope.allow_owned_standard_menu_popup) { return $null }
  try {
    $rootInfo = $authorizedRoot.Current
    $rootHandle = [IntPtr]::new((Exact-Root-Uia-Window-Handle $rootInfo.NativeWindowHandle))
    if ($rootHandle -eq [IntPtr]::Zero) { return $null }
    $rootProcessId = [uint32]$rootInfo.ProcessId
    $condition = New-Object System.Windows.Automation.PropertyCondition(
      [System.Windows.Automation.AutomationElement]::ClassNameProperty,
      "#32768"
    )
    $matches = $authorizedRoot.FindAll([System.Windows.Automation.TreeScope]::Children, $condition)
    if ($matches.Count -ne 1) { return $null }
    $popup = $matches.Item(0)
    $popupInfo = $popup.Current
    if (([string]$popupInfo.ClassName) -cne "#32768") { return $null }
    if ([uint32]$popupInfo.ProcessId -ne $rootProcessId) { return $null }
    $popupHandle = Exact-Root-Uia-Window-Handle $popupInfo.NativeWindowHandle
    $owner = Get-UiaAnchor $rootProcessId $popupHandle
    if ($null -eq $owner -or $owner.kind -cne "menu") { return $null }
    $live = Read-UiaRoot $popupHandle
    if ((Test-UiaExactRoot $live $popupHandle) -and (Same-UiaElement $popup $live)) { return $live }
    return $null
  } catch {}
  return $null
}

function Invoke-NativeButtonClick($element) {
  try {
    if (-not (Test-UiaActionOwner $script:traversalRoot $element $payload.expected_owner)) { return $false }
    $handle = [IntPtr]::new((Exact-Root-Uia-Window-Handle $element.Current.NativeWindowHandle))
    if ($handle -eq [IntPtr]::Zero -or $handle.ToInt64() -ne $payload.expected_owner.hwnd) { return $false }
    [void][DccMcpNativeUi]::SendMessage($handle, 0x00F5, [IntPtr]::Zero, [IntPtr]::Zero)
    return $true
  } catch {
    return $false
  }
}

function Native-Edit-SetText-Allowed-From-Facts($facts) {
  if ($null -eq $facts) { return $false }
  return [bool]$facts.handle_nonzero -and
    [bool]$facts.same_process -and
    (([string]$facts.class_name).Equals("Edit", [System.StringComparison]::OrdinalIgnoreCase)) -and
    [bool]$facts.visible -and
    [bool]$facts.enabled -and
    (-not [bool]$facts.is_password) -and
    (-not [bool]$facts.is_read_only)
}

function Invoke-NativeEditSetText($element, [string]$text) {
  try {
    if (-not (Test-UiaActionOwner $script:traversalRoot $element $payload.expected_owner)) { return $false }
    $info = $element.Current
    if ([bool]$info.IsPassword -or -not [bool]$info.IsEnabled) { return $false }
    $handle = [IntPtr]::new((Exact-Root-Uia-Window-Handle $info.NativeWindowHandle))
    if ($handle -eq [IntPtr]::Zero -or $handle.ToInt64() -ne $payload.expected_owner.hwnd) { return $false }
    return [DccMcpNativeUi]::TrySetNativeEditText($handle, [uint32]$info.ProcessId, $text)
  } catch {
    return $false
  }
}

function Try-Get-NativeEditText($element) {
  try {
    $info = $element.Current
    if ([bool]$info.IsPassword) { return $null }
    if (-not ([string]$info.ClassName).Equals("Edit", [System.StringComparison]::OrdinalIgnoreCase)) { return $null }
    $handle = [IntPtr]::new([long]$info.NativeWindowHandle)
    if ($handle -eq [IntPtr]::Zero) { return $null }
    return [DccMcpNativeUi]::TryGetNativeEditText($handle, [uint32]$info.ProcessId)
  } catch {
    return $null
  }
}
