$ErrorActionPreference = "Stop"
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
# DCC_CUA_UIA_HELPERS
$ProtocolVersion = 1

$ChildScope = [System.Windows.Automation.TreeScope]::Children
$TrueCondition = [System.Windows.Automation.Condition]::TrueCondition
$SnapshotCacheRequest = New-Object System.Windows.Automation.CacheRequest
$SnapshotCacheRequest.TreeScope = [System.Windows.Automation.TreeScope]::Element
$SnapshotCacheRequest.TreeFilter = $TrueCondition
$SnapshotCacheRequest.AutomationElementMode = [System.Windows.Automation.AutomationElementMode]::Full
foreach ($property in @(
  [System.Windows.Automation.AutomationElement]::NameProperty,
  [System.Windows.Automation.AutomationElement]::AutomationIdProperty,
  [System.Windows.Automation.AutomationElement]::ClassNameProperty,
  [System.Windows.Automation.AutomationElement]::ControlTypeProperty,
  [System.Windows.Automation.AutomationElement]::IsPasswordProperty,
  [System.Windows.Automation.AutomationElement]::ProcessIdProperty,
  [System.Windows.Automation.AutomationElement]::NativeWindowHandleProperty,
  [System.Windows.Automation.AutomationElement]::IsEnabledProperty,
  [System.Windows.Automation.AutomationElement]::IsOffscreenProperty,
  [System.Windows.Automation.AutomationElement]::HasKeyboardFocusProperty,
  [System.Windows.Automation.AutomationElement]::BoundingRectangleProperty,
  [System.Windows.Automation.AutomationElement]::IsValuePatternAvailableProperty,
  [System.Windows.Automation.AutomationElement]::IsTextPatternAvailableProperty,
  [System.Windows.Automation.AutomationElement]::IsInvokePatternAvailableProperty,
  [System.Windows.Automation.AutomationElement]::IsRangeValuePatternAvailableProperty,
  [System.Windows.Automation.AutomationElement]::IsTogglePatternAvailableProperty,
  [System.Windows.Automation.TogglePattern]::ToggleStateProperty,
  [System.Windows.Automation.SelectionItemPattern]::IsSelectedProperty
)) { $SnapshotCacheRequest.Add($property) }
$DocumentControlType = [System.Windows.Automation.ControlType]::Document

function As-Array($value) {
  if ($null -eq $value) { return @() }
  if ($value -is [System.Array]) { return $value }
  return @($value)
}

function Accessibility-Failure-Code-From-Facts($facts) {
  $EFail = -2147467259
  if (
    [bool]$facts.root_traversal_started -and
    [int]$facts.node_count -le 1 -and
    [int64]$facts.hresult -eq $EFail
  ) {
    return "no_accessibility_provider"
  }
  return "backend_error"
}

function Runtime-Id([System.Windows.Automation.AutomationElement]$element) {
  try {
    $ids = $element.GetRuntimeId()
    if ($null -eq $ids) { return "" }
    return [string]::Join(".", [int[]]$ids)
  } catch {
    return ""
  }
}

function Bounds-Object($rect) {
  if ($null -eq $rect -or $rect.IsEmpty) { return $null }
  return [ordered]@{
    x = [double]$rect.X
    y = [double]$rect.Y
    width = [double]$rect.Width
    height = [double]$rect.Height
  }
}

function Value-Pattern-Metadata([System.Windows.Automation.AutomationElement]$element, [bool]$redactValue) {
  $result = [ordered]@{
    available = $null
    value = $null
  }
  try {
    $pattern = $null
    if ($element.TryGetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern, [ref]$pattern)) {
      $result.available = $true
      if (-not $redactValue -and -not [bool]$element.Current.IsPassword) {
        try { $result.value = $pattern.Current.Value } catch {}
      }
    } else {
      $result.available = $false
      # The native Edit fallback is applied once by Element-Raw.
    }
  } catch {}
  return $result
}

function Cached-Value-Pattern-Metadata([System.Windows.Automation.AutomationElement]$element, [bool]$redactValue, $owner) {
  $result = [ordered]@{
    available = Cached-Pattern-Available $element ([System.Windows.Automation.AutomationElement]::IsValuePatternAvailableProperty)
    value = $null
  }
  if ($result.available -eq $true -and -not $redactValue) {
    # Values stay live and require both metadata clearance and a fresh password check.
    try {
      if ([bool]$element.Current.IsPassword) { return $result }
      if (-not (Test-UiaLiveValueOwner $element $owner)) { Mark-UiaBranchRejected; return $result }
      $value = $element.GetCurrentPropertyValue([System.Windows.Automation.ValuePattern]::ValueProperty, $true)
      if ($value -is [string]) { $result.value = $value }
    } catch {}
  }
  # Element-Raw runs the guarded native fallback once, only for Edit.
  # Looking up the helper here also queried live UIA metadata on every label.
  return $result
}

function Cached-Pattern-Available(
  [System.Windows.Automation.AutomationElement]$element,
  [System.Windows.Automation.AutomationProperty]$availabilityProperty
) {
  try {
    $value = $element.GetCachedPropertyValue($availabilityProperty, $true)
    if ($value -is [bool]) { return $value }
  } catch {}
  return $null
}

function Pattern-Available(
  [System.Windows.Automation.AutomationElement]$element,
  [System.Windows.Automation.AutomationPattern]$patternId
) {
  try {
    $pattern = $null
    return [bool]$element.TryGetCurrentPattern($patternId, [ref]$pattern)
  } catch {
    return $null
  }
}

function Pattern-Checked([System.Windows.Automation.AutomationElement]$element) {
  try {
    $pattern = $null
    if ($element.TryGetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern, [ref]$pattern)) {
      return ([string]$pattern.Current.ToggleState) -eq "On"
    }
  } catch {}
  return $null
}

function Cached-Pattern-Checked([System.Windows.Automation.AutomationElement]$element) {
  try {
    $value = $element.GetCachedPropertyValue([System.Windows.Automation.TogglePattern]::ToggleStateProperty, $true)
    if ($value -is [System.Windows.Automation.ToggleState]) {
      return $value -eq [System.Windows.Automation.ToggleState]::On
    }
  } catch {}
  return $null
}

function Is-Non-Secret-Selection-ControlType([string]$controlType) {
  return $controlType -cin @(
    "ControlType.RadioButton",
    "ControlType.TabItem",
    "ControlType.ListItem",
    "ControlType.TreeItem",
    "ControlType.Text",
    "ControlType.Group",
    "ControlType.StatusBar",
    "ControlType.Header",
    "ControlType.HeaderItem"
  )
}

function Has-Authentication-Secret-Marker-From-Facts($facts) {
  try {
    if (Is-Non-Secret-Selection-ControlType ([string]$facts.control_type)) {
      return $false
    }
    $normalized = ((([string]$facts.name) + " " + ([string]$facts.automation_id) + " " + ([string]$facts.class_name)) -replace '[^A-Za-z0-9]+', ' ').Trim().ToLowerInvariant()
    foreach ($phrase in @("password", "credential", "authentication code", "auth code", "verification code", "one time code", "passcode")) {
      if ($normalized.Contains($phrase)) { return $true }
    }
    foreach ($token in ($normalized -split ' ')) {
      if ($token -in @("otp", "mfa", "2fa")) { return $true }
    }
  } catch {
    return $true
  }
  return $false
}

function Is-Document-Element([System.Windows.Automation.AutomationElement]$element) {
  try {
    $controlType = $element.Current.ControlType
    return ($controlType -eq $DocumentControlType)
  } catch {
    return $false
  }
}

function Find-Documents([System.Windows.Automation.AutomationElement]$root) {
  $documents = @()
  $queue = [Collections.Generic.Queue[object]]::new()
  $queue.Enqueue($root)
  $visited = 0
  while ($queue.Count -gt 0 -and $visited -lt 5000 -and $documents.Count -lt 32) {
    $current = $queue.Dequeue()
    $visited++
    # Discovery reads only structure and type. Never read a candidate's
    # title, URL or selection until its actual parent chain has been proven.
    if (Is-Document-Element $current) {
      if ($null -eq (Get-UiaPathOwner $current $root)) {
        Mark-UiaBranchRejected
      } else {
        $documents += $current
      }
      continue
    }
    try {
      $items = $current.FindAll($ChildScope, $TrueCondition)
      for ($i = 0; $i -lt $items.Count; $i++) { $queue.Enqueue($items.Item($i)) }
    } catch { $script:snapshotTruncated = $true }
  }
  if ($queue.Count -gt 0) { $script:snapshotTruncated = $true }
  return $documents
}

function Active-Document([System.Windows.Automation.AutomationElement]$root, $documents) {
  if ($documents.Count -eq 0) { return $null }
  $current = $script:scopeFocus
  for ($steps = 0; $null -ne $current -and $steps -lt 256; $steps++) {
    foreach ($candidate in $documents) {
      if (Same-UiaElement $candidate $current) { return $candidate }
    }
    if (Same-UiaElement $current $root) { break }
    try { $current = Read-UiaParent $current } catch { break }
  }
  return $documents[0]
}
# Select the roots whose subtree is emitted for a snapshot scope. Browser
# chrome (toolbar, tab strip, bookmarks, side panels) lives outside the web
# Document subtree, so scoping to Document removes that noise and prevents it
# from consuming the node budget before web content.
function Snapshot-Scope-Roots([System.Windows.Automation.AutomationElement]$root, $activeDocument) {
  $scope = if ($null -ne $requestPayload -and $null -ne $requestPayload.PSObject.Properties["snapshot_scope"]) {
    [string]$requestPayload.snapshot_scope
  } else {
    "all"
  }
  if ($scope -eq "chrome") {
    # Chrome scope keeps the window shell; Element-Raw omits Document children.
    return @($root)
  }
  if ($scope -ne "document") { return @($root) }
  if ($null -eq $activeDocument) {
    # No web Document (native app): fall back to the full tree so callers
    # still receive an actionable snapshot instead of an empty one.
    return @($root)
  }
  return @($activeDocument)
}

# Header fields are populated only while emitting verified nodes. There is
# no independent selection walk or unscoped global focus in the response.
function Document-Metadata($root, $activeDocument) {
  if ($null -ne $activeDocument -and $null -eq (Get-UiaPathOwner $activeDocument $root)) {
    throw "Unverified document."
  }
  return [ordered]@{ document_title=$null; document_url=$null; document_url_sha256=$null; focused_element=$null;
    selected_elements=@(); focus_runtime_id=$null; focus_anchor=$null; document_anchor=$null }
}

