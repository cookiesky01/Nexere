# Nexere 构建脚本公共函数：版本校验、文档同步校验、产物新鲜度校验、打包辅助。
# 由 installer/build-portable.ps1 与 installer/build-installer.ps1 点源加载。
# 兼容 Windows PowerShell 5.1 与 PowerShell 7（本文件须保存为 UTF-8 with BOM，PS 5.1 才能正确读中文）。

$ErrorActionPreference = 'Stop'

function Get-RepoRoot {
    param([Parameter(Mandatory = $true)][string]$ScriptRoot)
    return (Resolve-Path -LiteralPath (Join-Path $ScriptRoot '..')).Path
}

function Read-Utf8Text {
    param([Parameter(Mandatory = $true)][string]$Path)
    if (-not (Test-Path -LiteralPath $Path)) { throw "缺少文件：$Path" }
    return [System.IO.File]::ReadAllText($Path, [System.Text.Encoding]::UTF8)
}

function Resolve-DistDir {
    param([string]$RepoRoot, [string]$DistDir = '')
    if (-not $DistDir) { $DistDir = Join-Path $RepoRoot 'dist' }
    elseif (-not [System.IO.Path]::IsPathRooted($DistDir)) { $DistDir = Join-Path $RepoRoot $DistDir }
    return [System.IO.Path]::GetFullPath($DistDir)
}

function Resolve-Makensis {
    param([string]$Explicit = '')
    $candidates = New-Object System.Collections.Generic.List[string]
    if ($Explicit) { $candidates.Add($Explicit) }
    if ($env:NEXERE_MAKENSIS) { $candidates.Add($env:NEXERE_MAKENSIS) }
    $cmd = Get-Command makensis -ErrorAction SilentlyContinue
    if ($cmd) { $candidates.Add($cmd.Source) }
    if ($env:LOCALAPPDATA) { $candidates.Add((Join-Path $env:LOCALAPPDATA 'tauri\NSIS\makensis.exe')) }
    foreach ($c in $candidates) {
        if ($c -and (Test-Path -LiteralPath $c)) { return (Resolve-Path -LiteralPath $c).Path }
    }
    throw @"
找不到 makensis。可任选一种方式：
  1) 安装 NSIS 3 并确保 makensis 在 PATH 中；
  2) 设置环境变量 NEXERE_MAKENSIS 指向 makensis.exe；
  3) 传 -Makensis "C:\path\to\makensis.exe"。
本机 Tauri 自带的路径通常是 %LOCALAPPDATA%\tauri\NSIS\makensis.exe。
"@
}

