[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)]
    [string]$Repository
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

function Find-ReleaseCiRun([string]$Branch, [string]$Head, [int]$PullNumber) {
    # A PAT push normally triggers PR CI, but the Actions inventory can lag the push.
    foreach ($delay in 0, 5, 10) {
        if ($delay) { Start-Sleep -Seconds $delay }
        try {
            $json = gh api --method GET "repos/$Repository/actions/workflows/ci-checks.yml/runs" -f "branch=$Branch" -f "head_sha=$Head" -f 'per_page=100'
            if ($LASTEXITCODE -ne 0) { throw "gh exited with $LASTEXITCODE" }
            $runs = ($json | ConvertFrom-Json).workflow_runs
            foreach ($run in $runs) {
                if ($run.head_branch -cne $Branch -or $run.head_sha -cne $Head -or
                    $null -eq $run.head_repository -or $run.head_repository.full_name -ne $Repository) { continue }
                if ($run.event -eq 'workflow_dispatch') { return $run.id }
                if ($run.event -eq 'pull_request' -and ($run.pull_requests | Where-Object number -eq $PullNumber)) { return $run.id }
            }
        } catch {
            Write-Warning "CI inventory unavailable for $Branch at $Head. Keeping the fallback dispatch."
            break
        }
    }
}

$components = @(
    [pscustomobject]@{
        Name = 'dcc-cua'
        Branch = 'release-please--branches--main--components--dcc-cua'
        ManifestKey = '.'
        Files = @('CHANGELOG.md', 'version.txt')
        SyncCargo = $true
    },
    [pscustomobject]@{
        Name = 'dcc-cua-browser-extension'
        Branch = 'release-please--branches--main--components--dcc-cua-browser-extension'
        ManifestKey = 'browser-extension/chrome'
        Files = @(
            'browser-extension/chrome/CHANGELOG.md',
            'browser-extension/chrome/component-manifest.json',
            'browser-extension/chrome/package-lock.json',
            'browser-extension/chrome/package.json'
        )
        SyncCargo = $false
    }
)

$pullRequests = gh pr list --repo $Repository --state open --json number,headRefName --limit 20 |
    ConvertFrom-Json
if ($LASTEXITCODE -ne 0) { throw "release PR query failed with code $LASTEXITCODE" }

$baseBranch = 'main'
$baseRef = "refs/remotes/origin/$baseBranch"
$expectedBaseCommit = (git rev-parse --verify 'HEAD^{commit}').Trim()
if ($LASTEXITCODE -ne 0) { throw "current release refresh base resolution failed with code $LASTEXITCODE" }
if ($env:GITHUB_SHA -and $env:GITHUB_SHA -ne $expectedBaseCommit) {
    throw "checkout HEAD $expectedBaseCommit does not match workflow base $env:GITHUB_SHA"
}
$workflowBaseCommit = $expectedBaseCommit

git config user.name 'github-actions[bot]'
git config user.email '41898282+github-actions[bot]@users.noreply.github.com'