function Public-DocumentUrl($value) {
  if ($value -isnot [string] -or $value -notmatch '^https?://') { return $null }
  try {
    $uri = [Uri]::new($value, [UriKind]::Absolute)
    if ($uri.UserInfo) { return $null }
    return $uri.GetLeftPart([UriPartial]::Path)
  } catch { return $null }
}
function Element-Raw([System.Windows.Automation.AutomationElement]$element, [int]$depth, [string]$path,
    $policyContext = $null, $inheritedOwner = $null, [bool]$inDocument = $false) {
  $cached = if ($script:snapshotCached) { $element.Cached } else { $element.Current }
  $owner = Get-UiaNodeOwner $cached $inheritedOwner
  if ($null -eq $owner) { Mark-UiaBranchRejected; return $null }
  $isDocument = $cached.ControlType.ProgrammaticName -ceq "ControlType.Document"
  if ($isDocument -and $script:snapshotScope -eq "chrome") { return $null }
  if ($isDocument -or ($owner.kind -ceq "webview" -and $owner.hwnd -ne $inheritedOwner.hwnd)) {
    if (-not (Same-UiaOwner $owner (Get-UiaPathOwner $element $script:traversalRoot))) {
      Mark-UiaBranchRejected
      return $null
    }
  }
  $script:nodeCount++
  $nodeHandle = [long]$cached.NativeWindowHandle
  if ($script:snapshotCached -and $nodeHandle -gt 0 -and $null -ne $script:emittedWindowHandles) {
    $script:emittedWindowHandles[$nodeHandle] = $true
  }
  $isPassword = [bool]$cached.IsPassword
  $controlTypeName = [string]$cached.ControlType.ProgrammaticName
  $secretFacts = @{
    name = [string]$cached.Name
    automation_id = [string]$cached.AutomationId
    class_name = [string]$cached.ClassName
    control_type = $controlTypeName
  }
  # A modal Maya warning QDialog is exposed as a subtree node of the authorized
  # main window. When the caller supplied no context (the lease is bound to the
  # main window), derive one from this native window so its Allow button is not
  # misclassified as an ordinary task grant. The derived context flows to all
  # descendants of the dialog.
  $effectivePolicyContext = $policyContext
  if ($null -eq $effectivePolicyContext -and
      (Looks-Like-Maya-Warning-QDialog ([string]$cached.ClassName) ([string]$cached.Name) ([long]$cached.NativeWindowHandle))) {
    $effectivePolicyContext = Get-Maya-Plugin-Warning-Context $element @{
      class_name = [string]$cached.ClassName
      name = [string]$cached.Name
      native_window_handle = [long]$cached.NativeWindowHandle
      process_id = [long]$cached.ProcessId
    }
  }
  $policyFacts = @{
    is_password = $isPassword
    secret_marker = Has-Authentication-Secret-Marker-From-Facts $secretFacts
    name = $secretFacts.name
    automation_id = $secretFacts.automation_id
    class_name = $secretFacts.class_name
    control_type = $controlTypeName
    process_id = [int]$cached.ProcessId
    maya_warning = $effectivePolicyContext
  }
  $redactValue = $isPassword -or [bool]$policyFacts.secret_marker
  if ($script:snapshotCached) {
    $valuePattern = Cached-Value-Pattern-Metadata $element $redactValue $owner
    $textPatternAvailable = Cached-Pattern-Available $element ([System.Windows.Automation.AutomationElement]::IsTextPatternAvailableProperty)
    $invokePatternAvailable = Cached-Pattern-Available $element ([System.Windows.Automation.AutomationElement]::IsInvokePatternAvailableProperty)
    $rangeValuePatternAvailable = Cached-Pattern-Available $element ([System.Windows.Automation.AutomationElement]::IsRangeValuePatternAvailableProperty)
    $checked = Cached-Pattern-Checked $element
    $selected = $null
    try {
      $selectedValue = $element.GetCachedPropertyValue([System.Windows.Automation.SelectionItemPattern]::IsSelectedProperty, $true)
      if ($selectedValue -is [bool]) { $selected = $selectedValue }
    } catch {}
  } else {
    $valuePattern = Value-Pattern-Metadata $element $redactValue
    $textPatternAvailable = Pattern-Available $element ([System.Windows.Automation.TextPattern]::Pattern)
    $invokePatternAvailable = Pattern-Available $element ([System.Windows.Automation.InvokePattern]::Pattern)
    $rangeValuePatternAvailable = Pattern-Available $element ([System.Windows.Automation.RangeValuePattern]::Pattern)
    $checked = Pattern-Checked $element
    $selected = $null
    try {
      $pattern = $null
      if ($element.TryGetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern, [ref]$pattern)) {
        $selected = [bool]$pattern.Current.IsSelected
      }
    } catch {}
  }
  # Native Win32 Edit controls inside #32770 dialogs often lack ValuePattern.
  # Read their text via WM_GETTEXT so value-based readback remains possible.
  # Use the guarded Try-Get-NativeEditText helper: it performs a live
  # IsPassword check and rejects password/secret controls before reading.
  if ($null -eq $valuePattern.value -and -not $redactValue -and
      ([string]$cached.ClassName).Equals("Edit", [System.StringComparison]::OrdinalIgnoreCase)) {
    try {
      $nativeText = if (-not $script:snapshotCached -or (Test-UiaLiveValueOwner $element $owner)) {
        Try-Get-NativeEditText $element
      }
      if ($null -ne $nativeText) { $valuePattern.value = $nativeText }
    } catch {}
  }
  $runtimeId = Runtime-Id $element
  $active = $isDocument -and (Same-UiaElement $element $script:activeDocument)
  $inDocument = $inDocument -or ($active -and -not $redactValue)
  $scopedFocus = $false
  $liveFocused = $false
  $urlIdentity = $null
  if ($isDocument) {
    $displayUrl = Public-DocumentUrl $valuePattern.value
    if ($active -and $script:snapshotCached -and -not $redactValue -and $displayUrl) {
      # Bind the original URL without disclosing its query or fragment.
      $hash = [System.Security.Cryptography.SHA256]::Create()
      try {
        $bytes = [Text.Encoding]::UTF8.GetBytes([string]$valuePattern.value)
        $urlIdentity = [BitConverter]::ToString($hash.ComputeHash($bytes)).Replace('-', '').ToLowerInvariant()
      } finally { $hash.Dispose() }
    }
    $valuePattern.value = $displayUrl
  }
  if ($script:snapshotCached -and -not $redactValue) {
    if ($active) {
      $script:summary.document_anchor = $owner.hwnd
      $script:summary.document_title = [string]$cached.Name
      $script:summary.document_url = $valuePattern.value
      $script:summary.document_url_sha256 = $urlIdentity
    }
    if ($inDocument -and $selected -and $cached.Name -and $script:summary.selected_elements.Count -lt 32) {
      $script:summary.selected_elements += [string]$cached.Name
    }
    if ($cached.HasKeyboardFocus -and ($inDocument -or $null -eq $script:activeDocument) -and
        (Same-UiaElement $element $script:scopeFocus)) {
      $script:summary.focus_anchor = $owner.hwnd
      $scopedFocus = $true
      $script:summary.focus_runtime_id = $runtimeId
      $script:summary.focused_element = [ordered]@{
        name=[string]$cached.Name; role=$controlTypeName; automation_id=[string]$cached.AutomationId
      }
    }
  } elseif (-not $script:snapshotCached -and -not $redactValue -and $null -ne $script:scopeFocus -and
      $cached.HasKeyboardFocus -and (Same-UiaElement $element $script:scopeFocus)) {
    $liveFocused = $true
  }
  # Hint only for paths rooted at the granted window. Document roots and
  # related popups use other origins, even when the path starts with zero.
  if ($script:windowPathHints -and $runtimeId -and $script:controlPathCache.Count -lt 1024) {
    $key = Control-Cache-Key "uia:$runtimeId"
    if (-not $script:controlPathCache.ContainsKey($key)) {
      $script:controlPathCache[$key] = $path
    }
  }
  $children = [Collections.Generic.List[object]]::new()
  if ($path -eq "target") {
    # A mutation receipt never needs a second, potentially displaced subtree.
  } elseif ($depth -lt (Snapshot-Max-Depth) -and $script:nodeCount -lt $payload.max_nodes) {
    try {
      $items = $element.FindAll($ChildScope, $TrueCondition)
      for ($i = 0; $i -lt $items.Count; $i++) {
        if ($script:nodeCount -ge $payload.max_nodes) {
          $script:snapshotTruncated = $true
          break
        }
        $child = $items.Item($i)
        $rawChild = Element-Raw $child ($depth + 1) "$path.$i" $effectivePolicyContext $owner $inDocument
        if ($null -ne $rawChild) { $children.Add($rawChild) }
      }
    } catch {
      $script:snapshotTruncated = $true
    }
  } else {
    # Do not query children past the budget, even to check for a leaf.
    # A skipped subtree can contain a duplicate of a projected control.
    $script:snapshotTruncated = $true
  }
  $policyCategory = Control-Policy-Category-From-Facts $policyFacts
  return [ordered]@{
    runtime_id = $runtimeId
    fallback_path = $path
    scope_anchor = $owner.hwnd
    header_document = ($active -and -not $redactValue)
    document_url_sha256 = $urlIdentity
    header_focus = $scopedFocus
    name = if ($redactValue) { "" } else { $cached.Name }
    automation_id = if ($redactValue) { "" } else { $cached.AutomationId }
    class_name = $cached.ClassName
    control_type = $cached.ControlType.ProgrammaticName
    is_password = $isPassword
    process_id = [int]$cached.ProcessId
    native_window_handle = [int]$cached.NativeWindowHandle
    enabled = [bool]$cached.IsEnabled
    offscreen = [bool]$cached.IsOffscreen
    focused = ($scopedFocus -or $liveFocused)
    bounds = Bounds-Object $cached.BoundingRectangle
    value = $valuePattern.value
    value_pattern_available = $valuePattern.available
    text_pattern_available = $textPatternAvailable
    invoke_pattern_available = $invokePatternAvailable
    range_value_pattern_available = $rangeValuePatternAvailable
    checked = $checked
    selected = if ($redactValue) { $null } else { $selected }
    policy_tier = Control-Policy-Tier-From-Category $policyCategory
    policy_category = $policyCategory
    children = $children.ToArray()
  }
}

function Is-Common-Save-Label([string]$value) {
  $normalized = (($value -replace '[^A-Za-z0-9]+', ' ').Trim()).ToLowerInvariant()
  return $normalized -in @(
    "save", "save as", "save button", "save as button",
    "save menu item", "save as menu item", "save command", "save as command"
  )
}

function Has-Authentication-Secret-Marker([System.Windows.Automation.AutomationElement]$element) {
  try {
    $current = $element.Current
    return Has-Authentication-Secret-Marker-From-Facts @{
      name = [string]$current.Name
      automation_id = [string]$current.AutomationId
      class_name = [string]$current.ClassName
      control_type = [string]$current.ControlType.ProgrammaticName
    }
  } catch {
    return $true
  }
}

function Maya-Plugin-Warning-Allow-Name([string]$title) {
  if (([string]$title).Equals("Untrusted Plug-in Loading - Security Warning", [System.StringComparison]::Ordinal)) { return "Allow" }
  if (([string]$title).Equals([System.Net.WebUtility]::HtmlDecode("&#19981;&#21463;&#20449;&#20219;&#30340;&#25554;&#20214;&#21152;&#36733; - &#23433;&#20840;&#35686;&#21578;"), [System.StringComparison]::Ordinal)) {
    return [System.Net.WebUtility]::HtmlDecode("&#20801;&#35768;")
  }
  return $null
}

# Cheap, side-effect-free gate used before performing native ownership checks.
# A modal warning is a native QDialog window with a recognized title.
function Looks-Like-Maya-Warning-QDialog([string]$className, [string]$name, [long]$nativeWindowHandle) {
  return ([string]$className).Equals("QDialog", [System.StringComparison]::Ordinal) -and
    $nativeWindowHandle -ne 0 -and
    $null -ne (Maya-Plugin-Warning-Allow-Name $name)
}

# Build a warning context from window facts whose native ownership has already
# been verified. Pure with respect to UIA so nested-dialog classification can
# be exercised by fixtures. The exe name must come from the verified process
# path, never from a request label.
function Maya-Plugin-Warning-Context-From-Facts([string]$className, [string]$name, [long]$nativeWindowHandle, [long]$processId, [string]$exeName) {
  if (-not (Looks-Like-Maya-Warning-QDialog $className $name $nativeWindowHandle)) { return $null }
  if ($processId -le 0) { return $null }
  if (-not ([string]$exeName).Equals("maya.exe", [System.StringComparison]::OrdinalIgnoreCase)) { return $null }
  return @{ process_id = [int]$processId; exe = $exeName; title = $name }
}

# Effective context for a node: the inherited context when present, otherwise
# one derived from verified ancestor window facts. A modal QDialog owned by the
# Maya main window is exposed as a subtree node, so it must supply its own
# context instead of inheriting the main window's null context.
function Effective-Maya-Warning-Context($inheritedContext, $ancestorFacts) {
  if ($null -ne $inheritedContext) { return $inheritedContext }
  if ($null -eq $ancestorFacts) { return $null }
  return Maya-Plugin-Warning-Context-From-Facts `
    ([string]$ancestorFacts.class_name) ([string]$ancestorFacts.name) `
    ([long]$ancestorFacts.native_window_handle) ([long]$ancestorFacts.process_id) `
    ([string]$ancestorFacts.exe)
}

# Only the native window owner supplies these facts, never the request's app label.
# Facts may be supplied by a caller that already captured cached element state.
function Get-Maya-Plugin-Warning-Context([System.Windows.Automation.AutomationElement]$root, $facts = $null) {
  try {
    if ($null -eq $facts) {
      $info = $root.Current
      $facts = @{
        class_name = [string]$info.ClassName
        name = [string]$info.Name
        native_window_handle = [long]$info.NativeWindowHandle
        process_id = [long]$info.ProcessId
      }
    }
    [long]$handle = [long]$facts.native_window_handle
    [long]$processId = [long]$facts.process_id
    if ($handle -eq 0 -or $processId -le 0) { return $null }
    [uint32]$ownerPid = 0
    if ([DccMcpNativeUi]::GetWindowThreadProcessId([IntPtr]$handle, [ref]$ownerPid) -eq 0 -or
        [long]$ownerPid -ne $processId) { return $null }
    $path = (Get-Process -Id ([int]$ownerPid) -ErrorAction Stop).Path
    return Maya-Plugin-Warning-Context-From-Facts `
      ([string]$facts.class_name) ([string]$facts.name) $handle $processId ([IO.Path]::GetFileName($path))
  } catch { return $null }
}

# Resolve the warning context by walking up from a target to its nearest
# enclosing native Maya warning QDialog. Bounded so a malformed tree cannot
# loop; used at action time where the target is often a descendant of the
# dialog rather than the dialog itself.
function Resolve-Maya-Warning-Context-From-Ancestors([System.Windows.Automation.AutomationElement]$element) {
  $walker = [System.Windows.Automation.TreeWalker]::RawViewWalker
  $current = $element
  $steps = 0
  while ($null -ne $current -and $steps -lt 256) {
    $steps++
    try {
      $info = $current.Current
      if (Looks-Like-Maya-Warning-QDialog ([string]$info.ClassName) ([string]$info.Name) ([long]$info.NativeWindowHandle)) {
        $derived = Get-Maya-Plugin-Warning-Context $current
        if ($null -ne $derived) { return $derived }
      }
      if (Same-UiaElement $current $script:traversalRoot) { break }
      $current = $walker.GetParent($current)
    } catch { return $null }
  }
  return $null
}