# 所有版本号落点。返回 @(@{ Key; Value; Expected }, ...)，Expected 仅用于 4 段版本号（VIProductVersion）。
function Get-VersionSites {
    param([Parameter(Mandatory = $true)][string]$RepoRoot)

    $sites = New-Object System.Collections.Generic.List[object]
    function Add-Site {
        param([string]$Key, [string]$Value, [string]$Expected = '')
        $sites.Add([pscustomobject]@{ Key = $Key; Value = $Value; Expected = $Expected })
    }

    # 1) 根 Cargo.toml 的 [workspace.package].version —— 版本的唯一权威来源
    $rootCargoPath = Join-Path $RepoRoot 'Cargo.toml'
    $rootCargo = Read-Utf8Text $rootCargoPath
    $section = [regex]::Match($rootCargo, '(?ms)^\[workspace\.package\]\s*$(.*?)(?=^\[|\z)')
    if (-not $section.Success) { throw "Cargo.toml 中找不到 [workspace.package] 段：$rootCargoPath" }
    $m = [regex]::Match($section.Groups[1].Value, '(?m)^version\s*=\s*"([^"]+)"')
    if (-not $m.Success) { throw "Cargo.toml 的 [workspace.package] 中找不到 version：$rootCargoPath" }
    $rootVersion = $m.Groups[1].Value
    Add-Site 'Cargo.toml [workspace.package].version' $rootVersion

    # 2) 桌面端 Cargo.toml
    $desktopCargoPath = Join-Path $RepoRoot 'apps\desktop\src-tauri\Cargo.toml'
    $desktopCargo = Read-Utf8Text $desktopCargoPath
    $m = [regex]::Match($desktopCargo, '(?m)^version\s*=\s*"([^"]+)"')
    if (-not $m.Success) { throw "apps/desktop/src-tauri/Cargo.toml 中找不到 version" }
    Add-Site 'apps/desktop/src-tauri/Cargo.toml version' $m.Groups[1].Value

    # 3) tauri.conf.json
    $tauriConfPath = Join-Path $RepoRoot 'apps\desktop\src-tauri\tauri.conf.json'
    $tauriConf = Read-Utf8Text $tauriConfPath | ConvertFrom-Json
    Add-Site 'apps/desktop/src-tauri/tauri.conf.json version' ([string]$tauriConf.version)

    # 4) ui/package.json
    $uiPkgPath = Join-Path $RepoRoot 'ui\package.json'
    $uiPkg = Read-Utf8Text $uiPkgPath | ConvertFrom-Json
    Add-Site 'ui/package.json version' ([string]$uiPkg.version)

    # 5) ui/package-lock.json（根 version 与 packages[""].version；两者都必须跟上）
    # 注意：不能对 lockfile 用 ConvertFrom-Json —— Windows PowerShell 5.1 遇到
    # packages 里的空字符串键 "" 会抛“参数 name 的值无效”。这里用正则只读两处版本。
    $lockPath = Join-Path $RepoRoot 'ui\package-lock.json'
    if (Test-Path -LiteralPath $lockPath) {
        $lockText = Read-Utf8Text $lockPath
        $m = [regex]::Match($lockText, '(?m)^  "version":\s*"([^"]+)"')
        if ($m.Success) {
            Add-Site 'ui/package-lock.json version' $m.Groups[1].Value
        } else {
            Add-Site 'ui/package-lock.json version' '<缺失>'
        }
        $m = [regex]::Match($lockText, '(?ms)^    "":\s*\{.*?^\s{6}"version":\s*"([^"]+)"')
        if ($m.Success) {
            Add-Site 'ui/package-lock.json packages[""].version' $m.Groups[1].Value
        } else {
            Add-Site 'ui/package-lock.json packages[""].version' '<缺失>'
        }
    } else {
        Add-Site 'ui/package-lock.json' '<文件缺失>'
    }

    # 6) installer/nexere.nsi
    $nsiPath = Join-Path $RepoRoot 'installer\nexere.nsi'
    $nsi = Read-Utf8Text $nsiPath
    $m = [regex]::Match($nsi, '(?m)^!define\s+PRODUCT_VERSION\s+"([^"]+)"')
    if (-not $m.Success) { throw "installer/nexere.nsi 中找不到 PRODUCT_VERSION 定义" }
    Add-Site 'installer/nexere.nsi PRODUCT_VERSION' $m.Groups[1].Value
    $m = [regex]::Match($nsi, '(?m)^VIProductVersion\s+"([^"]+)"')
    if (-not $m.Success) { throw "installer/nexere.nsi 中找不到 VIProductVersion" }
    Add-Site 'installer/nexere.nsi VIProductVersion' $m.Groups[1].Value ("$rootVersion.0")

    return $sites
}

# 校验所有版本号落点一致；返回权威版本号（Cargo.toml）。-Version 可选，用于额外断言调用方期望的版本。
function Assert-VersionConsistency {
    param(
        [Parameter(Mandatory = $true)][string]$RepoRoot,
        [string]$Version = ''
    )

    $sites = @(Get-VersionSites -RepoRoot $RepoRoot)
    $rootVersion = ($sites | Where-Object { $_.Key -eq 'Cargo.toml [workspace.package].version' }).Value

    if ($rootVersion -notmatch '^\d+\.\d+\.\d+$') {
        throw "Cargo.toml 的版本号 '$rootVersion' 不是 x.y.z 形式，无法用于打包命名。"
    }
    if ($Version -and ($Version -ne $rootVersion)) {
        throw "传入的 -Version $Version 与 Cargo.toml 中的 $rootVersion 不一致。请只改版本文件，不要单独改打包参数。"
    }

    $bad = @($sites | Where-Object {
        $expected = if ($_.Expected) { $_.Expected } else { $rootVersion }
        $_.Value -ne $expected
    })
    if ($bad.Count -gt 0) {
        $lines = @($bad | ForEach-Object {
            $expected = if ($_.Expected) { $_.Expected } else { $rootVersion }
            "  - {0} = {1}（期望 {2}）" -f $_.Key, $_.Value, $expected
        })
        throw ("版本号不一致（以 Cargo.toml 的 {0} 为准）：`n{1}`n请把以上落点统一到 {0} 后重试（ui/package-lock.json 与 nsi 的 VIProductVersion 最容易漏）。" -f $rootVersion, ($lines -join "`n"))
    }
    return $rootVersion
}

