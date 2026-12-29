param([string]$BackendPath, [switch]$EmitSnapshots)
# Run the production scope, cache, traversal, metadata and dispatch gates
# against an in-memory tree. No native provider or input implementation is loaded.
$ErrorActionPreference = 'Stop'
$ProtocolVersion = 1
$DocumentControlType = [pscustomobject]@{ProgrammaticName='ControlType.Document'}
$SnapshotCacheRequest = [pscustomobject]@{}
$SnapshotCacheRequest | Add-Member ScriptMethod Activate { return $null }
$script:controlPathCache = @{}
$functions = @(
  'Invoke-UiaRequest','As-Array','Find-Scoped-Root','Find-Documents','Active-Document',
  'Document-Metadata','Snapshot-Scope-Roots','Public-DocumentUrl','Element-Raw',
  'Denied-Action-Target-Reason','Denied-Action-Ancestry-Reason','Denied-Target-Reason',
  'Denied-Target-Reason-From-Facts','Verify-Embedded-WebView-Child','Verify-Embedded-WebView-Child-From-Facts',
  'Matches-Expected-Fence','Has-Authentication-Secret-Marker',
  'Is-Document-Element','Snapshot-Max-Depth','Test-Raw-Tree-Serialization-Risk',
  'Get-Raw-Tree-Depth','Control-Cache-Key','Exact-Root-Uia-Window-Handle','Bounds-Are-Valid',
  'Bounds-Object','Control-Policy-Category-From-Facts','Control-Policy-Tier-From-Category',
  'Has-Authentication-Secret-Marker-From-Facts','Is-Non-Secret-Selection-ControlType',
  'Is-Common-Save-Label','Looks-Like-Maya-Warning-QDialog','Maya-Plugin-Warning-Allow-Name',
  'Find-By-Id','Find-By-Path','Matches-Expected-Fence-From-Facts','Accessibility-Failure-Code-From-Facts'
)
$ownershipPath = Join-Path (Split-Path $BackendPath) 'windows_uia_ownership.ps1'
foreach ($file in @($BackendPath, $ownershipPath)) {
  $tokens = $null
  $failures = $null
  $ast = [System.Management.Automation.Language.Parser]::ParseFile($file, [ref]$tokens, [ref]$failures)
  if ($failures.Count) { throw 'Parse failed' }
  foreach ($fn in $ast.FindAll({param($item) $item -is [System.Management.Automation.Language.FunctionDefinitionAst]}, $false)) {
    if ($file -eq $BackendPath -and $fn.Name -notin $functions) { continue }
    if ($file -eq $ownershipPath -and ($fn.Name -like 'Read-Uia*' -or $fn.Name -eq 'Same-UiaElement')) { continue }
    $body = $fn.Extent.Text.Replace('[System.Windows.Automation.AutomationElement]$', '[object]$')
    $body = $body -replace '\[System.Windows.Automation.\w+\]::\w+', '$null'
    # prepare_native_edit is never dispatched by this fixture.
    $body = $body.Replace('[DccMcpNativeUi]::CanSetNativeEditText', '[NoNativeCalls]::Disabled')
    if ($body -match 'DccMcpNativeUi|System.Windows.Automation|Get-Process|Start-Process|Add-Type') { throw "Unexpected dependency in $($fn.Name)" }
    . ([scriptblock]::Create($body))
  }
}

function Read-UiaWindow($scope,$processId,$handle) {
  $script:windowReads++
  if ($processId -eq 100 -and $handle -eq 10) {return @{thread=8; kind='host'}}
  if ($processId -eq 100 -and $handle -eq 15) {return @{thread=8; kind='menu'}}
  if ($processId -eq 100 -and $handle -eq 16) {return @{thread=8; kind='popup'}}
  if ($processId -eq 110 -and $handle -eq 12 -and !$script:detached) {return @{thread=9; kind='webview'}}
  if ($processId -eq 110 -and $handle -eq 13) {return @{thread=9; kind='webview'}}
  if ($processId -eq 210 -and $handle -eq 22) {return @{thread=19; kind='webview'}}
  return $null
}
function Read-UiaProcessBirth($scope,$processId) {
  $script:processReads++
  if ($processId -eq 100) {return 123}
  if ($processId -eq 110) {return $script:rendererBorn}
  return 0
}
function Read-UiaRoot($handle) { if ($handle -eq 10) {return $script:hostNode} }
function Read-UiaParent($element) {return $element.Parent}
function Read-UiaChildLink($parent,$child) {return $false}
function Read-UiaFocus {return $script:fakeFocus}
function Same-UiaElement($a,$b) {return ($null -ne $a -and $null -ne $b -and $a.Id -ceq $b.Id)}
function Runtime-Id($item) {return $item.Id}
function Find-Owned-Standard-Menu-Popup($window) {return $script:menu}
function Find-Related-Popup-Roots($window) {return @($script:relatedPopups)}
function Read-UiaProcessName($processId) {
  if ($processId -eq 100) {return 'maya'}
  if ($processId -eq 110) {return 'msedgewebview2'}
  throw 'Untrusted process'
}
function Resolve-Maya-Warning-Context-From-Ancestors {return $null}
function Get-Maya-Plugin-Warning-Context {return $null}
function Cached-Pattern-Available {return $false}
function Cached-Pattern-Checked {return $false}
function Pattern-Available {return $false}
function Pattern-Checked {return $null}
function Value-Pattern-Metadata($element,$redact) { return Cached-Value-Pattern-Metadata $element $redact }
function Cached-Value-Pattern-Metadata($element,$redact) {
  if ($element.Private) {$script:foreignReads++}
  if ($redact) {return @{value=$null;available=$true}}
  return @{value=$element.Data;available=$true}
}
function Invoke-Action($element,$scopedRoot) {
  $script:dispatches++
  return @{ok=$true}
}
function Format-ActActionResponse($actionResult,$beforeFocus,$target) { return $actionResult }