function Control-Policy-Category-From-Facts($facts) {
  if ([bool]$facts.is_password -or [bool]$facts.secret_marker) { return "credential" }
  $nonSecretSelection = Is-Non-Secret-Selection-ControlType ([string]$facts.control_type)
  $text = (([string]$facts.name) + " " + ([string]$facts.automation_id) + " " + ([string]$facts.class_name)).ToLowerInvariant()
  foreach ($needle in @("windows run", "command prompt", "powershell", "terminal")) {
    if ($text.Contains($needle)) { return "hard_deny" }
  }
  if ($null -ne $facts.maya_warning -and [int]$facts.process_id -gt 0 -and
      [int]$facts.process_id -eq [int]$facts.maya_warning.process_id -and
      ([string]$facts.control_type).Equals("ControlType.Button", [System.StringComparison]::Ordinal) -and
      ([string]$facts.maya_warning.exe).Equals("maya.exe", [System.StringComparison]::OrdinalIgnoreCase)) {
    $allowName = Maya-Plugin-Warning-Allow-Name ([string]$facts.maya_warning.title)
    if ($null -ne $allowName -and ([string]$facts.name).Equals($allowName, [System.StringComparison]::Ordinal)) { return "plugin_trust" }
  }
  foreach ($needle in @("password", "credential", "authentication code", "security settings", "privacy settings")) {
    if ($text.Contains($needle)) {
      if ($needle -in @("security settings", "privacy settings")) { return "account_security" }
      if (-not $nonSecretSelection) { return "credential" }
    }
  }
  if ((Is-Common-Save-Label ([string]$facts.name)) -or
      (Is-Common-Save-Label ([string]$facts.automation_id)) -or
      (Is-Common-Save-Label ([string]$facts.class_name))) {
    return "destructive_write"
  }
  foreach ($needle in @("purchase", "buy now", "pay")) {
    if ($text.Contains($needle)) { return "payment" }
  }
  foreach ($needle in @("publish")) {
    if ($text.Contains($needle)) { return "publishing" }
  }
  foreach ($needle in @("delete", "remove permanently", "overwrite", "install")) {
    if ($text.Contains($needle)) { return "destructive" }
  }
  foreach ($needle in @("grant access", "revoke access", "remote control", "remote connection", "allow remote")) {
    if ($text.Contains($needle)) { return "account_security" }
  }
  foreach ($needle in @("send", "submit", "share")) {
    if ($text.Contains($needle)) { return "external_effect" }
  }
  foreach ($needle in @("sign in", "log in", "login", "connect account")) {
    if ($text.Contains($needle)) { return "account_access" }
  }
  foreach ($needle in @("permission", "upload", "move", "rename")) {
    if ($text.Contains($needle)) { return "content_change" }
  }
  return "ordinary"
}

function Control-Policy-Tier-From-Facts($facts) {
  return Control-Policy-Tier-From-Category (Control-Policy-Category-From-Facts $facts)
}

function Control-Policy-Tier-From-Category([string]$category) {
  if ($category -eq "hard_deny") { return "hard_deny" }
  if ($category -in @("account_access", "content_change")) { return "pre_approval" }
  if ($category -eq "ordinary") { return "task_grant" }
  return "action_confirmation"
}

function Matches-Expected-Fence-From-Facts($facts, $expected) {
  if ($null -eq $expected) { return $false }
  try {
    return ([string]$facts.identity) -ceq ([string]$expected.identity) -and
      ([bool]$facts.is_password) -eq ([bool]$expected.is_password) -and
      ([string]$facts.name) -ceq ([string]$expected.name) -and
      ([string]$facts.automation_id) -ceq ([string]$expected.automation_id) -and
      ([string]$facts.class_name) -ceq ([string]$expected.class_name) -and
      ([string]$facts.policy_tier) -ceq ([string]$expected.policy_tier) -and
      ([string]$facts.policy_category) -ceq ([string]$expected.policy_category) -and
      ([long]$facts.process_id) -eq ([long]$expected.process_id) -and
      ([long]$facts.native_window_handle) -eq ([long]$expected.native_window_handle)
  } catch { return $false }
}

function Matches-Expected-Fence([System.Windows.Automation.AutomationElement]$element, $expected, $policyContext = $null) {
  if ($null -eq $expected) { return $false }
  try {
    $current = $element.Current
    $runtimeId = Runtime-Id $element
    if ([string]::IsNullOrWhiteSpace($runtimeId)) {
      $controlId = [string]$payload.action.control_id
      if (-not $controlId.StartsWith("uia:path:")) { return $false }
      $identity = $controlId.Substring(9)
    } else {
      $identity = $runtimeId
    }
    # At action time the target is often a descendant of the warning dialog.
    # Resolve the context from the target's ancestors so the fence agrees with
    # the observation-time classification.
    $effectivePolicyContext = $policyContext
    if ($null -eq $effectivePolicyContext) {
      $effectivePolicyContext = Resolve-Maya-Warning-Context-From-Ancestors $element
    }
    $category = Control-Policy-Category-From-Facts @{
      is_password = [bool]$current.IsPassword
      secret_marker = Has-Authentication-Secret-Marker $element
      name = [string]$current.Name
      automation_id = [string]$current.AutomationId
      class_name = [string]$current.ClassName
      control_type = [string]$current.ControlType.ProgrammaticName
      process_id = [int]$current.ProcessId
      maya_warning = $effectivePolicyContext
    }
    return Matches-Expected-Fence-From-Facts @{
      identity = $identity
      is_password = [bool]$current.IsPassword
      name = [string]$current.Name
      automation_id = [string]$current.AutomationId
      class_name = [string]$current.ClassName
      policy_tier = Control-Policy-Tier-From-Category $category
      policy_category = $category
      process_id = [long]$current.ProcessId
      native_window_handle = [long]$current.NativeWindowHandle
    } $expected
  } catch {
    return $false
  }
}

function Bounds-Are-Valid($bounds) {
  if ($null -eq $bounds -or $bounds.IsEmpty) { return $false }
  $min = [double][long]::MinValue
  $max = [double][long]::MaxValue
  return $bounds.X -gt $min -and $bounds.X -lt $max -and
    $bounds.Y -gt $min -and $bounds.Y -lt $max -and
    $bounds.Width -gt 0 -and $bounds.Width -lt $max -and
    $bounds.Height -gt 0 -and $bounds.Height -lt $max
}

function Verify-Embedded-WebView-Child-From-Facts(
  [long]$rootProcessId,
  [long]$ancestorProcessId,
  [long]$targetProcessId,
  [string]$processName,
  [bool]$nativeChildVerified,
  [bool]$offscreen,
  $bounds
) {
  return $rootProcessId -gt 0 -and $targetProcessId -gt 0 -and
    $targetProcessId -ne $rootProcessId -and $ancestorProcessId -eq $targetProcessId -and
    $processName -ieq "msedgewebview2" -and $nativeChildVerified -and
    -not $offscreen -and (Bounds-Are-Valid $bounds)
}

function Verify-Embedded-WebView-Child(
  [System.Windows.Automation.AutomationElement]$root,
  [System.Windows.Automation.AutomationElement]$ancestor,
  [long]$targetProcessId,
  [long]$expectedRootHandle
) {
  try {
    $rootInfo = $root.Current
    $rootWindowHandle = Exact-Root-Uia-Window-Handle ([long]$rootInfo.NativeWindowHandle)
    if ($expectedRootHandle -le 0 -or $rootWindowHandle -ne $expectedRootHandle) { return $false }
    $ancestorInfo = $ancestor.Current
    $processId = [long]$ancestorInfo.ProcessId
    if ($processId -ne $targetProcessId) { return $false }
    $windowHandle = Exact-Root-Uia-Window-Handle ([long]$ancestorInfo.NativeWindowHandle)
    if (-not (Test-UiaExactRoot $root $expectedRootHandle)) { return $false }
    # Get-UiaAnchor combines WindowKind's IsVerifiedChildWindow test with
    # the process lineage, and is refreshed just before dispatch.
    $anchor = Get-UiaAnchor $processId $windowHandle
    $nativeChildVerified = $null -ne $anchor -and $anchor.kind -ceq "webview"
    $processName = $script:uiaScope.processNames[$processId]
    return Verify-Embedded-WebView-Child-From-Facts `
      ([long]$rootInfo.ProcessId) $processId $targetProcessId $processName `
      $nativeChildVerified ([bool]$ancestorInfo.IsOffscreen) $ancestorInfo.BoundingRectangle
  } catch {
    return $false
  }
}

# Native UIA requests always carry a single PID and HWND. There is no
# desktop enumeration, title search or MainWindowHandle fallback here.
function Should-Include-Related-Popup-From-Facts($facts) {
  if ($null -eq $facts) { return $false }
  if (-not [bool]$facts.visible -or [bool]$facts.minimized -or [bool]$facts.cloaked) { return $false }
  if ([bool]$facts.is_child) { return $false }
  if ([long]$facts.target_hwnd -eq 0 -or [long]$facts.window_handle -eq 0 -or [long]$facts.window_handle -eq [long]$facts.target_hwnd) { return $false }
  if ([long]$facts.target_pid -le 0 -or [long]$facts.resolved_pid -ne [long]$facts.target_pid) { return $false }
  $shellClasses = @(
    "shell_traywnd", "shell_secondarytraywnd", "progman", "workerw",
    "dv2controlhost", "notifyiconoverflowwindow",
    "toplevelwindowforoverflowxamlisland", "tasklistthumbnailwnd",
    "taskmanagerwindow", "multitaskingviewframe"
  )
  $className = ([string]$facts.class_name).Trim().ToLowerInvariant()
  if ($shellClasses -contains $className) { return $false }
  if ($className -eq "#32768") { return $facts.native_menu_proven -is [bool] -and $facts.native_menu_proven }
  return [long]$facts.owner_hwnd -eq [long]$facts.target_hwnd
}

function Find-Related-Popup-Roots([System.Windows.Automation.AutomationElement]$root) {
  $popups = @()
  if ($null -eq $root) {
    $script:snapshotTruncated = $true
    return $popups
  }
  try {
    $rootHandle = [IntPtr]::new((Exact-Root-Uia-Window-Handle $root.Current.NativeWindowHandle))
    if ($rootHandle -eq [IntPtr]::Zero) {
      $script:snapshotTruncated = $true
      return $popups
    }
    $expectedPid = [DccMcpNativeUi]::ResolveRealWindowProcessId($rootHandle)
    if ($expectedPid -eq 0) { $expectedPid = [uint32]$root.Current.ProcessId }
    if ($expectedPid -eq 0) {
      $script:snapshotTruncated = $true
      return $popups
    }
    $enumeration = [DccMcpNativeUi]::EnumRelatedPopupHandles($rootHandle, $expectedPid)
    if ($enumeration.Truncated) { $script:snapshotTruncated = $true }
    $handles = $enumeration.Handles
    foreach ($popupHandle in $handles) {
      if ($popupHandle -eq [IntPtr]::Zero -or $popupHandle -eq $rootHandle) { continue }
      try {
        $anchor = Get-UiaAnchor $expectedPid $popupHandle.ToInt64()
        if ($null -eq $anchor -or $anchor.kind -notin @("popup","menu")) { continue }
        $popupEl = Read-UiaRoot $popupHandle.ToInt64()
        if ($null -eq $popupEl) {
          $script:snapshotTruncated = $true
          continue
        }
        $popupRealPid = [DccMcpNativeUi]::ResolveRealWindowProcessId($popupHandle)
        if ($popupRealPid -eq 0) {
          $script:snapshotTruncated = $true
          continue
        }
        if ($popupRealPid -ne $expectedPid -or -not (Test-UiaExactRoot $popupEl $popupHandle.ToInt64())) { continue }
        if ($null -ne (Denied-Target-Reason $popupEl)) { continue }
        $popups += $popupEl
      } catch {
        $script:snapshotTruncated = $true
      }
    }
  } catch {
    $script:snapshotTruncated = $true
  }
  return $popups
}

function Get-Raw-Tree-Depth($node) {
  if ($null -eq $node) { return 0 }
  $children = @($node.children)
  if ($children.Count -eq 0) { return 1 }
  $maxChildDepth = 0
  foreach ($child in $children) {
    $maxChildDepth = [Math]::Max($maxChildDepth, (Get-Raw-Tree-Depth $child))
  }
  return 1 + $maxChildDepth
}

function Snapshot-Max-Depth() {
  if ($null -ne $script:effectiveMaxDepth) { return $script:effectiveMaxDepth }
  return [int]$payload.max_depth
}

function Test-Raw-Tree-Serialization-Risk($rawRoot, [int]$rootCount) {
  $serializationDepth = (2 * (Get-Raw-Tree-Depth $rawRoot)) + $(if ($rootCount -gt 1) { 1 } else { 0 })
  return $serializationDepth -ge 99
}

function Find-Scoped-Root() {
  $scope = $script:uiaScope
  $script:scopeError = "The exact UIA window could not be verified."
  if ($null -eq (Get-UiaAnchor $scope.pid $scope.hwnd)) { return $null }
  $windowRoot = Read-UiaRoot $scope.hwnd
  if (-not (Test-UiaExactRoot $windowRoot $scope.hwnd)) { return $null }
  $scope.hostElement = $windowRoot
  $scope.hostId = Runtime-Id $windowRoot
  $script:scopeError = $null
  $popup = Find-Owned-Standard-Menu-Popup $windowRoot
  if ($null -ne $popup) { return $popup }
  return $windowRoot
}
function Denied-Target-Reason-From-Facts($facts) {
  if (-not [bool]$facts.identity_verified) {
    return "The scoped target process identity could not be verified."
  }
  $processName = ([string]$facts.process_name).Trim().ToLowerInvariant()
  $className = ([string]$facts.class_name).Trim().ToLowerInvariant()
  $deniedProcesses = @(
    "1password", "authhost", "bitwarden", "cmd", "conhost", "consent",
    "credentialuibroker", "dashlane", "enpass", "keeperpasswordmanager",
    "keepass", "keepassxc", "lastpass", "lockapp", "logonui", "nordpass",
    "openconsole", "powershell", "powershell_ise", "pwsh", "roboform", "sechealthui",
    "securityhealthhost", "systemsettings", "windowsterminal", "wt"
  )
  $deniedClasses = @(
    "cascadia_hosting_window_class", "consolewindowclass",
    "credential dialog xaml host", "lockscreenroot"
  )
  if ($deniedProcesses -contains $processName) {
    return "System, terminal, authentication, or password-manager targets are not allowed."
  }
  if ($deniedClasses -contains $className) {
    return "System, terminal, authentication, or lock-screen windows are not allowed."
  }
  if ($processName -eq "explorer" -and $className -eq "#32770") {
    return "The Windows Run dialog is not an allowed ui_control target."
  }
  return $null
}

