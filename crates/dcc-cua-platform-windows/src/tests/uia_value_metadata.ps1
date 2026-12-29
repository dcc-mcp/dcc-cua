param([string]$BackendPath)

$ErrorActionPreference = "Stop"
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes

$tokens = $null
$parseErrors = $null
$ast = [System.Management.Automation.Language.Parser]::ParseFile($BackendPath, [ref]$tokens, [ref]$parseErrors)
if ($parseErrors.Count -ne 0) { throw "Backend parse failed" }
$functions = @(
  "Runtime-Id", "Bounds-Object", "Value-Pattern-Metadata", "Cached-Value-Pattern-Metadata",
  "Cached-Pattern-Available", "Pattern-Available", "Pattern-Checked", "Cached-Pattern-Checked",
  "Is-Non-Secret-Selection-ControlType", "Has-Authentication-Secret-Marker-From-Facts",
  "Element-Raw", "Is-Common-Save-Label",
  "Maya-Plugin-Warning-Allow-Name", "Looks-Like-Maya-Warning-QDialog",
  "Maya-Plugin-Warning-Context-From-Facts", "Get-Maya-Plugin-Warning-Context",
  "Control-Policy-Category-From-Facts", "Control-Policy-Tier-From-Facts", "Control-Policy-Tier-From-Category",
  "Get-Raw-Tree-Depth", "Test-Raw-Tree-Serialization-Risk", "Snapshot-Max-Depth"
)
foreach ($function in $ast.FindAll({ param($node) $node -is [System.Management.Automation.Language.FunctionDefinitionAst] }, $false)) {
  if ($function.Name -in $functions) {
    # Keep the production bodies, accepting an in-memory spy in place of a sealed UIA element.
    $definition = $function.Extent.Text.Replace('[System.Windows.Automation.AutomationElement]$element', '$element')
    . ([scriptblock]::Create($definition))
  }
}

function Get-UiaNodeOwner($info, $inherited) { return @{pid=1; hwnd=1; kind="host"} }
function Test-UiaLiveValueOwner($element, $owner) { return $true }
function New-Metadata-Spy($case) {
  $info = [pscustomobject]@{
    Name = $case.name
    AutomationId = $case.automation_id
    ClassName = $case.class_name
    ControlType = [pscustomobject]@{ ProgrammaticName = "ControlType.Edit" }
    ProcessId = 1
    NativeWindowHandle = 1
    IsEnabled = $true
    IsOffscreen = $false
    HasKeyboardFocus = $false
    BoundingRectangle = $null
    IsPassword = [bool]$case.snapshot_password
  }
  $spy = [pscustomobject]@{
    info = $info
    Cached = $info
    password = $case.password
    available = $case.available
    password_reads = 0
    value_reads = 0
    pattern_reads = 0
  }
  $spy | Add-Member ScriptProperty Current {
    $this.password_reads++
    return [pscustomobject]@{ IsPassword = $this.password }
  }
  $pattern = [pscustomobject]@{ spy = $spy }
  $pattern | Add-Member ScriptProperty Current {
    $this.spy.value_reads++
    return [pscustomobject]@{ Value = "synthetic fixture value" }
  }
  $spy | Add-Member NoteProperty pattern $pattern
  $spy | Add-Member ScriptMethod GetRuntimeId { return @(1, 2) }
  $spy | Add-Member ScriptMethod GetCachedPropertyValue {
    param($property, $ignoreDefault)
    if ($property -eq [System.Windows.Automation.AutomationElement]::IsValuePatternAvailableProperty) {
      return $this.available
    }
    return $false
  }
  $spy | Add-Member ScriptMethod GetCurrentPropertyValue {
    param($property, $ignoreDefault)
    $this.value_reads++
    return "synthetic fixture value"
  }
  $spy | Add-Member ScriptMethod TryGetCurrentPattern {
    param($patternId, $result)
    if ($patternId -eq [System.Windows.Automation.ValuePattern]::Pattern) {
      $this.pattern_reads++
      $result.Value = $this.pattern
      return $this.available
    }
    return $false
  }
  return $spy
}

