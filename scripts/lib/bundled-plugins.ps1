# 폴더 아래 파일의 상대 경로(\ 구분)를 낸다.
function Get-BundledPluginFiles([string]$Root) {
    $dir = Get-Item -LiteralPath $Root -Force -ErrorAction Stop
    if (-not $dir.PSIsContainer -or ($dir.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw "Invalid plugin directory: $Root"
    }
    $base = $dir.FullName.TrimEnd('\') + '\'
    $pending = [Collections.Generic.Stack[string]]::new()
    $pending.Push($dir.FullName)
    $paths = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    while ($pending.Count) {
        foreach ($entry in Get-ChildItem -LiteralPath $pending.Pop() -Force -ErrorAction Stop) {
            if (($entry.Attributes -band [IO.FileAttributes]::ReparsePoint) -or $entry.LinkType -eq 'HardLink') {
                throw "Unexpected plugin link: $($entry.FullName)"
            }
            if ($entry.PSIsContainer) {
                $pending.Push($entry.FullName)
            } else {
                [void]$paths.Add($entry.FullName.Substring($base.Length))
            }
        }
    }
    return ,$paths
}

# 풀린 트리의 plugins 폴더가 스테이징 폴더와 파일 집합·SHA256 모두 같은지 본다.
function Assert-BundledPluginFiles([string]$BundledPluginsDir, [string]$Root, [string]$Label) {
    if (-not (Test-Path -LiteralPath $Root)) {
        throw "$Label has no plugins folder ($Root)"
    }
    $want = Get-BundledPluginFiles $BundledPluginsDir
    $got = Get-BundledPluginFiles $Root
    $missing = @($want | Where-Object { -not $got.Contains($_) })
    $extra = @($got | Where-Object { -not $want.Contains($_) })
    if ($missing.Count -gt 0 -or $extra.Count -gt 0) {
        throw "bundled plugins in $Label differ from $BundledPluginsDir; missing: $($missing -join ', '); extra: $($extra -join ', ')"
    }
    foreach ($f in $want) {
        $a = (Get-FileHash -LiteralPath (Join-Path $BundledPluginsDir $f) -Algorithm SHA256 -ErrorAction Stop).Hash
        $b = (Get-FileHash -LiteralPath (Join-Path $Root $f) -Algorithm SHA256 -ErrorAction Stop).Hash
        if ($a -ne $b) {
            throw "$f in $Label differs from $BundledPluginsDir"
        }
    }
    Write-Host "  plugins $Label :: $($want.Count) files match $BundledPluginsDir"
}