function Denied-Target-Reason([System.Windows.Automation.AutomationElement]$element) {
  try {
    $processId = [long]$element.Current.ProcessId
    if ($script:uiaScope.processes[$processId] -le 0) {
      return Denied-Target-Reason-From-Facts @{identity_verified = $false}
    }
    if (-not $script:uiaScope.processNames.ContainsKey($processId)) {
      $script:uiaScope.processNames[$processId] = Read-UiaProcessName $processId
    }
    $processName = $script:uiaScope.processNames[$processId]
    return Denied-Target-Reason-From-Facts @{
      identity_verified = $true
      process_name = $processName
      class_name = [string]$element.Current.ClassName
    }
  } catch {
    return Denied-Target-Reason-From-Facts @{identity_verified = $false}
  }
}

function Denied-Action-Ancestry-Reason(
  [bool]$rootReached,
  [bool]$crossProcess,
  [bool]$webViewProven,
  [bool]$targetOffscreen,
  $targetBounds
) {
  if (-not $rootReached) { return "The mutation target is outside the scoped UI Automation root." }
  if ($crossProcess -and -not $webViewProven) {
    return "Cross-process descendant controls are not allowed mutation targets."
  }
  if ($crossProcess -and ($targetOffscreen -or -not (Bounds-Are-Valid $targetBounds))) {
    return "The embedded WebView mutation target is offscreen or its bounds could not be verified."
  }
  return $null
}

function Denied-Action-Target-Reason(
  [System.Windows.Automation.AutomationElement]$root,
  [System.Windows.Automation.AutomationElement]$target
) {
  try {
    $rootProcessId = [int]$root.Current.ProcessId
    if ($rootProcessId -le 0) {
      return "The scoped target process boundary could not be verified."
    }
    $current = $target
    $targetInfo = $target.Current
    $targetProcessId = [int]$targetInfo.ProcessId
    $targetWindowHandle = [long]$targetInfo.NativeWindowHandle
    $rootReached = $false
    $crossProcess = $false
    $webViewAncestor = $null
    for ($depth = 0; $depth -lt 512 -and $null -ne $current; $depth++) {
      $currentInfo = $current.Current
      $currentProcessId = [int]$currentInfo.ProcessId
      if ($depth -eq 0 -and $currentProcessId -ne $targetProcessId) {
        return "The mutation target security boundary could not be verified."
      }
      if ([bool]$currentInfo.IsPassword) {
        return "Password controls are not allowed mutation targets."
      }
      if ([string]$payload.action.action -eq "set_text" -and (Has-Authentication-Secret-Marker $current)) {
        return "Authentication secret fields must be handed off to the user."
      }
      $deniedReason = Denied-Target-Reason $current
      if ($null -ne $deniedReason) { return $deniedReason }
      if ($currentProcessId -ne $rootProcessId) {
        $crossProcess = $true
        if ($currentProcessId -ne $targetProcessId -or $currentProcessId -le 0) {
          return "Cross-process descendant controls are not allowed mutation targets."
        }
        if ($null -eq $webViewAncestor -and [long]$currentInfo.NativeWindowHandle -ne 0) {
          $webViewAncestor = $current
        }
      }
      if (Same-UiaElement $current $root) {
        $rootReached = $true
        break
      }
      $current = Read-UiaParent $current
    }
    $webViewProven = $false
    $targetOffscreen = $false
    $targetBounds = $null
    if ($rootReached -and $null -ne $webViewAncestor) {
      $handles = @(As-Array $payload.scope.window_handles)
      if ($handles.Count -eq 1 -and
          (Verify-Embedded-WebView-Child $root $webViewAncestor $targetProcessId ([long]$handles[0]))) {
        $targetInfo = $target.Current
        $targetOffscreen = [bool]$targetInfo.IsOffscreen
        $targetBounds = $targetInfo.BoundingRectangle
        $webViewProven = [int]$targetInfo.ProcessId -eq $targetProcessId -and
          [long]$targetInfo.NativeWindowHandle -eq $targetWindowHandle
      }
    }
    return Denied-Action-Ancestry-Reason $rootReached $crossProcess $webViewProven $targetOffscreen $targetBounds
  } catch {
    return "The mutation target security boundary could not be verified."
  }
}

function Find-By-Id($element, [string]$controlId, [int]$depth, [string]$path) {
  if ($null -eq $element) { return $null }
  $runtimeId = Runtime-Id $element
  $candidateId = if ([string]::IsNullOrWhiteSpace($runtimeId)) { "uia:path:$path" } else { "uia:$runtimeId" }
  if ($candidateId -eq $controlId) { return $element }
  if ($depth -ge $payload.max_depth) { return $null }
  try {
    $items = $element.FindAll($ChildScope, $TrueCondition)
    for ($i = 0; $i -lt $items.Count; $i++) {
      $found = Find-By-Id $items.Item($i) $controlId ($depth + 1) "$path.$i"
      if ($null -ne $found) { return $found }
    }
  } catch {}
  return $null
}

# Path hints are a bounded, process-local accelerator for repeated actions in
# the same window.  They never authorize an action: the resolved element still
# goes through the normal fence and scope checks, and a miss falls back to the
# complete tree walk.  UIA runtime ids remain the authoritative control id.
if ($null -eq $script:controlPathCache) {
  $script:controlPathCache = @{}
}

function Find-By-Path($element, [string]$path) {
  if ($null -eq $element -or $path -notmatch '^0(?:\.\d+)*$') { return $null }
  $current = $element
  $indices = $path.Split('.')
  for ($i = 1; $i -lt $indices.Length; $i++) {
    try {
      $position = [int]$indices[$i]
      # FindFirst visits the same raw children in the same order. Do not
      # materialize every sibling on a first-child path. The caller checks
      # the runtime ID, target ancestry and action fence before dispatch.
      if ($position -eq 0) {
        $current = $current.FindFirst($ChildScope, $TrueCondition)
        if ($null -eq $current) { return $null }
      } else {
        $items = $current.FindAll($ChildScope, $TrueCondition)
        if ($position -ge $items.Count) { return $null }
        $current = $items.Item($position)
      }
    } catch { return $null }
  }
  return $current
}

function Control-Cache-Key([string]$controlId) {
  return "{0}:{1}:{2}" -f ($payload.scope.process_ids -join ","), ($payload.scope.window_handles -join ","), $controlId
}

function Get-PatternTimeoutMs($rawTimeout) {
  $timeout = 2500
  if ($null -ne $rawTimeout) {
    try { $timeout = [int]$rawTimeout } catch { $timeout = 2500 }
  }
  if ($timeout -lt 50) { return 50 }
  if ($timeout -gt 10000) { return 10000 }
  return $timeout
}

function Invoke-UiaPatternWithTimeout([string]$scriptBody, $targetArg, [int]$timeoutMs) {
  $rs = $null
  $ps = $null
  # Each trusted pattern script calls one .NET method on the supplied
  # object. It does not require the full set of Windows PowerShell snap-ins.
  # Keep a private MTA per invocation so a modal call cannot stall the next.
  $deferred = $false
  try {
    $state = [System.Management.Automation.Runspaces.InitialSessionState]::CreateDefault2()
    $rs = [runspacefactory]::CreateRunspace($state)
    $rs.ApartmentState = [System.Threading.ApartmentState]::MTA
    $rs.ThreadOptions = [System.Management.Automation.Runspaces.PSThreadOptions]::UseNewThread
    $rs.Open()
    $ps = [powershell]::Create()
    $ps.Runspace = $rs
    $null = $ps.AddScript($scriptBody).AddArgument($targetArg)
    $async = $ps.BeginInvoke()
    if (-not $async.AsyncWaitHandle.WaitOne($timeoutMs)) {
      # The background callback owns disposal until the COM call returns.
      [DccCuaUiaTimeoutCleanup]::Schedule($async, $ps, $rs)
      $deferred = $true
      return @{
        completed = $false
        status = "pending"
        modal_may_have_opened = $true
        via = "ui-automation"
        timeout_ms = $timeoutMs
      }
    }
    $output = $ps.EndInvoke($async)
    if ($ps.HadErrors -and $ps.Streams.Error.Count -gt 0) {
      throw $ps.Streams.Error[0].Exception
    }
    return @{ completed = $true; value = $output }
  } finally {
    if (-not $deferred) {
      if ($null -ne $ps) { try { $ps.Dispose() } catch {} }
      if ($null -ne $rs) { try { $rs.Dispose() } catch {} }
    }
  }
}

function Check-ElementEnabled($element) {
  $isEnabled = $true
  try {
    if ($null -ne $element -and $null -ne $element.Current -and $null -ne $element.Current.IsEnabled) {
      $isEnabled = [bool]$element.Current.IsEnabled
    }
  } catch {
    $isEnabled = $true
  }
  if (-not $isEnabled) {
    return @{
      ok = $false
      error = "control_disabled"
      no_raw_fallback = $true
      message = "Target UIA control is disabled and cannot be invoked."
    }
  }
  return @{ ok = $true }
}

function Get-Native-Edit-Preparation-Route($info, $rootInfo, [long]$expectedHandle, [bool]$valuePatternAvailable, [bool]$canSetNativeEditText) {
  # Identity drift invalidates the confirmed target. Properties that only make
  # the fast path unsuitable continue through ordinary UIA.
  if ([bool]$info.IsPassword -or [string]$info.ClassName -cne "Edit" -or
      [int]$info.ProcessId -ne [int]$rootInfo.ProcessId -or
      [long]$info.NativeWindowHandle -ne $expectedHandle) {
    return @{ok = $false; error = "stale_observation"; message = "Native Edit identity changed."}
  }
  if (-not [bool]$info.IsEnabled -or -not [bool]$rootInfo.IsEnabled -or
      [bool]$info.IsOffscreen -or
      ($info.ControlType -ne [System.Windows.Automation.ControlType]::Edit -and
       $info.ControlType -ne [System.Windows.Automation.ControlType]::Pane) -or
      -not $canSetNativeEditText) {
    return @{ok = $true; route = "uia_act"}
  }
  if ($valuePatternAvailable) {
    return @{ok = $true; route = "value_pattern"}
  }
  return @{ok = $true; route = "native_edit"; handle = [long]$info.NativeWindowHandle; pid = [int]$info.ProcessId}
}

function Get-Native-Edit-Preparation-Route-From-Facts($facts) {
  $info = [pscustomobject]@{
    IsPassword = [bool]$facts.is_password; ClassName = [string]$facts.class_name
    ProcessId = [int]$facts.process_id; NativeWindowHandle = [long]$facts.native_window_handle
    IsEnabled = [bool]$facts.enabled; IsOffscreen = [bool]$facts.offscreen
    ControlType = [string]$facts.control_type
  }
  $root = [pscustomobject]@{ ProcessId = [int]$facts.root_process_id; IsEnabled = [bool]$facts.root_enabled }
  if ($info.ControlType -eq "ControlType.Edit") { $info.ControlType = [System.Windows.Automation.ControlType]::Edit }
  elseif ($info.ControlType -eq "ControlType.Pane") { $info.ControlType = [System.Windows.Automation.ControlType]::Pane }
  else { $info.ControlType = [System.Windows.Automation.ControlType]::Document }
  return Get-Native-Edit-Preparation-Route $info $root ([long]$facts.expected_handle) ([bool]$facts.value_pattern) ([bool]$facts.can_set)
}

