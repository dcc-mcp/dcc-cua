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
}

Write-Output "Validated $($skillDirectories.Count) Agent Skills."