$cases = @(
  @{ name = "Authentication code"; automation_id = ""; class_name = "Edit"; redacted = $true },
  @{ name = ""; automation_id = "login_otp"; class_name = "Edit"; redacted = $true },
  @{ name = ""; automation_id = ""; class_name = "CredentialEdit"; redacted = $true },
  @{ name = "One-time code"; automation_id = ""; class_name = "Edit"; redacted = $true },
  @{ name = "Width"; automation_id = ""; class_name = "Edit"; redacted = $false },
  @{ name = "Width"; automation_id = ""; class_name = "Edit"; redacted = $true; snapshot_password = $true },
  @{ name = "Width"; automation_id = ""; class_name = "Edit"; redacted = $true; password = $true },
  @{ name = "Width"; automation_id = ""; class_name = "Edit"; redacted = $true; available = $false }
)
$script:payload = @{ max_depth = 0; max_nodes = 1 }
foreach ($cached in @($true, $false)) {
  foreach ($case in $cases) {
    if (-not $case.ContainsKey("available")) { $case.available = $true }
    $spy = New-Metadata-Spy $case
    $script:snapshotCached = $cached
    $script:nodeCount = 0
    if (-not $cached) {
      # Element-Raw's initial metadata read is separate from the live password recheck.
      $spy.PSObject.Properties.Remove("Current")
      $spy | Add-Member ScriptProperty Current {
        $this.password_reads++
        if ($this.password_reads -eq 1) { return $this.info }
        return [pscustomobject]@{ IsPassword = $this.password }
      }
    }
    $raw = Element-Raw $spy 0 "0"
    $expectedReads = if ($case.redacted) { 0 } else { 1 }
    if ($spy.value_reads -ne $expectedReads) {
      throw "Value reads mismatch for cached=$cached, name=$($case.name), id=$($case.automation_id), class=$($case.class_name), password=$($case.password), snapshot_password=$($case.snapshot_password), expected=$expectedReads, actual=$($spy.value_reads)"
    }
    $metadataRedacted = [bool]$case.snapshot_password -or (Has-Authentication-Secret-Marker-From-Facts $case)
    $expectedPasswordReads = if ($metadataRedacted -or -not $case.available) { 0 } else { 1 }
    if (-not $cached) { $expectedPasswordReads++ }
    if ($spy.password_reads -ne $expectedPasswordReads) { throw "Unexpected live password reads" }
    $expectedPatternReads = if ($cached) { 0 } else { 1 }
    if ($spy.pattern_reads -ne $expectedPatternReads) { throw "Unexpected live pattern reads" }
    if ($case.redacted -and $null -ne $raw.value) { throw "Sensitive value returned" }
    if (-not $case.redacted -and $raw.value -ne "synthetic fixture value") { throw "Ordinary value lost" }
    if ($raw.value_pattern_available -ne $case.available) { throw "Availability changed" }
    if ($case.name -eq "Authentication code" -and $raw.policy_category -ne "credential") { throw "Credential policy lost" }
  }
}
# The cached path must never ask Win32 for the text of ordinary labels.
$script:nativeReads = 0
function Try-Get-NativeEditText($element) {
  $script:nativeReads++
  return "fixture edit"
}
$script:snapshotCached = $true
foreach ($case in @(
  @{ name = "Preview"; class_name = "Static"; available = $false; expected = 0 },
  @{ name = "Password"; class_name = "Edit"; available = $false; expected = 0 },
  @{ name = "Title"; class_name = "Edit"; available = $false; expected = 1 }
)) {
  $script:nativeReads = 0
  $script:nodeCount = 0
  $raw = Element-Raw (New-Metadata-Spy $case) 0 "0"
  if ($script:nativeReads -ne $case.expected) { throw "Unexpected native read for $($case.name)" }
  if ($case.expected -eq 1 -and $raw.value -ne "fixture edit") { throw "Edit fallback lost" }
}
Write-Output "Metadata-only cached and current value readers passed 16 cases."

# The second matching button sits below a nonmatching container. Looking
# only at the projected button depths cannot reveal the omitted subtree.
function New-Tree-Spy([string]$name, [object[]]$children = @()) {
  $node = New-Metadata-Spy @{ name = $name; class_name = "Static"; available = $false }
  $node | Add-Member NoteProperty items ([Collections.ArrayList]::new($children))
  $node | Add-Member NoteProperty reads 0
  $node | Add-Member ScriptMethod FindAll {
    $this.reads++
    return ,$this.items
  }
  return $node
}
$hidden = New-Tree-Spy "Sample B"
$panel = New-Tree-Spy "Panel" @($hidden)
$root = New-Tree-Spy "Window" @((New-Tree-Spy "Sample B"), $panel)
$script:snapshotScope = "all"
$script:payload = @{ max_depth = 1; max_nodes = 20 }
$script:nodeCount = 0
$script:snapshotTruncated = $false
$cut = Element-Raw $root 0 "0"
if ($cut.children.Count -ne 2 -or $panel.reads -ne 0) { throw "Depth budget was not respected" }
if (-not $script:snapshotTruncated) { throw "Missing depth truncation signal" }
$script:payload.max_depth = 3
$script:nodeCount = 0
$script:snapshotTruncated = $false
$full = Element-Raw $root 0 "0"
if ($full.children[1].children[0].name -ne "Sample B" -or $script:snapshotTruncated) {
  throw "Complete tree must expose the duplicate without truncation"
}
$panel | Add-Member -Force ScriptMethod FindAll { throw "fixture provider unavailable" }
$script:nodeCount = 0
$script:snapshotTruncated = $false
$null = Element-Raw $root 0 "0"
if (-not $script:snapshotTruncated) { throw "Missing provider failure signal" }

function New-Depth-Fixture([int]$levels) {
  $node = [pscustomobject]@{}
  for ($index = 1; $index -lt $levels; $index++) {
    $node = [pscustomobject]@{ children = @($node) }
  }
  return $node
}
$singleDepth50 = New-Depth-Fixture 50
if (-not (Test-Raw-Tree-Serialization-Risk $singleDepth50 1)) {
  throw "Single-root depth 50 must be marked incomplete before JSON serialization"
}
$multiRoot = [pscustomobject]@{ children = @( (New-Depth-Fixture 49), (New-Depth-Fixture 49) ) }
if (-not (Test-Raw-Tree-Serialization-Risk $multiRoot 2)) {
  throw "Multi-root depth 50 must be marked incomplete before JSON serialization"
}
if (Test-Raw-Tree-Serialization-Risk (New-Depth-Fixture 4) 1) {
  throw "Shallow trees must not be marked incomplete"
}
$serializedDeepTree = (New-Depth-Fixture 32) | ConvertTo-Json -Depth 100 -Compress | ConvertFrom-Json
$cursor = $serializedDeepTree
for ($index = 1; $index -lt 32; $index++) {
  if ($cursor -is [string] -or $null -eq $cursor.children) {
    throw "Depth-32 tree was stringified during JSON serialization"
  }
  $cursor = @($cursor.children)[0]
}