function Format-ActActionResponse($actionResult, $beforeFocus, $target) {
  if (-not [bool]$actionResult.ok) {
    $failedResponse = @{
      ok = $false
      error = $actionResult.error
      message = $actionResult.message
      before_focus_runtime_id = $beforeFocus
    }
    if ($actionResult.ContainsKey("requested_value")) {
      $failedResponse.requested_value = $actionResult.requested_value
    }
    if ($actionResult.ContainsKey("observed_value")) {
      $failedResponse.observed_value = $actionResult.observed_value
    }
    if ($actionResult.ContainsKey("suggested_fallback")) {
      $failedResponse.suggested_fallback = $actionResult.suggested_fallback
    }
    if ($actionResult.ContainsKey("no_raw_fallback")) {
      $failedResponse.no_raw_fallback = $actionResult.no_raw_fallback
    }
    if ($actionResult.error -eq "set_value_noop" -and $null -ne $target) {
      $afterFocusElement = $null
      try {
        $afterFocusElement = Get-ScopedFocus $script:traversalRoot
        if ($null -ne $afterFocusElement) {
          $failedResponse.after_focus_runtime_id = Runtime-Id $afterFocusElement
        }
      } catch {}
      $previousScopeFocus = $script:scopeFocus
      try {
        $script:scopeFocus = $afterFocusElement
        $failedResponse.control = Element-Raw $target 0 "target" (Resolve-Maya-Warning-Context-From-Ancestors $target) $payload.expected_owner
      } catch {} finally {
        $script:scopeFocus = $previousScopeFocus
      }
    }
    return $failedResponse
  }
  if ($actionResult.status -eq "pending") {
    $pendingResponse = @{
      ok = $true
      status = "pending"
      modal_may_have_opened = [bool]$actionResult.modal_may_have_opened
      via = if ($actionResult.ContainsKey("via") -and -not [string]::IsNullOrWhiteSpace([string]$actionResult.via)) {
        [string]$actionResult.via
      } else {
        "ui-automation"
      }
      message = $actionResult.message
      before_focus_runtime_id = $beforeFocus
    }
    if ($actionResult.ContainsKey("timeout_ms")) {
      $pendingResponse.timeout_ms = [int]$actionResult.timeout_ms
    }
    return $pendingResponse
  }
  $afterFocusElement = $null
  $afterFocus = $null
  try {
    $afterFocusElement = Get-ScopedFocus $script:traversalRoot
    if ($null -ne $afterFocusElement) {
      $afterFocus = Runtime-Id $afterFocusElement
    }
  } catch {}
  $control = $null
  if ($null -ne $target) {
    $previousScopeFocus = $script:scopeFocus
    try {
      $script:scopeFocus = $afterFocusElement
      $control = Element-Raw $target 0 "target" (Resolve-Maya-Warning-Context-From-Ancestors $target) $payload.expected_owner
    } catch {} finally {
      $script:scopeFocus = $previousScopeFocus
    }
  }
  return @{
    ok = $true
    message = $actionResult.message
    before_focus_runtime_id = $beforeFocus
    after_focus_runtime_id = $afterFocus
    control = $control
  }
}

function Evaluate-PatternTimeoutAndDisabledFixture($facts) {
  $projectActResponse = $null -ne $facts -and ($facts.PSObject.Properties.Name -contains "project_act_response") -and [bool]$facts.project_act_response
  if ($null -ne $facts -and ($facts.PSObject.Properties.Name -contains "enabled") -and (-not [bool]$facts.enabled)) {
    $rawDisabled = @{
      ok = $false
      error = "control_disabled"
      no_raw_fallback = $true
      message = "Target UIA control is disabled and cannot be invoked."
    }
    if ($projectActResponse) {
      return Format-ActActionResponse $rawDisabled $null $null
    }
    return $rawDisabled
  }
  $sleepMs = 0
  if ($null -ne $facts -and $null -ne $facts.sleep_ms) { $sleepMs = [int]$facts.sleep_ms }
  $timeoutMs = Get-PatternTimeoutMs ($facts.timeout_ms)
  $outcome = Invoke-UiaPatternWithTimeout 'param($ms) if ($ms -gt 0) { [System.Threading.Thread]::Sleep($ms) }; return "ok"' $sleepMs $timeoutMs
  if (-not [bool]$outcome.completed) {
    $rawPending = @{
      ok = $true
      status = "pending"
      modal_may_have_opened = $true
      via = "ui-automation"
      timeout_ms = [int]$outcome.timeout_ms
      message = "UIA InvokePattern timed out; a modal dialog may have opened. Take a fresh snapshot."
    }
    if ($projectActResponse) {
      return Format-ActActionResponse $rawPending $null $null
    }
    return $rawPending
  }
  $rawCompleted = @{ ok = $true; status = "completed"; modal_may_have_opened = $false; message = "invoked control" }
  if ($projectActResponse) {
    return Format-ActActionResponse $rawCompleted $null $null
  }
  return $rawCompleted
}

function Invoke-LegacyDefaultAction($element, [int]$timeoutMs = 2500) {
  try {
    $pattern = $null
    if (-not $element.TryGetCurrentPattern(
      [System.Windows.Automation.LegacyIAccessiblePattern]::Pattern,
      [ref]$pattern
    )) { return @{ matched = $false } }
    $outcome = Invoke-UiaPatternWithTimeout 'param($pattern) $pattern.DoDefaultAction()' $pattern $timeoutMs
    if (-not [bool]$outcome.completed) {
      return @{
        matched = $true
        pending = $true
        timeout_ms = [int]$outcome.timeout_ms
      }
    }
    return @{ matched = $true; pending = $false }
  } catch {
    return @{ matched = $false }
  }
}

function Expand-Collapse-Click-Operation-From-State([string]$state) {
  switch ($state) {
    "Collapsed" { return "expand" }
    "Expanded" { return "collapse" }
    "PartiallyExpanded" { return "collapse" }
    default { return "unsupported" }
  }
}

function Invoke-ExpandCollapseClick($element) {
  try {
    $pattern = $null
    if (-not $element.TryGetCurrentPattern(
      [System.Windows.Automation.ExpandCollapsePattern]::Pattern,
      [ref]$pattern
    )) { return $null }
    $operation = Expand-Collapse-Click-Operation-From-State ([string]$pattern.Current.ExpandCollapseState)
    if ($operation -eq "expand") {
      $pattern.Expand()
      return @{ok = $true; message = "expanded control"}
    }
    if ($operation -eq "collapse") {
      $pattern.Collapse()
      return @{ok = $true; message = "collapsed control"}
    }
    return $null
  } catch {
    return @{ok = $false; fallback = $true; error = "expand_collapse_failed"; message = "Expand/collapse was unavailable."}
  }
}

function Exact-Root-Uia-Window-Handle([long]$windowHandle) {
  # UIA exposes HWND as signed Int32; preserve its native low bits without changing the granted HWND.
  if ($windowHandle -ge [int]::MinValue -and $windowHandle -lt 0) {
    return ($windowHandle -band 4294967295L)
  }
  return $windowHandle
}

function Exact-Root-Focus-Allowed-From-Facts($facts) {
  if ($null -eq $facts) { return $false }
  foreach ($name in @(
    "ready", "expected_process_id", "expected_window_handle", "process_id",
    "window_handle", "control_type", "keyboard_focusable", "enabled",
    "visible", "offscreen", "minimized", "same_root"
  )) {
    if ($null -eq $facts.PSObject.Properties[$name]) { return $false }
  }
  foreach ($name in @("ready", "keyboard_focusable", "enabled", "visible", "offscreen", "minimized", "same_root")) {
    if ($facts.$name -isnot [bool]) { return $false }
  }
  foreach ($name in @("expected_process_id", "expected_window_handle", "process_id", "window_handle")) {
    if ($facts.$name -isnot [int] -and $facts.$name -isnot [long]) { return $false }
  }
  if ($facts.control_type -isnot [string]) { return $false }
  return (
    $facts.ready -and
    [long]$facts.expected_process_id -gt 0 -and
    [long]$facts.expected_window_handle -gt 0 -and
    $facts.process_id -eq $facts.expected_process_id -and
    (Exact-Root-Uia-Window-Handle ([long]$facts.window_handle)) -eq [long]$facts.expected_window_handle -and
    $facts.control_type -ceq "ControlType.Window" -and
    $facts.keyboard_focusable -and
    $facts.enabled -and
    $facts.visible -and
    -not $facts.offscreen -and
    -not $facts.minimized -and
    $facts.same_root
  )
}

function Root-Focus-Result([bool]$ok, [string]$status, [string]$errorCode, [bool]$attempted) {
  $result = @{
    ok = $ok
    root_focus_status = $status
    focus_attempted = $attempted
    provider_completed = $ok
  }
  if (-not $ok) {
    $result.error = $errorCode
    $result.message = "The exact root could not be focused."
  }
  return $result
}

function Exact-Root-Focus-Scope-Is-Valid($scope) {
  if ($null -eq $scope -or $null -eq $scope.PSObject.Properties["process_ids"] -or
      $null -eq $scope.PSObject.Properties["window_handles"] -or
      $null -eq $scope.PSObject.Properties["allow_owned_standard_menu_popup"]) { return $false }
  $processIds = As-Array $scope.process_ids
  $windowHandles = As-Array $scope.window_handles
  if ($processIds.Count -ne 1 -or $windowHandles.Count -ne 1) { return $false }
  if (($processIds[0] -isnot [int] -and $processIds[0] -isnot [long]) -or
      ($windowHandles[0] -isnot [int] -and $windowHandles[0] -isnot [long])) { return $false }
  if ([long]$processIds[0] -le 0 -or [long]$windowHandles[0] -le 0) { return $false }
  return (($scope.allow_owned_standard_menu_popup -is [bool]) -and -not $scope.allow_owned_standard_menu_popup)
}

function Exact-Root-Focus-Facts(
  [System.Windows.Automation.AutomationElement]$root,
  [long]$expectedProcessId,
  [long]$expectedWindowHandle
) {
  $current = $root.Current
  $currentHandle = [IntPtr]::new([long](Exact-Root-Uia-Window-Handle $current.NativeWindowHandle))
  $expectedHandle = [IntPtr]::new($expectedWindowHandle)
  $expectedRoot = [System.Windows.Automation.AutomationElement]::FromHandle($expectedHandle)
  return [pscustomobject]@{
    ready = $true
    expected_process_id = $expectedProcessId
    expected_window_handle = $expectedWindowHandle
    process_id = [long]$current.ProcessId
    window_handle = $currentHandle.ToInt64()
    control_type = [string]$current.ControlType.ProgrammaticName
    keyboard_focusable = [bool]$current.IsKeyboardFocusable
    enabled = [bool]$current.IsEnabled
    visible = [bool][DccMcpNativeUi]::IsWindowVisible($currentHandle)
    offscreen = [bool]$current.IsOffscreen
    minimized = [bool][DccMcpNativeUi]::IsIconic($currentHandle)
    same_root = ($currentHandle -eq $expectedHandle) -and
      [System.Windows.Automation.Automation]::Compare($root, $expectedRoot)
  }
}

function Invoke-Exact-Root-Focus() {
  if (-not (Exact-Root-Focus-Scope-Is-Valid $payload.scope)) {
    return (Root-Focus-Result $false "prerequisite_rejected" "invalid_target" $false)
  }
  $processIds = As-Array $payload.scope.process_ids
  $windowHandles = As-Array $payload.scope.window_handles
  $expectedProcessId = [long]$processIds[0]
  $expectedWindowHandle = [long]$windowHandles[0]
  $root = Find-Scoped-Root
  if ($null -eq $root) {
    return (Root-Focus-Result $false "prerequisite_rejected" "invalid_target" $false)
  }
  $deniedTargetReason = Denied-Target-Reason $root
  if ($null -ne $deniedTargetReason) {
    return (Root-Focus-Result $false "prerequisite_rejected" "permission_denied" $false)
  }
  if (-not (Matches-Expected-Fence $root $payload.expected_fence)) {
    return (Root-Focus-Result $false "prerequisite_rejected" "stale_observation" $false)
  }
  $deniedActionTargetReason = Denied-Action-Target-Reason $root $root
  if ($null -ne $deniedActionTargetReason) {
    return (Root-Focus-Result $false "prerequisite_rejected" "permission_denied" $false)
  }
  $facts = Exact-Root-Focus-Facts $root $expectedProcessId $expectedWindowHandle
  if (-not (Exact-Root-Focus-Allowed-From-Facts $facts)) {
    $identityMatches = $facts.ready -and
      $facts.process_id -eq $facts.expected_process_id -and
      $facts.window_handle -eq $facts.expected_window_handle -and
      $facts.control_type -ceq "ControlType.Window" -and $facts.same_root
    $notFocusable = $identityMatches -and -not $facts.keyboard_focusable
    $status = if ($notFocusable) { "not_focusable" } else { "prerequisite_rejected" }
    $errorCode = if ($notFocusable) { "not_focusable" } else { "invalid_target" }
    return (Root-Focus-Result $false $status $errorCode $false)
  }
  $script:rootFocusAttempted = $true
  try {
    $root.SetFocus()
    return (Root-Focus-Result $true "completed" "" $true)
  } catch {
    return (Root-Focus-Result $false "provider_rejected" "provider_rejected" $true)
  }
}

function Test-SetText-Readback-OrdinalEqual([string]$left, [string]$right) {
  # PowerShell -ceq is culture-aware and can treat canonically equivalent
  # Unicode (e.g. "e" + combining acute vs precomposed U+00E9) as equal.
  # UIA set-value verification needs exact code-unit equality.
  return [string]::Equals($left, $right, [System.StringComparison]::Ordinal)
}

function Remove-One-Trailing-Newline([string]$value) {
  # Remove one complete newline unit, not one character: CRLF must go as a
  # pair. TextPattern may expose one extra renderer newline after the value.
  if ($value.EndsWith("`r`n")) { return $value.Substring(0, $value.Length - 2) }
  if ($value.EndsWith("`r") -or $value.EndsWith("`n")) { return $value.Substring(0, $value.Length - 1) }
  return $value
}