function New-Node([string]$Id,[int]$Owner,[long]$Handle,[string]$Role,[string]$Label) {
  $type = if ($Role -ceq 'Document') { $DocumentControlType } else { [pscustomobject]@{ProgrammaticName="ControlType.$Role"} }
  $info=[pscustomobject]@{ProcessId=$Owner; NativeWindowHandle=$Handle; ControlType=$type;
    Name=$Label; ClassName='Test'; IsPassword=$false; IsEnabled=$true; IsOffscreen=$false;
    BoundingRectangle=[pscustomobject]@{X=1;Y=1;Width=20;Height=30;IsEmpty=$false}; HasKeyboardFocus=$false}
  $obj=[pscustomobject]@{Id=$Id; Current=$info; Cached=$info; Children=[Collections.Generic.List[object]]::new();
    Parent=$null; Alternate=$null; Data=$null; Selected=$false; Private=$false; OnCache=$null}
  $obj | Add-Member ScriptMethod FindAll {return ,$this.Children}
  $obj | Add-Member ScriptMethod FindFirst {return $this.Children[0]}
  $obj | Add-Member ScriptMethod GetUpdatedCache {
    if ($null -ne $this.OnCache) {& $this.OnCache}
    if ($null -ne $this.Alternate) {return $this.Alternate}
    return $this
  }
  $obj | Add-Member ScriptMethod GetCachedPropertyValue {return $this.Selected}
  return $obj
}
function Link-Child($parent,$node) { $parent.Children.Add($node); $node.Parent=$parent }
function New-Tree {
  $script:hostNode=New-Node 'host' 100 10 Window 'Desktop instance'
  $script:web=New-Node 'web' 110 12 Pane 'WebView'
  $script:doc=New-Node 'doc' 110 0 Document 'Local page'
  $script:doc.Data='https://example.test/page?private=CANARY#fragment'
  $script:leaf=New-Node 'leaf' 110 0 Button 'Verified button'
  $script:leaf.Selected=$true
  $script:leaf.Current.HasKeyboardFocus=$true
  $script:fakeFocus=$script:leaf
  $script:menu=$null
  $script:relatedPopups=@()
  $script:foreign=New-Node 'foreign' 210 22 Document 'CANARY'
  $script:foreign.Private=$true
  $script:foreign.Selected=$true
  $script:foreign.Data='CANARY'
  $script:foreign.Current.HasKeyboardFocus=$true
  $script:rendererBorn=234
  $script:detached=$false
  Link-Child $script:hostNode $script:web
  Link-Child $script:web $script:doc
  Link-Child $script:doc $script:leaf
}
$binding=[pscustomobject]@{process_ids=@(100);window_handles=@(10);host_born=123;host_thread=8;allow_owned_standard_menu_popup=$true}
function Snapshot($mode) {
  $script:processReads=0
  $script:windowReads=0
  $reply=Invoke-UiaRequest ([pscustomobject]@{protocol_version=1;mode='snapshot';scope=$binding;snapshot_scope=$mode;max_nodes=500;max_depth=12})
  if (($reply | ConvertTo-Json -Compress -Depth 32) -match 'CANARY') {throw "Foreign data in $mode"}
  return $reply
}
function Fake-Dispatch($expected) {
  return Invoke-UiaRequest ([pscustomobject]@{protocol_version=1;mode='act';scope=$binding;max_depth=20;
    expected_owner=$expected;action=@{control_id='uia:leaf';action='click'};
    expected_fence=@{identity='leaf';process_id=110;native_window_handle=0;name='Verified button'
      class_name='Test';automation_id='';policy_tier='task_grant';policy_category='ordinary';is_password=$false}})
}
function Check($ok,[string]$why) {
  if (!$ok) {throw $why}
  $script:checks++
}
$script:checks=0
$script:foreignReads=0
$script:dispatches=0
New-Tree
$full=Snapshot 'all'
Check ($full.ok -and $full.root.scope_anchor -eq 10 -and $full.node_count -eq 4) 'Full tree must begin at the host'
Check ($full.document_title -ceq 'Local page' -and $full.document_url -ceq 'https://example.test/page') 'Unsafe document header'
Check ($full.selected_elements[0] -ceq 'Verified button' -and $full.focus_runtime_id -ceq 'leaf') 'Missing verified selection/focus'
Check ($full.root.children[0].children[0].children[0].scope_anchor -eq 12) 'Virtual child lost its native owner'
$docOnly=Snapshot 'document'
Check ($docOnly.ok -and $docOnly.root.process_id -eq 110 -and $docOnly.root.native_window_handle -eq 0) 'Verified virtual document refused'
$chrome=Snapshot 'chrome'
Check ($chrome.ok -and $chrome.node_count -eq 2 -and !$chrome.document_title -and !$chrome.focus_runtime_id -and !$chrome.selected_elements) 'Chrome leaked document content'
$wire=@{all=$full; document=$docOnly; chrome=$chrome}
Check ($full.document_url_sha256 -cmatch '^[0-9a-f]{64}$') 'Missing document identity'
Check (!$chrome.document_url_sha256) 'Chrome leaked document identity'
$script:doc.Data='https://example.test/page?private=OTHER#fragment'
$other=Snapshot 'all'
Check ($other.document_url -ceq $full.document_url -and $other.document_url_sha256 -cne $full.document_url_sha256) 'Lost query identity'
$script:doc.Data='https://example.test/page?private=OTHER#changed'
$changed=Snapshot 'all'
Check ($changed.document_url_sha256 -cne $other.document_url_sha256) 'Lost fragment identity'
New-Tree
for ($i=0; $i -lt 100; $i++) { Link-Child $doc (New-Node "node-$i" 110 0 Text 'Label') }
$big=Snapshot 'all'
Check ($big.ok -and $big.node_count -eq 104 -and $script:processReads -le 4 -and $script:windowReads -le 4) 'Per-node native queries'
New-Tree
$hostNode.Children.Insert(0,$foreign)
$foreign.Parent=$hostNode
$script:fakeFocus=$foreign
foreach ($mode in @('all','document','chrome')) {
  $view=Snapshot $mode
  Check ($view.ok -and !$view.focus_runtime_id -and !$view.focused_element) "Foreign focus leaked in $mode"
  if ($mode -ne 'chrome') { Check ($view.document_title -ceq 'Local page' -and $view.ownership_filtered) 'Invalid first candidate won' }
}
Check ($script:foreignReads -eq 0) 'Untrusted value read'
$hostNode.Children.Remove($web) | Out-Null
Check (!(Snapshot 'document').ok) 'Untrusted document fell back to the window'
New-Tree
$otherControl=New-Node 'other-control' 210 0 Button 'CANARY'
$otherControl.Selected=$true
$otherControl.Private=$true
Link-Child $doc $otherControl
$cover=New-Node 'cover' 100 99 Pane 'CANARY'
$cover.Private=$true
Link-Child $hostNode $cover
$script:fakeFocus=New-Node 'outside' 210 22 Edit 'CANARY'
$filtered=Snapshot 'all'
Check ($filtered.ok -and $filtered.ownership_filtered -and $filtered.truncated) 'Displaced controls were not reported'
Check ($filtered.node_count -eq 4 -and $script:foreignReads -eq 0) 'Foreign control or covering sibling escaped the branch filter'
Check (!$filtered.focus_runtime_id -and !$filtered.focused_element) 'External focus crossed the window boundary'
Check (!$script:controlPathCache.Count) 'Filtered paths retained for dispatch'
New-Tree
$hostNode.OnCache={throw 'CANARY'}
Check (!(Snapshot 'all').ok) 'Provider exception should never publish a snapshot'
New-Tree
$hostNode.Alternate=$foreign
Check (!(Snapshot 'all').ok -and !$script:controlPathCache.Count) 'Cached root drift accepted'
New-Tree
$hostNode.Cached=$foreign.Current
Check (!(Snapshot 'all').ok) 'Cached identity drift accepted'
New-Tree
$doc.Alternate=$foreign
Check (!(Snapshot 'document').ok) 'Cached Document drift accepted'
New-Tree
$doc.Alternate=New-Node 'different-runtime' 110 0 Document 'CANARY'
$doc.Alternate.Parent=$web
Check (!(Snapshot 'document').ok) 'Cached runtime identity drift accepted'
New-Tree
$hostNode.Current.NativeWindowHandle=11
Check (!(Snapshot 'all').ok) 'Same name and PID, different HWND'
New-Tree
$hostNode.Current.ProcessId=200
Check (!(Snapshot 'all').ok) 'Same name, different process'
New-Tree
$doc.Parent=New-Node 'sibling' 100 11 Window 'Desktop instance'
Check (!(Snapshot 'document').ok) 'Displaced subtree'
New-Tree
$doc.Current.NativeWindowHandle=13
Check (!(Snapshot 'document').ok) 'Same-process sibling WebView admitted as a child'
New-Tree
$doc.Current.IsOffscreen=$true
Check (!(Snapshot 'document').ok) 'Offscreen WebView document'
New-Tree
$web.Current.NativeWindowHandle=0
Check (!(Snapshot 'document').ok) 'Missing native WebView ancestor'
New-Tree
$doc.OnCache={ $script:rendererBorn=999 }
Check (!(Snapshot 'document').ok) 'Renderer changed during capture'
New-Tree
$leaf.Current.IsPassword=$true
$leaf.Current.Name='CANARY'
$leaf.Data='CANARY'
$view=Snapshot 'document'
Check ($view.ok -and !$view.focused_element -and !$view.selected_elements) 'Sensitive selection/focus'
New-Tree
$script:menu=New-Node 'menu' 100 15 Menu 'Native popup'
$wire.menu=Snapshot 'all'
Check ($wire.menu.root.scope_anchor -eq 15) 'Verified active menu refused'
New-Tree
$hostNode.Children.Clear()
$dialog=New-Node 'dialog' 100 16 Window 'Owned dialog'
$dialogButton=New-Node 'dialog-btn' 100 0 Button 'OK'
$dialogButton.Current.HasKeyboardFocus=$true
Link-Child $hostNode $dialog
Link-Child $dialog $dialogButton
$script:fakeFocus=$dialogButton
$script:relatedPopups=@($dialog)
$dedup=Snapshot 'all'
Check ($dedup.ok -and $dedup.node_count -eq 3 -and $dedup.root.runtime_id -ceq 'host' -and $dedup.focus_runtime_id -ceq 'dialog-btn') 'Owned dialog already traversed in host tree was duplicated'
$dedupJson=($dedup | ConvertTo-Json -Compress -Depth 32)
$hostNode.Children.Clear()
$dialog.Parent=$null
$separate=Snapshot 'all'
Check ($separate.ok -and $separate.focus_runtime_id -ceq 'dialog-btn' -and $separate.focus_anchor -eq 16) 'Separate popup lost scoped focus'
$script:fakeFocus=$script:foreign
$notOurs=Snapshot 'all'
Check (!$notOurs.focused_element -and !$notOurs.focus_runtime_id) 'Foreign focus crossed popup boundary'
Check (([regex]::Matches($dedupJson, '"runtime_id":"dialog"')).Count -eq 1) 'Duplicate dialog node emitted'
New-Tree
$script:snapshotCached=$false
$script:traversalRoot=$hostNode
$script:scopeFocus=$leaf
$liveFocusedControl=Element-Raw $leaf 0 'target' $null @{hwnd=12;pid=110;thread=9;born=234;kind='webview'}
Check ($liveFocusedControl.focused -and !$liveFocusedControl.header_focus) 'Live action readback lost verified focus'
$script:scopeFocus=$null
$liveUnfocusedControl=Element-Raw $leaf 0 'target' $null @{hwnd=12;pid=110;thread=9;born=234;kind='webview'}
Check (!$liveUnfocusedControl.focused -and !$liveUnfocusedControl.header_focus) 'Live action readback falsely reported focus'
New-Tree
$full=Snapshot 'all'
$expected=($full.scope_anchors | Where-Object {$_.hwnd -eq 12})
Check ((Fake-Dispatch $expected).ok -and $script:dispatches -eq 1) 'Verified virtual control refused'
$leaf.Current.IsOffscreen=$true
Check (!(Fake-Dispatch $expected).ok -and $script:dispatches -eq 1) 'Offscreen action'
$leaf.Current.IsOffscreen=$false
$leaf.Current.Name='Changed'
Check (!(Fake-Dispatch $expected).ok -and $script:dispatches -eq 1) 'Changed action fence'
$leaf.Current.Name='Verified button'
$script:rendererBorn=235
Check (!(Fake-Dispatch $expected).ok -and $script:dispatches -eq 1) 'Renderer rebind dispatched'
$script:rendererBorn=234
$script:detached=$true
Check (!(Fake-Dispatch $expected).ok -and $script:dispatches -eq 1) 'Detached renderer dispatched'
if ($EmitSnapshots) {
  $wire | ConvertTo-Json -Depth 40 -Compress
} else {
  "UIA synthetic assertions passed: $script:checks"
}
