[CmdletBinding()]
param()

$ErrorActionPreference = "Stop"
$skillRoots = @(
    (Join-Path $PSScriptRoot "..\skills"),
    (Join-Path $PSScriptRoot "..\plugins\dcc-cua-computer-use\skills")
)
$skillDirectories = @(foreach ($root in $skillRoots) {
    Get-ChildItem -LiteralPath $root -Directory
})

foreach ($directory in $skillDirectories) {
    $skillPath = Join-Path $directory.FullName "SKILL.md"
    if (-not (Test-Path -LiteralPath $skillPath -PathType Leaf)) {
        throw "Missing SKILL.md: $skillPath"
    }
    $content = Get-Content -LiteralPath $skillPath -Raw
    if ($content -notmatch "(?m)^name:\s+$([regex]::Escape($directory.Name))\s*$") {
        throw "Skill name does not match directory: $skillPath"
    }
    foreach ($field in @("description:", "metadata:", "  dcc-mcp:")) {
        if ($content -notmatch "(?m)^$([regex]::Escape($field))") {
            throw "Missing frontmatter field '$field': $skillPath"
        }
    }
    if ($content -match "(?m)^version:\s") {
        throw "Version must live under metadata.dcc-mcp: $skillPath"
    }
    if ($content -match "(?i)dcc-mcp-cli(?:\.exe)?(?:\s*[\\``]\s*\r?\n\s*|\s+)components\s+(?:[\\``]\s*\r?\n\s*)?(ensure|status)") {
        throw "Use canonical 'dccmcp components ...' instead of legacy 'dcc-mcp-cli components ...': $skillPath"
    }
    $canonicalInstallLinkPattern = "\[[^\]]+\]\(https://github\.com/dcc-mcp/dcc-cua#install-and-enable-the-official-cli\)"
    if ($content -notmatch $canonicalInstallLinkPattern) {
        throw "Skill must link to the canonical install guide (https://github.com/dcc-mcp/dcc-cua#install-and-enable-the-official-cli): $skillPath"
    }
}

# Enforce parity across mirrored standalone and plugin-bundled Skill pairs.
$repoRoot = Split-Path -Parent $PSScriptRoot
$identicalPairs = @(
    @{
        A = (Join-Path $repoRoot "skills\dcc-model-quality\SKILL.md")
        B = (Join-Path $repoRoot "plugins\dcc-cua-computer-use\skills\dcc-model-quality\SKILL.md")
    }
)
foreach ($pair in $identicalPairs) {
    $a = (Get-Content -LiteralPath $pair.A -Raw) -replace "`r`n", "`n"
    $b = (Get-Content -LiteralPath $pair.B -Raw) -replace "`r`n", "`n"
    if ($a -ne $b) {
        throw "Mirrored Skill files drifted out of sync: $($pair.A) vs $($pair.B)"
    }
}

$versionPairs = @(
    @{
        A = (Join-Path $repoRoot "skills\cua-cli\SKILL.md")
        B = (Join-Path $repoRoot "plugins\dcc-cua-computer-use\skills\cua-cli\SKILL.md")
    }
)
foreach ($pair in $versionPairs) {
    $va = [regex]::Match((Get-Content -LiteralPath $pair.A -Raw), '(?m)^\s{4}version:\s*"?([^"\r\n]+)"?\s*$').Groups[1].Value
    $vb = [regex]::Match((Get-Content -LiteralPath $pair.B -Raw), '(?m)^\s{4}version:\s*"?([^"\r\n]+)"?\s*$').Groups[1].Value
    if (-not $va -or $va -ne $vb) {
        throw "Paired Skill metadata.dcc-mcp.version mismatch ($va vs $vb): $($pair.A) vs $($pair.B)"
    }
}

Write-Output "Validated $($skillDirectories.Count) Agent Skills (plus mirror/version parity)."