function Evaluate-SetText-Readback-From-Facts($facts) {
  $requested = if ($null -eq $facts.requested_value) { "" } else { [string]$facts.requested_value }
  $redact = [bool]$facts.redact_value
  $hasValuePattern = [bool]$facts.value_pattern_available -and ($facts.value_pattern_value -is [string])
  $hasTextPattern = [bool]$facts.text_pattern_available -and ($facts.text_pattern_value -is [string])

  if ($hasValuePattern -and (Test-SetText-Readback-OrdinalEqual ([string]$facts.value_pattern_value) $requested)) {
    return @{ok = $true; message = "set text"; readable = $true}
  }
  if ($hasTextPattern) {
    $textValue = [string]$facts.text_pattern_value
    if (Test-SetText-Readback-OrdinalEqual $textValue $requested) {
      return @{ok = $true; message = "set text"; readable = $true}
    }
    if (-not $requested.EndsWith("`r") -and -not $requested.EndsWith("`n")) {
      $trimmedOneNewline = Remove-One-Trailing-Newline $textValue
      if (Test-SetText-Readback-OrdinalEqual $trimmedOneNewline $requested) {
        return @{ok = $true; message = "set text"; readable = $true}
      }
    }
  }
  if (-not $hasValuePattern -and -not $hasTextPattern) {
    return @{ok = $true; message = "set text"; readable = $false}
  }
  $observed = if ($hasValuePattern) {
    [string]$facts.value_pattern_value
  } else {
    [string]$facts.text_pattern_value
  }
  $reportedRequested = if ($redact) { "[REDACTED]" } else { $requested }
  $reportedObserved = if ($redact) { "[REDACTED]" } else { $observed }
  return @{
    ok = $false
    error = "set_value_noop"
    message = "ValuePattern.SetValue succeeded but the control value did not match the requested text"
    requested_value = $reportedRequested
    observed_value = $reportedObserved
    suggested_fallback = "type --focused"
    readable = $true
  }
}

function Read-SetText-Readback-Sample(
  [System.Windows.Automation.AutomationElement]$element,
  $valuePattern,
  [string]$requestedValue,
  [bool]$redactValue
) {
  $valuePatternAvailable = $false
  $valuePatternValue = $null
  try {
    $liveValue = $valuePattern.Current.Value
    if ($liveValue -is [string]) {
      $valuePatternAvailable = $true
      $valuePatternValue = $liveValue
    }
  } catch {}

  $textPatternAvailable = $false
  $textPatternValue = $null
  if (-not ($valuePatternAvailable -and (Test-SetText-Readback-OrdinalEqual $valuePatternValue $requestedValue))) {
    try {
      $textPattern = $null
      if ($element.TryGetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern, [ref]$textPattern)) {
        $docRange = $textPattern.DocumentRange
        if ($null -ne $docRange) {
          $liveText = $docRange.GetText(-1)
          if ($liveText -is [string]) {
            $textPatternAvailable = $true
            $textPatternValue = $liveText
          }
        }
      }
    } catch {}
  }

  return (Evaluate-SetText-Readback-From-Facts @{
    requested_value = $requestedValue
    value_pattern_available = $valuePatternAvailable
    value_pattern_value = $valuePatternValue
    text_pattern_available = $textPatternAvailable
    text_pattern_value = $textPatternValue
    redact_value = $redactValue
  })
}

function Select-SetText-Readback-PollResult($current, $lastReadableMismatch, [bool]$currentReadable) {
  # A transient unreadable sample evaluates as ok, but must not erase a
  # mismatch already confirmed from a readable sample. Keep the last readable
  # mismatch until a later readable sample matches (or the window expires).
  if (-not $currentReadable) {
    if ($null -ne $lastReadableMismatch) { return $lastReadableMismatch }
    return $current
  }
  return $current
}

function Resolve-SetText-Readback-Poll-From-Samples($samples) {
  # Deterministic projection of the bounded settle loop for regression tests.
  # Each sample is a fact set with a `readable` flag and shares the same
  # evaluation + selection helpers used by the live polling loop.
  $lastMismatch = $null
  $result = @{ok = $true; message = "set text"}
  foreach ($sample in (As-Array $samples)) {
    $readable = [bool]$sample.readable
    $current = Evaluate-SetText-Readback-From-Facts $sample
    $result = Select-SetText-Readback-PollResult $current $lastMismatch $readable
    if (-not [bool]$result.ok) { $lastMismatch = $result }
  }
  return $result
}

function Verify-SetText-Readback(
  [System.Windows.Automation.AutomationElement]$element,
  $valuePattern,
  [string]$requestedValue,
  [int]$settleTimeoutMs = 750,
  [int]$pollIntervalMs = 25
) {
  $isPassword = $false
  try { $isPassword = [bool]$element.Current.IsPassword } catch { $isPassword = $true }
  $redactValue = $isPassword -or (Has-Authentication-Secret-Marker $element)

  # Synchronous controls match immediately at 0ms; deferred/async controls
  # (such as WPF dispatcher-committed inputs) get a short bounded settle window.
  $stopwatch = [System.Diagnostics.Stopwatch]::StartNew()
  $result = Read-SetText-Readback-Sample $element $valuePattern $requestedValue $redactValue
  $lastReadableMismatch = if (-not [bool]$result.ok -and [bool]$result.readable) { $result } else { $null }
  while (-not [bool]$result.ok -and $stopwatch.ElapsedMilliseconds -lt $settleTimeoutMs) {
    $remainingMs = $settleTimeoutMs - [int]$stopwatch.ElapsedMilliseconds
    if ($remainingMs -le 0) { break }
    $sleepMs = [Math]::Min($pollIntervalMs, $remainingMs)
    Start-Sleep -Milliseconds $sleepMs
    $sample = Read-SetText-Readback-Sample $element $valuePattern $requestedValue $redactValue
    $sampleReadable = [bool]$sample.readable
    $result = Select-SetText-Readback-PollResult $sample $lastReadableMismatch $sampleReadable
    if (-not [bool]$result.ok -and $sampleReadable) { $lastReadableMismatch = $result }
  }
  # `readable` is an internal polling marker; do not expose it on the wire.
  if ($result.ContainsKey("readable")) { $result.Remove("readable") }
  return $result
}

function Test-Live-Dialog-Control([string]$automationId, [string]$role, [string]$className) {
  # snapshot::role maps native Pane controls by Win32 class. The ID alone
  # cannot distinguish the two 1148 wrappers from their filename Edit.
  $generic = [string]::IsNullOrEmpty($role) -or $role -ceq "ControlType.Pane"
  if ($automationId -ceq "1148") {
    return $className -ieq "Edit" -and ($generic -or $role -ceq "ControlType.Edit")
  }
  if ($automationId -ceq "1136") {
    return ($className -iin @("ComboBox", "ComboBoxEx32")) -and ($generic -or $role -ceq "ControlType.ComboBox")
  }
  return $false
}

function Find-Live-By-AutomationId($root, [string]$automationId) {
  if ($null -eq $root -or [string]::IsNullOrEmpty($automationId)) { return $null }
  $queue = [System.Collections.Generic.Queue[object]]::new()
  $queue.Enqueue(@($root, 0))
  $visited = 0
  while ($queue.Count -gt 0 -and $visited -lt 5000) {
    $item = $queue.Dequeue()
    $node = $item[0]
    $depth = [int]$item[1]
    $visited++
    try {
      $info = $node.Current
      if ([string]$info.AutomationId -ceq $automationId) {
        if (Test-Live-Dialog-Control -automationId $automationId -role $info.ControlType.ProgrammaticName -className $info.ClassName) {
          return $node
        }
      }
    } catch {}
    if ($depth -ge 16) { continue }
    try {
      $children = $node.FindAll($ChildScope, $TrueCondition)
      for ($i = 0; $i -lt $children.Count; $i++) { $queue.Enqueue(@($children.Item($i), ($depth + 1))) }
    } catch {}
  }
  return $null
}

function Get-FilterLabelScalarCount([string]$text) {
  # Core caps filter labels by Unicode scalar count (Rust chars()), while .NET
  # Length counts UTF-16 code units. Treat a valid surrogate pair as one
  # scalar so supplementary characters do not make a readable filter look
  # oversized at dispatch time.
  $count = 0
  for ($i = 0; $i -lt $text.Length; $i++) {
    $code = [int][char]$text[$i]
    if ($code -ge 0xD800 -and $code -le 0xDBFF -and ($i + 1) -lt $text.Length) {
      $low = [int][char]$text[$i + 1]
      if ($low -ge 0xDC00 -and $low -le 0xDFFF) { $i++ }
    }
    $count++
  }
  return $count
}

function Resolve-Live-FileDialog-Filter($value, [string]$name, [bool]$isComboBox) {
  # Native #32770 pickers may expose the selected filter only through the
  # ComboBox Name. A conflicting, readable Value must win over a stale Name.
  if ($value -is [string] -and -not [string]::IsNullOrWhiteSpace($value)) {
    $trimmed = $value.Trim()
    if ((Get-FilterLabelScalarCount $trimmed) -gt 512) { return $null }
    return $trimmed
  }
  if (-not $isComboBox -or [string]::IsNullOrWhiteSpace($name)) { return $null }
  $label = $name.Trim()
  if ((Get-FilterLabelScalarCount $label) -gt 512) { return $null }
  if ($label.Contains(".") -or $label.Contains("*") -or $label -ieq "All files") {
    return $label
  }
  return $null
}

function Read-Live-Filter-Descendant($combo, $root) {
  # Core's snapshot_filter_label also accepts the filter from a descendant
  # Edit/Text node in pre-order DFS when the 1136 ComboBox name is only
  # "File name". Mirror that traversal and fallback readback here so
  # dispatch-time validation agrees with the snapshot.
  if ($null -eq $combo -or $null -eq $root) { return $null }
  $expectedPid = [int]$root.Current.ProcessId
  $stack = [System.Collections.Generic.Stack[object]]::new()
  $stack.Push(@($combo, 0))
  $visited = 0
  while ($stack.Count -gt 0 -and $visited -lt 5000) {
    $item = $stack.Pop()
    $node = $item[0]
    $depth = [int]$item[1]
    $visited++
    try {
      $info = $node.Current
      if ([bool]$info.IsPassword -or [int]$info.ProcessId -le 0 -or
          [int]$info.ProcessId -ne $expectedPid) { continue }
      $value = $null
      $pattern = $null
      if ($node.TryGetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern, [ref]$pattern)) {
        try { $value = $pattern.Current.Value } catch {}
      }
      if ($null -eq $value -and (Get-Command Try-Get-NativeEditText -ErrorAction SilentlyContinue)) {
        $value = Try-Get-NativeEditText -element $node
      }
      $label = Resolve-Live-FileDialog-Filter -value $value -name $info.Name -isComboBox $true
      if (-not [string]::IsNullOrEmpty($label)) { return $label }
    } catch {}
    if ($depth -ge 16) { continue }
    try {
      $children = $node.FindAll($ChildScope, $TrueCondition)
      for ($i = $children.Count - 1; $i -ge 0; $i--) {
        $stack.Push(@($children.Item($i), ($depth + 1)))
      }
    } catch {}
  }
  return $null
}

function Read-Live-FileDialog-Text($root, [string]$automationId) {
  $element = Find-Live-By-AutomationId -root $root -automationId $automationId
  if ($null -eq $element) { return $null }
  try {
    $info = $element.Current
    if ([bool]$info.IsPassword -or [int]$info.ProcessId -le 0 -or
        [int]$info.ProcessId -ne [int]$root.Current.ProcessId -or
        [string]$info.AutomationId -cne $automationId -or
        -not (Test-Live-Dialog-Control -automationId $automationId -role $info.ControlType.ProgrammaticName -className $info.ClassName)) {
      return $null
    }
    $value = $null
    $pattern = $null
    if ($element.TryGetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern, [ref]$pattern)) {
      try { $value = $pattern.Current.Value } catch { return $null }
    }
    if ($automationId -ceq "1136") {
      $resolved = Resolve-Live-FileDialog-Filter -value $value -name $info.Name -isComboBox $true
      if (-not [string]::IsNullOrEmpty($resolved)) { return $resolved }
      return Read-Live-Filter-Descendant -combo $element -root $root
    }
    if ($value -is [string]) { return $value }
    # Native dialog Edit controls often lack ValuePattern; use the guarded
    # helper that rechecks live IsPassword/ES_PASSWORD before reading.
    return Try-Get-NativeEditText -element $element
  } catch {}
  return $null
}

function File-Dialog-Path-Matches($live, [string]$expected) {
  if ($null -eq $live) { return $false }
  return ([string]$live).TrimEnd("`r", "`n").Equals($expected, [System.StringComparison]::Ordinal)
}

function File-Dialog-Filter-Matches($live, [string]$expected) {
  if ($null -eq $live) { return $false }
  return ([string]$live).ToLowerInvariant().Contains($expected.ToLowerInvariant())
}

function Confirm-FileDialog-Expectations($root) {
  $expectedPath = [string]$payload.action.expected_file_path
  $expectedFilter = [string]$payload.action.expected_filter
  if ([string]::IsNullOrEmpty($expectedPath) -and [string]::IsNullOrEmpty($expectedFilter)) {
    return @{ok = $true}
  }
  if (-not [string]::IsNullOrEmpty($expectedPath)) {
    $live = Read-Live-FileDialog-Text -root $root -automationId "1148"
    if (-not (File-Dialog-Path-Matches $live $expectedPath)) {
      return @{ok = $false; error = "stale_observation"; message = "The file name changed before confirmation; refusing to click Open."}
    }
  }
  if (-not [string]::IsNullOrEmpty($expectedFilter)) {
    $liveFilter = Read-Live-FileDialog-Text -root $root -automationId "1136"
    if (-not (File-Dialog-Filter-Matches $liveFilter $expectedFilter) -or
        ($expectedPath.Length -gt 0 -and -not $liveFilter.Equals($expectedFilter, [System.StringComparison]::Ordinal))) {
      return @{ok = $false; error = "stale_observation"; message = "The active file filter changed before confirmation; refusing to click Open."}
    }
  }
  return @{ok = $true}
}

