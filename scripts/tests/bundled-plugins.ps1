# Run with pwsh on Windows, on a volume supporting NTFS links.
Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"
. (Join-Path $PSScriptRoot "..\lib\bundled-plugins.ps1")

function Assert-Rejected([string]$Reason) {
    try {
        Assert-BundledPluginFiles $source $copy "fixture"
    } catch {
        if ($_.Exception.Message.Contains($Reason)) { return }
        throw
    }
    throw "Accepted invalid package, expected $Reason"
}

$temp = Join-Path $env:TEMP "tasty-bundle-$([guid]::NewGuid())"
$source = Join-Path $temp "source"
$copy = Join-Path $temp "final tree"
try {
    New-Item -ItemType Directory -Path $source -Force | Out-Null
    [IO.File]::WriteAllText((Join-Path $source "resources.json"), "resource")
    [IO.File]::WriteAllText((Join-Path $source "file[1]"), "original")
    Copy-Item -LiteralPath $source -Destination $copy -Recurse
    Assert-BundledPluginFiles $source $copy "fixture"

    $resource = Join-Path $copy "resources.json"
    Move-Item -LiteralPath $resource -Destination (Join-Path $temp "resource")
    Assert-Rejected "missing: resources.json"
    Copy-Item (Join-Path $temp "resource") (Join-Path $copy "Resources.json")
    Assert-Rejected "extra: Resources.json"
    Remove-Item -LiteralPath $resource
    New-Item -ItemType HardLink -Path $resource -Target (Join-Path $temp "resource") | Out-Null
    Assert-Rejected "Unexpected plugin link"
    Remove-Item -LiteralPath $resource
    Move-Item (Join-Path $temp "resource") $resource

    $junction = Join-Path $copy "extra"
    New-Item -ItemType Directory -Path (Join-Path $temp "empty") | Out-Null
    New-Item -ItemType Junction -Path $junction -Target (Join-Path $temp "empty") | Out-Null
    Assert-Rejected "Unexpected plugin link"
    [IO.Directory]::Delete($junction)

    [IO.File]::WriteAllText((Join-Path $copy "file[1]"), "modified")
    Assert-Rejected "file[1] in fixture differs"
    Write-Host "PASS"
} finally {
    if (Test-Path -LiteralPath $temp) { Remove-Item -LiteralPath $temp -Recurse -Force }
}