foreach ($component in $components) {
    $branch = $component.Branch
    $pullRequest = $pullRequests |
        Where-Object { $_.headRefName -eq $branch } |
        Select-Object -First 1
    if (-not $pullRequest) {
        Write-Host "No pending $($component.Name) release PR."
        continue
    }

    git fetch --no-tags --depth=1 origin "+refs/heads/${baseBranch}:${baseRef}"
    if ($LASTEXITCODE -ne 0) { throw "$baseBranch fetch failed with code $LASTEXITCODE" }
    $baseCommit = (git rev-parse --verify "${baseRef}^{commit}").Trim()
    if ($LASTEXITCODE -ne 0) { throw "$baseBranch resolution failed with code $LASTEXITCODE" }
    if ($baseCommit -ne $expectedBaseCommit) {
        # A shallow checkout can contain both commit objects while omitting the
        # parent chain. Fetch only the workflow commit's history; then use the
        # standard ancestry result: 0 means advanced descendant, 1 means a
        # divergent base, and an execution error must fail closed.
        $shallowCheckout = (git rev-parse --is-shallow-repository).Trim()
        if ($LASTEXITCODE -ne 0) { throw "shallow checkout resolution failed with code $LASTEXITCODE" }
        if ($shallowCheckout -eq 'true') {
            git fetch --no-tags --deepen=2147483647 origin $workflowBaseCommit
            if ($LASTEXITCODE -ne 0) { throw "workflow base history fetch failed with code $LASTEXITCODE" }
        }
        $ancestryExit = 0
        try {
            git merge-base --is-ancestor $workflowBaseCommit $baseCommit
            $ancestryExit = $LASTEXITCODE
        } catch {
            throw "workflow base ancestry check failed: $_"
        }
        if ($ancestryExit -ne 0 -and $ancestryExit -ne 1) {
            throw "workflow base ancestry check returned unexpected code $ancestryExit"
        }
        $workflowBaseIsAncestor = $ancestryExit -eq 0
        if ($workflowBaseIsAncestor) {
            Write-Host "main advanced from workflow checkout $expectedBaseCommit to $baseCommit; skipping $($component.Name) release refresh for this run."
            continue
        }
        throw "fetched $baseBranch commit $baseCommit does not match expected base $expectedBaseCommit"
    }

    $releaseRef = "refs/remotes/origin/$branch"
    git fetch origin "+refs/heads/${branch}:${releaseRef}"
    if ($LASTEXITCODE -ne 0) { throw "$branch fetch failed with code $LASTEXITCODE" }
    $releaseHead = (git rev-parse $releaseRef).Trim()
    if ($LASTEXITCODE -ne 0) { throw "$branch resolution failed with code $LASTEXITCODE" }

    git checkout -B $branch $baseCommit
    if ($LASTEXITCODE -ne 0) { throw "$branch reset failed with code $LASTEXITCODE" }

    $releaseManifestJson = (& git show "${releaseRef}:.release-please-manifest.json") -join "`n"
    if ($LASTEXITCODE -ne 0) { throw "$branch release manifest read failed with code $LASTEXITCODE" }
    $releaseManifest = $releaseManifestJson | ConvertFrom-Json
    $baseManifest = Get-Content .release-please-manifest.json -Raw | ConvertFrom-Json
    $manifestKey = $component.ManifestKey
    $componentVersion = $releaseManifest.PSObject.Properties[$manifestKey].Value
    if (-not $componentVersion) { throw "$branch release manifest omitted $manifestKey" }
    $baseProperty = $baseManifest.PSObject.Properties[$manifestKey]
    if (-not $baseProperty) { throw "main release manifest omitted $manifestKey" }
    $baseProperty.Value = $componentVersion
    $baseManifest | ConvertTo-Json | Set-Content .release-please-manifest.json -Encoding utf8NoBOM

    $restoreArguments = @('checkout', $releaseRef, '--') + @($component.Files)
    & git @restoreArguments
    if ($LASTEXITCODE -ne 0) { throw "$branch release file restore failed with code $LASTEXITCODE" }

    $stageFiles = @('.release-please-manifest.json') + @($component.Files)
    if ($component.SyncCargo) {
        $manifest = Get-Content .release-please-manifest.json -Raw | ConvertFrom-Json
        $version = $manifest.'.'
        & pwsh -NoProfile -File scripts/sync-cargo-workspace-version.ps1 -Version $version
        if ($LASTEXITCODE -ne 0) { throw "$branch workspace version sync failed with code $LASTEXITCODE" }
        & python -B "$PSScriptRoot/normalize_release_notes.py" CHANGELOG.md --repository $Repository --version $version
        if ($LASTEXITCODE -ne 0) { throw "$branch changelog normalization failed" }
        $stageFiles += @('Cargo.toml', 'Cargo.lock')
    }

    & git add -- @stageFiles
    if ($LASTEXITCODE -ne 0) { throw "$branch staging failed with code $LASTEXITCODE" }
    if (git diff --cached --quiet) {
        Write-Host "$branch is already based on current main."
    } else {
        git commit -m "chore: refresh $($component.Name) release branch from main"
        if ($LASTEXITCODE -ne 0) { throw "$branch commit failed with code $LASTEXITCODE" }
    }

    $lease = "refs/heads/${branch}:${releaseHead}"
    git push "--force-with-lease=$lease" origin "HEAD:refs/heads/$branch"
    if ($LASTEXITCODE -ne 0) { throw "$branch update failed with code $LASTEXITCODE" }
    $pushedHead = (git rev-parse --verify 'HEAD^{commit}').Trim()
    if ($LASTEXITCODE -ne 0) { throw "$branch pushed head resolution failed" }
    if ($component.SyncCargo) {
        # GitHub can briefly report the pre-push PR head. Never edit notes
        # from that stale response or from a later refresh of the branch.
        foreach ($delay in 0, 2, 5, 10) {
            if ($delay) { Start-Sleep -Seconds $delay }
            $prJson = gh pr view $pullRequest.number --repo $Repository --json body,headRefOid,state
            if ($LASTEXITCODE -ne 0) { throw "$branch release note lookup failed" }
            $current = $prJson | ConvertFrom-Json
            if ($current.state -ne 'OPEN' -or $current.headRefOid -ceq $pushedHead) { break }
        }
        if ($current.state -eq 'OPEN' -and $current.headRefOid -ceq $pushedHead) {
            $notesPath = [IO.Path]::GetTempFileName()
            try {
                [IO.File]::WriteAllText($notesPath, $current.body)
                & python -B "$PSScriptRoot/normalize_release_notes.py" $notesPath --repository $Repository --version $version
                if ($LASTEXITCODE -ne 0) { throw "$branch PR note normalization failed" }
                if ([IO.File]::ReadAllText($notesPath) -cne $current.body) {
                    $notesRef = git ls-remote --refs origin "refs/heads/$branch"
                    if ($LASTEXITCODE -ne 0) { throw "$branch release note head check failed" }
                    if ($notesRef -and ($notesRef -split '\s+')[0] -ceq $pushedHead) {
                        gh pr edit $pullRequest.number --repo $Repository --body-file $notesPath
                        if ($LASTEXITCODE -ne 0) { throw "$branch PR note update failed" }
                    }
                }
            } finally {
                Remove-Item -LiteralPath $notesPath -Force
            }
        }
    }
    $existingRun = Find-ReleaseCiRun $branch $pushedHead $pullRequest.number
    if ($null -ne $existingRun) {
        Write-Host "CI run $existingRun already covers $branch at $pushedHead."
        continue
    }
    $remoteRef = git ls-remote --refs origin "refs/heads/$branch"
    if ($LASTEXITCODE -ne 0) { throw "$branch remote head lookup failed" }
    if (-not $remoteRef -or ($remoteRef -split '\s+')[0] -cne $pushedHead) {
        Write-Host "$branch moved since refresh. Skipping CI dispatch for $pushedHead."
        continue
    }
    gh workflow run ci-checks.yml --repo $Repository --ref $branch
    if ($LASTEXITCODE -ne 0) { throw "$branch CI dispatch failed with code $LASTEXITCODE" }
}