function Invoke-Action($element, $scopedRoot) {
  $action = [string]$payload.action.action
  if ($action -eq "focus") {
    $element.SetFocus()
    return @{ok = $true; message = "focused control"}
  }
  $enabledCheck = Check-ElementEnabled $element
  if (-not [bool]$enabledCheck.ok) { return $enabledCheck }
  $patternTimeoutMs = Get-PatternTimeoutMs $payload.action.pattern_timeout_ms
  if ($action -eq "set_text") {
    $textValue = [string]$payload.action.text
    $pattern = $null
    if ($element.TryGetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern, [ref]$pattern)) {
      try {
        $pattern.SetValue($textValue)
      } catch {
        if (Invoke-NativeEditSetText $element $textValue) {
          return @{ok = $true; message = "set native edit text"}
        }
        throw
      }
      return (Verify-SetText-Readback $element $pattern $textValue)
    }
    if (Invoke-NativeEditSetText $element $textValue) {
      return @{ok = $true; message = "set native edit text"}
    }
    return @{ok = $false; error = "unsupported_action"; message = "set_text requires ValuePattern or a native editable Edit handle"}
  }
  if ($action -eq "toggle" -or $action -eq "set_checked") {
    $pattern = $null
    if (-not $element.TryGetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern, [ref]$pattern)) {
      return @{ok = $false; error = "unsupported_action"; message = "$action requires TogglePattern"}
    }
    if ($action -eq "toggle") {
      $outcome = Invoke-UiaPatternWithTimeout 'param($pattern) $pattern.Toggle()' $pattern $patternTimeoutMs
      if (-not [bool]$outcome.completed) {
        return @{
          ok = $true; status = "pending"; modal_may_have_opened = $true; via = "ui-automation"
          timeout_ms = [int]$outcome.timeout_ms
          message = "UIA TogglePattern timed out; a modal dialog may have opened. Take a fresh snapshot."
        }
      }
      return @{ok = $true; message = "toggled control"}
    }
    $desired = [bool]$payload.action.checked
    $current = ([string]$pattern.Current.ToggleState) -eq "On"
    if ($current -ne $desired) {
      $outcome = Invoke-UiaPatternWithTimeout 'param($pattern) $pattern.Toggle()' $pattern $patternTimeoutMs
      if (-not [bool]$outcome.completed) {
        return @{
          ok = $true; status = "pending"; modal_may_have_opened = $true; via = "ui-automation"
          timeout_ms = [int]$outcome.timeout_ms
          message = "UIA TogglePattern timed out; a modal dialog may have opened. Take a fresh snapshot."
        }
      }
    }
    return @{ok = $true; message = "set checked state"}
  }
  if ($action -eq "select_option") {
    $pattern = $null
    if ($element.TryGetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern, [ref]$pattern)) {
      $outcome = Invoke-UiaPatternWithTimeout 'param($pattern) $pattern.Select()' $pattern $patternTimeoutMs
      if (-not [bool]$outcome.completed) {
        return @{
          ok = $true; status = "pending"; modal_may_have_opened = $true; via = "ui-automation"
          timeout_ms = [int]$outcome.timeout_ms
          message = "UIA SelectionItemPattern timed out; a modal dialog may have opened. Take a fresh snapshot."
        }
      }
      return @{ok = $true; message = "selected option"}
    }
    return @{ok = $false; error = "unsupported_action"; message = "select_option requires SelectionItemPattern"}
  }
  if ($action -eq "click") {
    $expectation = Confirm-FileDialog-Expectations -root $scopedRoot
    if (-not [bool]$expectation.ok) { return $expectation }
    $pattern = $null
    if ($element.TryGetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern, [ref]$pattern)) {
      if ($payload.action.delivery_mode -eq 'background' -and
          $element.Current.ControlType -eq [System.Windows.Automation.ControlType]::Button -and
          $element.Current.NativeWindowHandle -eq 0 -and
          ('DccCuaBackgroundButton' -as [type])) {
        $button = @{
          hwnd = [IntPtr]::new((Exact-Root-Uia-Window-Handle $scopedRoot.Current.NativeWindowHandle))
          hostHandle = [IntPtr]::new($script:uiaScope.hwnd)
          hostBorn = $script:uiaScope.born
          hostThread = $script:uiaScope.thread
          anchor = [IntPtr]::new([long]$payload.expected_owner.hwnd)
          anchorThread = [uint32]$payload.expected_owner.thread
          anchorBorn = [long]$payload.expected_owner.born
          rootPid = [int]$scopedRoot.Current.ProcessId
          elementPid = [int]$element.Current.ProcessId
          runtime = [int[]]$element.GetRuntimeId()
          name = [string]$element.Current.Name
          automationId = [string]$element.Current.AutomationId
          className = [string]$element.Current.ClassName
        }
        # Never fall through to a second dispatch on failure or timeout.
        $outcome = Invoke-UiaPatternWithTimeout 'param($b) [DccCuaBackgroundButton]::Invoke($b.hwnd,$b.rootPid,$b.elementPid,$b.runtime,$b.name,$b.automationId,$b.className,$b.hostHandle,$b.hostBorn,$b.hostThread,$b.anchor,$b.anchorThread,$b.anchorBorn)' $button $patternTimeoutMs
        if (-not [bool]$outcome.completed) {
          return @{ok = $true; status = "pending"; modal_may_have_opened = $true; via = "ui-automation"; timeout_ms = [int]$outcome.timeout_ms; message = "Background UIA invocation pending. Verify before any further action."}
        }
        return @{ok = $true; message = "invoked control with UIA automatic focus disabled"}
      }
      try {
        $outcome = Invoke-UiaPatternWithTimeout 'param($pattern) $pattern.Invoke()' $pattern $patternTimeoutMs
        if (-not [bool]$outcome.completed) {
          return @{
            ok = $true; status = "pending"; modal_may_have_opened = $true; via = "ui-automation"
            timeout_ms = [int]$outcome.timeout_ms
            message = "UIA InvokePattern timed out; a modal dialog may have opened. Take a fresh snapshot."
          }
        }
        return @{ok = $true; message = "invoked control"}
      } catch {
        if (Invoke-NativeButtonClick $element) {
          return @{ok = $true; message = "invoked native button"}
        }
      }
    }
    if ($element.TryGetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern, [ref]$pattern)) {
      $outcome = Invoke-UiaPatternWithTimeout 'param($pattern) $pattern.Toggle()' $pattern $patternTimeoutMs
      if (-not [bool]$outcome.completed) {
        return @{
          ok = $true; status = "pending"; modal_may_have_opened = $true; via = "ui-automation"
          timeout_ms = [int]$outcome.timeout_ms
          message = "UIA TogglePattern timed out; a modal dialog may have opened. Take a fresh snapshot."
        }
      }
      return @{ok = $true; message = "toggled control"}
    }
    if ($element.TryGetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern, [ref]$pattern)) {
      $outcome = Invoke-UiaPatternWithTimeout 'param($pattern) $pattern.Select()' $pattern $patternTimeoutMs
      if (-not [bool]$outcome.completed) {
        return @{
          ok = $true; status = "pending"; modal_may_have_opened = $true; via = "ui-automation"
          timeout_ms = [int]$outcome.timeout_ms
          message = "UIA SelectionItemPattern timed out; a modal dialog may have opened. Take a fresh snapshot."
        }
      }
      return @{ok = $true; message = "selected item"}
    }
    $expandCollapseResult = Invoke-ExpandCollapseClick $element
    if ($null -ne $expandCollapseResult -and $expandCollapseResult.ok) { return $expandCollapseResult }
    $legacyResult = Invoke-LegacyDefaultAction $element $patternTimeoutMs
    if ([bool]$legacyResult.matched) {
      if ([bool]$legacyResult.pending) {
        return @{
          ok = $true; status = "pending"; modal_may_have_opened = $true; via = "ui-automation"
          timeout_ms = [int]$legacyResult.timeout_ms
          message = "UIA LegacyIAccessiblePattern timed out; a modal dialog may have opened. Take a fresh snapshot."
        }
      }
      return @{ok = $true; message = "invoked legacy accessible default action"}
    }
    if (Invoke-NativeButtonClick $element) {
      return @{ok = $true; message = "invoked native button"}
    }
    if ($null -ne $expandCollapseResult -and $expandCollapseResult.fallback) {
      return @{
        ok = $false
        error = $expandCollapseResult.error
        message = $expandCollapseResult.message
      }
    }
    return @{
      ok = $false
      error = "unsupported_action"
      message = "click requires InvokePattern, TogglePattern, SelectionItemPattern, ExpandCollapsePattern, LegacyIAccessiblePattern, or a native button handle"
    }
  }
  return @{ok = $false; error = "unsupported_action"; message = "unsupported Windows UIA action"}
}

