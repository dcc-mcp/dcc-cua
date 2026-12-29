param([string]$BackendPath)

$ErrorActionPreference = "Stop"
$tokens = $null
$parseErrors = $null
$ast = [System.Management.Automation.Language.Parser]::ParseFile($BackendPath, [ref]$tokens, [ref]$parseErrors)
if ($parseErrors.Count -ne 0) { throw "Backend parse failed" }
$functions = @(
  "Format-ActActionResponse", "Control-Policy-Category-From-Facts",
  "Control-Policy-Tier-From-Category", "Maya-Plugin-Warning-Allow-Name",
  "Is-Common-Save-Label", "Is-Non-Secret-Selection-ControlType"
)
foreach ($function in $ast.FindAll({ param($node) $node -is [System.Management.Automation.Language.FunctionDefinitionAst] }, $false)) {
  if ($function.Name -in $functions) {
    # Keep the response logic, removing only live focus reads from this inert fixture.
    $definition = $function.Extent.Text.Replace('[System.Windows.Automation.AutomationElement]::FocusedElement', '$null')
    . ([scriptblock]::Create($definition))
  }
}
function Runtime-Id($element) { return $null }
function Get-ScopedFocus($root) { return $null }
function Get-ScopedFocusId($root) { return $null }
function Resolve-Maya-Warning-Context-From-Ancestors($element) {
  $script:contextReads++
  return $element.warning
}
function Element-Raw($element, [int]$depth, [string]$path, $policyContext = $null) {
  $category = Control-Policy-Category-From-Facts @{
    name = $element.name
    control_type = "ControlType.Button"
    process_id = 100
    maya_warning = $policyContext
  }
  return @{
    policy_category = $category
    policy_tier = Control-Policy-Tier-From-Category $category
  }
}

$warning = @{process_id=100; exe="maya.exe"; title="Untrusted Plug-in Loading - Security Warning"}
foreach ($case in @(
  @{name="Allow"; warning=$warning; category="plugin_trust"; tier="action_confirmation"},
  @{name="Cancel"; warning=$warning; category="ordinary"; tier="task_grant"},
  @{name="Allow"; warning=$null; category="ordinary"; tier="task_grant"}
)) {
  foreach ($actionResult in @(
    @{ok=$true; message="Action completed."},
    @{ok=$false; error="set_value_noop"; message="Value unchanged."; requested_value="new"; observed_value="old"}
  )) {
    $script:contextReads = 0
    $response = Format-ActActionResponse $actionResult "before" $case
    if ($response.ok -ne $actionResult.ok) { throw "Action outcome changed" }
    if ($script:contextReads -ne 1) { throw "Target ancestry must be resolved once" }
    if ($null -eq $response.control) { throw "Control projection missing" }
    if ($response.control.policy_category -cne $case.category) { throw "Incorrect response policy category" }
    if ($response.control.policy_tier -cne $case.tier) { throw "Incorrect response policy tier" }
    if (-not $actionResult.ok) {
      if ($response.error -cne "set_value_noop" -or $response.requested_value -cne "new" -or $response.observed_value -cne "old") {
        throw "No-op readback metadata changed"
      }
    }
  }
}