# 校验文档已同步到指定版本，避免"代码/安装包升级了、文档还是旧版本"。可用 -SkipDocSync 跳过（仅调试用）。
function Assert-DocsSync {
    param(
        [Parameter(Mandatory = $true)][string]$RepoRoot,
        [Parameter(Mandatory = $true)][string]$Version
    )

    $problems = New-Object System.Collections.Generic.List[string]
    $vEsc = [regex]::Escape($Version)

    $readme = Read-Utf8Text (Join-Path $RepoRoot 'README.md')
    foreach ($artifact in @("Nexere_${Version}_x64-setup.exe", "Nexere_${Version}_x64-portable.zip")) {
        if ($readme -notmatch [regex]::Escape($artifact)) {
            $problems.Add("README.md 未出现产物名 $artifact（下载/安装章节未同步到 $Version）")
        }
    }

    $changelog = Read-Utf8Text (Join-Path $RepoRoot 'CHANGELOG.md')
    if ($changelog -notmatch "(?m)^##\s+\[?$vEsc\]?(\s|$|—|-|–)") {
        $problems.Add("CHANGELOG.md 缺少条目：## $Version")
    }

    $features = Read-Utf8Text (Join-Path $RepoRoot 'docs\FEATURES.md')
    if ($features -notmatch "v$vEsc") {
        $problems.Add("docs/FEATURES.md 头部/正文未出现 v$Version")
    }

    $roadmap = Read-Utf8Text (Join-Path $RepoRoot 'docs\ROADMAP.md')
    if ($roadmap -notmatch "v$vEsc") {
        $problems.Add("docs/ROADMAP.md 未出现当前版本 v$Version")
    }

    $bugReview = Read-Utf8Text (Join-Path $RepoRoot 'docs\BUG-REVIEW.md')
    if ($bugReview -notmatch $vEsc) {
        $problems.Add("docs/BUG-REVIEW.md 未出现 $Version")
    }

    $usagePath = Join-Path $RepoRoot '使用说明.txt'
    if (Test-Path -LiteralPath $usagePath) {
        $usage = Read-Utf8Text $usagePath
        if ($usage -notmatch "Nexere\s+$vEsc") {
            $problems.Add("使用说明.txt 未出现 Nexere $Version")
        }
    } else {
        $problems.Add("缺少根目录 使用说明.txt")
    }

    if ($problems.Count -gt 0) {
        throw ("文档尚未同步到 {0}：`n  - {1}`n请先更新这些文档再打包（确认只是调试时才加 -SkipDocSync）。" -f $Version, ($problems -join "`n  - "))
    }
}

# 返回给定路径集合中最晚的文件修改时间（UTC）及对应文件。目录递归、跳过不存在的路径。
function Get-LatestWriteTimeUtc {
    param([Parameter(Mandatory = $true)][string[]]$Paths)
    $latest = [datetime]::MinValue
    $latestPath = ''
    foreach ($p in $Paths) {
        if (-not (Test-Path -LiteralPath $p)) { continue }
        $item = Get-Item -LiteralPath $p -Force
        if ($item.PSIsContainer) {
            $files = Get-ChildItem -LiteralPath $p -Recurse -File -Force -ErrorAction SilentlyContinue
            foreach ($f in $files) {
                if ($f.LastWriteTimeUtc -gt $latest) { $latest = $f.LastWriteTimeUtc; $latestPath = $f.FullName }
            }
        } else {
            if ($item.LastWriteTimeUtc -gt $latest) { $latest = $item.LastWriteTimeUtc; $latestPath = $item.FullName }
        }
    }
    return [pscustomobject]@{ Time = $latest; Path = $latestPath }
}

# 比较产物与最近源码修改时间；产物早于源码即失败（除非 -SkipFreshnessCheck）。
function Assert-ArtifactFresh {
    param(
        [Parameter(Mandatory = $true)][string]$Artifact,
        [Parameter(Mandatory = $true)][string]$Label,
        [Parameter(Mandatory = $true)][object]$Source,
        [switch]$Skip
    )
    if (-not (Test-Path -LiteralPath $Artifact)) {
        throw "缺少${Label}：$Artifact`n请先完成构建（不要加 -SkipBuild），或确认构建步骤已执行。"
    }
    if ($Skip) { return }
    $a = Get-Item -LiteralPath $Artifact
    if ($Source.Time -gt $a.LastWriteTimeUtc) {
        throw ("{0} 已过期：产物生成于 {1}，但源码在 {2} 之后还有修改（最新：{3}）。`n请重新构建后再打包；仅在确认可接受旧产物时才加 -SkipFreshnessCheck。" -f `
            $Label, $a.LastWriteTime.ToString('MM-dd HH:mm:ss'), $Source.Time.ToLocalTime().ToString('MM-dd HH:mm:ss'), $Source.Path)
    }
}

function Get-FileSha256 {
    param([Parameter(Mandatory = $true)][string]$Path)
    return (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant()
}

function Write-Utf8NoBom {
    param([Parameter(Mandatory = $true)][string]$Path, [Parameter(Mandatory = $true)][string]$Text)
    [System.IO.File]::WriteAllText($Path, $Text, (New-Object System.Text.UTF8Encoding($false)))
}