function Invoke-UiaRequest($requestPayload) {
  $script:payload = $requestPayload
  $script:rootFocusAttempted = $false
  try {
    if ([int]$requestPayload.protocol_version -ne $ProtocolVersion) {
      if ([string]$requestPayload.mode -eq "focus_root") {
        return (Root-Focus-Result $false "prerequisite_rejected" "protocol_mismatch" $false)
      }
      return @{ok = $false; error = "protocol_mismatch"; message = "UIA worker protocol version mismatch."}
    }
    if ([string]$requestPayload.mode -eq "policy_fixture") {
      switch ([string]$requestPayload.operation) {
        "control_cache_key" {
          return @{ok = $true; result = Control-Cache-Key $requestPayload.control_id}
        }
        "control_policy_tier" {
          return @{ok = $true; result = Control-Policy-Tier-From-Facts $requestPayload.facts}
        }
        "exact_root_focus_allowed" {
          return @{ok = $true; result = Exact-Root-Focus-Allowed-From-Facts $requestPayload.facts}
        }
        "control_policy_category" {
          return @{ok = $true; result = Control-Policy-Category-From-Facts $requestPayload.facts}
        }
        "matches_expected_fence" {
          return @{ok = $true; result = Matches-Expected-Fence-From-Facts $requestPayload.facts $requestPayload.expected}
        }
        "verify_embedded_webview_child" {
          $facts = $requestPayload.facts
          $result = Verify-Embedded-WebView-Child-From-Facts `
            ([long]$facts.root_process_id) ([long]$facts.ancestor_process_id) `
            ([long]$facts.target_process_id) ([string]$facts.process_name) `
            ([bool]$facts.native_child_verified) ([bool]$facts.offscreen) $facts.bounds
          return @{ok = $true; result = $result}
        }
        "denied_action_ancestry_reason" {
          $facts = $requestPayload.facts
          $result = Denied-Action-Ancestry-Reason `
            ([bool]$facts.root_reached) ([bool]$facts.cross_process) ([bool]$facts.webview_proven) `
            ([bool]$facts.target_offscreen) $facts.target_bounds
          return @{ok = $true; result = $result}
        }
        "denied_target_reason" {
          return @{ok = $true; result = Denied-Target-Reason-From-Facts $requestPayload.facts}
        }
        "expand_collapse_click_operation" {
          return @{ok = $true; result = Expand-Collapse-Click-Operation-From-State ([string]$requestPayload.state)}
        }
        "accessibility_failure_code" {
          return @{ok = $true; result = Accessibility-Failure-Code-From-Facts $requestPayload.facts}
        }
        "native_edit_set_text_allowed" {
          return @{ok = $true; result = Native-Edit-SetText-Allowed-From-Facts $requestPayload.facts}
        }
        "native_edit_prepare_route" {
          return @{ok = $true; result = Get-Native-Edit-Preparation-Route-From-Facts $requestPayload.facts}
        }
        "evaluate_set_text_readback" {
          return @{ok = $true; result = Evaluate-SetText-Readback-From-Facts $requestPayload.facts}
        }
        "resolve_set_text_readback_poll" {
          return @{ok = $true; result = Resolve-SetText-Readback-Poll-From-Samples $requestPayload.samples}
        }
        "file_dialog_path_matches" {
          return @{ok = $true; result = File-Dialog-Path-Matches $requestPayload.live $requestPayload.expected}
        }
        "file_dialog_filter_matches" {
          return @{ok = $true; result = File-Dialog-Filter-Matches $requestPayload.live $requestPayload.expected}
        }
        "related_popup_allowed" {
          return @{ok = $true; result = Should-Include-Related-Popup-From-Facts $requestPayload.facts}
        }
        "uia_pattern_timeout_and_disabled" {
          return @{ok = $true; result = Evaluate-PatternTimeoutAndDisabledFixture $requestPayload.facts}
        }
        "file_dialog_live_filter" {
          $filter = Resolve-Live-FileDialog-Filter $requestPayload.value $requestPayload.name $requestPayload.combo
          return @{ok = $true; result = File-Dialog-Filter-Matches $filter $requestPayload.expected}
        }
        "file_dialog_live_role" {
          return @{ok = $true; result = Test-Live-Dialog-Control $requestPayload.automation_id $requestPayload.role $requestPayload.class_name}
        }
        default {
          return @{ok = $false; error = "unsupported_action"; message = "Unknown policy fixture operation."}
        }
      }
    }
    $script:uiaScope = New-UiaScope $requestPayload.scope
    $script:snapshotScope = "all"
    if ([string]$requestPayload.mode -eq "focus_root") {
      $script:scopeError = $null
      return Invoke-Exact-Root-Focus
    }
    $script:scopeError = $null
    $script:rootTraversalStarted = $false
    $script:nodeCount = 0
    $script:snapshotTruncated = $false
    $requestedMaxDepth = [int]$requestPayload.max_depth
    $script:effectiveMaxDepth = [Math]::Min($requestedMaxDepth, 40)
    if ($requestedMaxDepth -gt $script:effectiveMaxDepth) {
      $script:snapshotTruncated = $true
    }
    $script:snapshotCached = $false
    $script:windowPathHints = $false
    $root = Find-Scoped-Root
    if ($null -eq $root) {
      $scopeErrorCode = if ($null -eq $script:scopeError) { "missing_window" } else { "invalid_target" }
      $scopeMessage = if ($null -eq $script:scopeError) {
        "No scoped Windows UIA window matched the supplied policy."
      } else {
        $script:scopeError
      }
      return @{ok = $false; error = $scopeErrorCode; message = $scopeMessage}
    }
    $script:traversalRoot = $root
    $deniedTargetReason = Denied-Target-Reason $root
    if ($null -ne $deniedTargetReason) {
      return @{ok = $false; error = "permission_denied"; message = $deniedTargetReason}
    }
    if ($payload.mode -eq "act" -or $payload.mode -eq "prepare_native_edit") {
      $controlId = [string]$payload.action.control_id
      $cacheKey = Control-Cache-Key $controlId
      $cachedPath = $script:controlPathCache[$cacheKey]
      $actionRoot = $root
      $target = if ($null -ne $cachedPath) { Find-By-Path $root $cachedPath } else { $null }
      if ($null -ne $target) {
        $runtimeId = Runtime-Id $target
        $resolvedId = if ([string]::IsNullOrWhiteSpace($runtimeId)) { "uia:path:$cachedPath" } else { "uia:$runtimeId" }
        if ($resolvedId -ne $controlId) { $target = $null }
      }
      if ($null -eq $target) {
        $target = Find-By-Id $root $controlId 0 "0"
        if ($null -ne $target) {
          # Find-By-Id does not currently return its path, so only cache
          # path-based ids. Runtime ids already resolve cheaply in most UIA
          # providers and remain safe when the tree is rebuilt.
          if ($controlId.StartsWith("uia:path:")) {
            if (-not $script:controlPathCache.ContainsKey($cacheKey) -and
                $script:controlPathCache.Count -ge 1024) {
              $script:controlPathCache.Clear()
            }
            $script:controlPathCache[$cacheKey] = $controlId.Substring(9)
          }
        }
      }
      if ($null -eq $target) {
        $relatedPopupRoots = @(Find-Related-Popup-Roots $root)
        for ($pIdx = 0; $pIdx -lt $relatedPopupRoots.Count; $pIdx++) {
          $popupRoot = $relatedPopupRoots[$pIdx]
          $popupTarget = Find-By-Id $popupRoot $controlId 0 ("popup-$pIdx")
          if ($null -ne $popupTarget) {
            $target = $popupTarget
            $actionRoot = $popupRoot
            break
          }
        }
      }
      if ($null -eq $target) {
        $script:controlPathCache.Remove($cacheKey)
        return @{ok = $false; error = "not_found"; message = "Control not found in scoped Windows UIA window."}
      }
      $script:traversalRoot = $actionRoot
      if (-not (Test-UiaActionOwner $actionRoot $target $payload.expected_owner)) {
        $script:controlPathCache.Clear()
        return @{ok=$false;error="invalid_target";message="The original UIA element owner changed."}
      }
      $beforeFocus = Get-ScopedFocusId $actionRoot
      if (-not (Matches-Expected-Fence $target $payload.expected_fence (Get-Maya-Plugin-Warning-Context $actionRoot))) {
        $script:controlPathCache.Remove($cacheKey)
        return @{ok = $false; error = "stale_observation"; message = "The action-time UI Automation target changed after confirmation."}
      }
      $deniedActionTargetReason = Denied-Action-Target-Reason $actionRoot $target
      if ($null -ne $deniedActionTargetReason) {
        return @{ok = $false; error = "permission_denied"; message = $deniedActionTargetReason}
      }
      # No input on this path. Apply all normal live UIA policy checks above,
      # then authorize only the direct native Edit fallback for this request.
      if ($payload.mode -eq "prepare_native_edit") {
        $info = $target.Current
        $handle = [IntPtr]::new([long]$info.NativeWindowHandle)
        if ($payload.action.action -ne "set_text" -or $payload.action.delivery_mode -ne "background") {
          return @{ok = $true; route = "uia_act"}
        }
        $pattern = $null
        $hasValuePattern = $target.TryGetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern, [ref]$pattern)
        return Get-Native-Edit-Preparation-Route $info $root.Current ([long]$payload.expected_fence.native_window_handle) $hasValuePattern ([DccMcpNativeUi]::CanSetNativeEditText($handle, [uint32]$info.ProcessId))
      }
      if (-not (Test-UiaActionOwner $actionRoot $target $payload.expected_owner) -or
          -not (Matches-Expected-Fence $target $payload.expected_fence (Get-Maya-Plugin-Warning-Context $actionRoot))) {
        return @{ok=$false;error="stale_observation";message="UIA ownership changed before dispatch."}
      }
      $actionResult = Invoke-Action -element $target -scopedRoot $actionRoot
      # A successful action can close its own menu or dialog. Keep its outcome
      # but never attach a stale readback, control or foreign focus.
      if (-not (Test-UiaActionOwner $actionRoot $target $payload.expected_owner)) {
        $target = $null
        [void]$actionResult.Remove("requested_value")
        [void]$actionResult.Remove("observed_value")
      }
      return Format-ActActionResponse $actionResult $beforeFocus $target
    }
    $script:rootTraversalStarted = $true
    $script:snapshotScope = if ($null -ne $requestPayload -and $null -ne $requestPayload.PSObject.Properties["snapshot_scope"]) {
      [string]$requestPayload.snapshot_scope
    } else {
      "all"
    }
    # Keep discovery outside CacheRequest.Activate(). Chrome can expose a
    # wrapper WebView there instead of the active document with its live URL.
    # Resolve the active document ONCE per request so the header and the
    # element tree cannot be taken from different documents if focus or
    # selection changes between two independent discovery passes.
    $script:controlPathCache.Clear()
    $script:scopeFocus = Get-ScopedFocus $root
    $documents = @()
    if ($script:snapshotScope -ne "chrome") { $documents = @(Find-Documents $root) }
    if ($script:snapshotScope -eq "document" -and $documents.Count -eq 0 -and $script:uiaScope.filtered) {
      return @{ok=$false;error="invalid_target";message="No verified document belongs to this window."}
    }
    $script:activeDocument = Active-Document $root $documents
    $script:summary = Document-Metadata $root $activeDocument
    $scopeRoots = Snapshot-Scope-Roots $root $activeDocument
    $relatedPopupRoots = @()
    if ($script:snapshotScope -ne "document") {
      $relatedPopupRoots = @(Find-Related-Popup-Roots $root)
    }
    $rawRoots = @()
    $emittedHandles = @{}
    $snapshotCache = $SnapshotCacheRequest.Activate()
    try {
      $script:emittedWindowHandles = $emittedHandles
      $script:snapshotCached = $true
      foreach ($scopeRoot in $scopeRoots) {
        $script:windowPathHints = [object]::ReferenceEquals($scopeRoot, $root)
        $before = Get-UiaSnapshotIdentity $scopeRoot $root
        $cachedRoot = $scopeRoot.GetUpdatedCache($SnapshotCacheRequest)
        if (-not (Test-UiaCachedRoot $scopeRoot $cachedRoot $before $root)) {
          return @{ok=$false;error="invalid_target";message="The cached UIA root changed."}
        }
        $node = Element-Raw $cachedRoot 0 "0" (Get-Maya-Plugin-Warning-Context $scopeRoot) $before.owner
        if ($null -eq $node) { return @{ok=$false;error="invalid_target";message="UIA root ownership unavailable."} }
        $rawRoots += $node
      }
      $script:windowPathHints = $false
      for ($pIdx = 0; $pIdx -lt $relatedPopupRoots.Count; $pIdx++) {
        try {
          $popup = $relatedPopupRoots[$pIdx]
          $before = Get-UiaSnapshotIdentity $popup $popup
          $popupHandle = [long]$before.owner.hwnd
          if ($popupHandle -gt 0 -and $emittedHandles.ContainsKey($popupHandle)) {
            continue
          }
          $cachedPopup = $popup.GetUpdatedCache($SnapshotCacheRequest)
          if (-not (Test-UiaCachedRoot $popup $cachedPopup $before $popup)) {
            return @{ok=$false;error="invalid_target";message="The cached popup changed."}
          }
          $previousRoot = $script:traversalRoot
          $previousFocus = $script:scopeFocus
          $previousDocument = $script:activeDocument
          try {
            $script:traversalRoot = $popup
            $script:scopeFocus = Get-ScopedFocus $popup
            $script:activeDocument = $null
            $node = Element-Raw $cachedPopup 0 ("popup-$pIdx") (Get-Maya-Plugin-Warning-Context $popup) $before.owner
          } finally {
            $script:activeDocument = $previousDocument
            $script:scopeFocus = $previousFocus
            $script:traversalRoot = $previousRoot
          }
          if ($null -ne $node) { $rawRoots += $node }
        } catch {
          $script:snapshotTruncated = $true
          continue
        }
      }
    } finally {
      $script:emittedWindowHandles = $null
      $script:windowPathHints = $false
      $script:snapshotCached = $false
      if ($null -ne $snapshotCache -and $snapshotCache -is [System.IDisposable]) {
        $snapshotCache.Dispose()
      }
    }
    $rawRoot = if ($rawRoots.Count -eq 1) { $rawRoots[0] } else {
      # Multiple document/popup roots: expose them as children of a synthetic root so
      # the existing flat normalization keeps one stable element array.
      [ordered]@{
        runtime_id = "dcc:scope-root"
        fallback_path = "scope"
        name = "Document scope"
        control_type = [string][System.Windows.Automation.ControlType]::Group.ProgrammaticName
        children = $rawRoots
      }
    }
    # ConvertTo-Json uses two nesting levels per UIA node.  At this boundary a
    # deep tree can be silently replaced by a string before Rust sees it, so
    # mark the snapshot incomplete before serialization rather than allowing a
    # missing duplicate control to pass the fail-closed checks.
    if (Test-Raw-Tree-Serialization-Risk $rawRoot $rawRoots.Count) {
      $script:snapshotTruncated = $true
    }
    if (-not (Confirm-UiaScope)) {
      return @{ok=$false;error="invalid_target";message="UIA window ownership changed during snapshot."}
    }
    $response = @{
      ok = $true
      root = $rawRoot
      snapshot_scope = $script:snapshotScope
      scope_anchors = @($script:uiaScope.anchors.Values)
      ownership_filtered = $script:uiaScope.filtered
      node_count = $script:nodeCount
      truncated = $script:snapshotTruncated
      related_popup_count = $relatedPopupRoots.Count
    }
    foreach ($key in @("document_title", "document_url", "document_url_sha256", "focused_element", "selected_elements", "focus_runtime_id", "focus_anchor", "document_anchor")) {
      if ($null -ne $summary[$key]) { $response[$key] = $summary[$key] }
    }
    $script:keepPathHints = -not $script:uiaScope.filtered
    return $response
  } catch {
    if ([string]$requestPayload.mode -eq "focus_root") {
      if ($script:rootFocusAttempted) {
        return (Root-Focus-Result $false "provider_rejected" "provider_rejected" $true)
      }
      return (Root-Focus-Result $false "prerequisite_rejected" "invalid_target" $false)
    }
    $errorCode = Accessibility-Failure-Code-From-Facts @{
      root_traversal_started = $script:rootTraversalStarted
      node_count = $script:nodeCount
      hresult = [int64]$_.Exception.HResult
    }
    $message = if ($errorCode -eq "no_accessibility_provider") {
      "The exact window exposes no usable UI Automation provider."
    } else {
      "The UIA provider could not verify or complete the request."
    }
    return @{ok = $false; error = $errorCode; message = $message}
  } finally {
    if (-not $script:keepPathHints) { $script:controlPathCache.Clear() }
    $script:keepPathHints = $false
    $script:uiaScope = $null
    $script:scopeFocus = $null
    $script:activeDocument = $null
    $script:summary = $null
    $script:traversalRoot = $null
    $script:payload = $null
    $script:rootTraversalStarted = $false
    $script:rootFocusAttempted = $false
  }
}

[Console]::Out.WriteLine((@{
  type = 'ready'
  protocol_version = $ProtocolVersion
  process_id = $PID
} | ConvertTo-Json -Compress))
[Console]::Out.Flush()
while ($true) {
  $rawInput = [Console]::In.ReadLine()
  if ($null -eq $rawInput) { break }
  try {
    $requestPayload = if ([string]::IsNullOrWhiteSpace($rawInput)) {
      @{}
    } else {
      $rawInput | ConvertFrom-Json
    }
    $response = Invoke-UiaRequest $requestPayload
  } catch {
    $response = @{ok = $false; error = "backend_error"; message = "Invalid UIA worker request."}
  }
  $response.protocol_version = $ProtocolVersion
  [Console]::Out.WriteLine(($response | ConvertTo-Json -Depth 100 -Compress))
  [Console]::Out.Flush()
}
