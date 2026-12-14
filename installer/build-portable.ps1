# 构建 Nexere 便携版（免安装版）zip。
#
# 用法（在仓库根目录）：
#   powershell -ExecutionPolicy Bypass -File installer\build-portable.ps1
#   powershell -ExecutionPolicy Bypass -File installer\build-portable.ps1 -SkipBuild   # 产物已由 lead 构建好，只组装+校验+打包
#
# 产物：
#   dist\Nexere_<version>_x64-portable.zip
#   dist\Nexere_<version>_x64-portable.zip.sha256
#
# 默认行为：严格校验版本号一致、文档已同步到该版本、二进制晚于源码（防止把旧 exe 打进新包）。
# -SkipBuild            跳过 npm/cargo 构建，直接使用现有产物（仍做版本/新鲜度/文档校验）
# -SkipFreshnessCheck   跳过"产物晚于源码"校验（仅调试用）
# -SkipDocSync          跳过"文档已同步到该版本"校验（仅调试用）
# -Version <x.y.z>      额外断言版本；默认从 Cargo.toml 读取
# -DistDir <dir>        输出目录；默认 <repo>\dist
# -KeepStage            保留临时暂存目录（排查用）
[CmdletBinding()]
param(
    [string]$Version = '',
    [switch]$SkipBuild,
    [switch]$SkipFreshnessCheck,
    [switch]$SkipDocSync,
    [string]$DistDir = '',
    [switch]$KeepStage
)

. (Join-Path $PSScriptRoot 'common.ps1')

$repo = Get-RepoRoot -ScriptRoot $PSScriptRoot
$dist = Resolve-DistDir -RepoRoot $repo -DistDir $DistDir
$ver = Assert-VersionConsistency -RepoRoot $repo -Version $Version
if (-not $SkipDocSync) { Assert-DocsSync -RepoRoot $repo -Version $ver }

$ui = Join-Path $repo 'ui'
$uiDist = Join-Path $ui 'dist\index.html'
$rootTarget = Join-Path $repo 'target\release'
$cliExe = Join-Path $rootTarget 'nexere.exe'
$webExe = Join-Path $rootTarget 'nexere-web.exe'
$desktopExe = Join-Path $repo 'apps\desktop\src-tauri\target\release\nexere-desktop.exe'

function Invoke-Checked {
    param([string]$What, [scriptblock]$Body)
    # PS 5.1 会把原生命令写到 stderr 的普通提示（如 npm warn）当成终止错误；
    # 这里临时放宽，改由退出码判断成功与否。
    $prevEap = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try { & $Body } finally { $ErrorActionPreference = $prevEap }
    if ($LASTEXITCODE -ne 0) { throw "$What 失败（退出码 $LASTEXITCODE）。" }
}

if (-not $SkipBuild) {
    foreach ($tool in @('npm', 'cargo')) {
        if (-not (Get-Command $tool -ErrorAction SilentlyContinue)) {
            throw "找不到 $tool。请先把 Rust/Node 工具链加入 PATH（例如先加载 rustup 环境：`. `$HOME\.cargo\env.ps1`；若使用自定义工具链目录，请按其环境脚本设置 CARGO_HOME / RUSTUP_HOME），或确认产物已构建好后加 -SkipBuild。"
        }
    }

    Write-Host '[1/4] 构建前端（ui）...'
    Push-Location -LiteralPath $ui
    try {
        if (-not (Test-Path -LiteralPath (Join-Path $ui 'node_modules'))) {
            Invoke-Checked 'npm ci' { & npm ci }
        }
        Invoke-Checked 'npm run build' { & npm run build }
    } finally { Pop-Location }

    Write-Host '[2/4] 构建 CLI 与 Web（nexere-ssh-cli、nexere-web）...'
    Push-Location -LiteralPath $repo
    try {
        Invoke-Checked 'cargo build --release -p nexere-ssh-cli -p nexere-web' { & cargo build --release -p nexere-ssh-cli -p nexere-web }
    } finally { Pop-Location }

    Write-Host '[3/4] 构建桌面端（--features custom-protocol，LTO=thin，jobs=6）...'
    $oldLto = $env:CARGO_PROFILE_RELEASE_LTO
    $oldJobs = $env:CARGO_BUILD_JOBS
    $env:CARGO_PROFILE_RELEASE_LTO = 'thin'
    $env:CARGO_BUILD_JOBS = '6'
    Push-Location -LiteralPath (Join-Path $repo 'apps\desktop\src-tauri')
    try {
        Invoke-Checked 'cargo build --release --features custom-protocol' { & cargo build --release --features custom-protocol }
    } finally {
        Pop-Location
        if ($null -eq $oldLto) { Remove-Item Env:CARGO_PROFILE_RELEASE_LTO -ErrorAction SilentlyContinue } else { $env:CARGO_PROFILE_RELEASE_LTO = $oldLto }
        if ($null -eq $oldJobs) { Remove-Item Env:CARGO_BUILD_JOBS -ErrorAction SilentlyContinue } else { $env:CARGO_BUILD_JOBS = $oldJobs }
    }
}

Write-Host "[4/4] 校验产物、组装并压缩（版本 $ver）..."

# 源码新鲜度：桌面端包含 UI 构建产物与 ui/src；CLI/Web 只看 crates 与根 Cargo 文件。
$cliSource = Get-LatestWriteTimeUtc -Paths @(
    (Join-Path $repo 'crates'),
    (Join-Path $repo 'Cargo.toml'),
    (Join-Path $repo 'Cargo.lock')
)
$desktopSource = Get-LatestWriteTimeUtc -Paths @(
    (Join-Path $repo 'crates'),
    (Join-Path $repo 'apps\desktop\src-tauri\src'),
    (Join-Path $repo 'apps\desktop\src-tauri\Cargo.toml'),
    (Join-Path $repo 'apps\desktop\src-tauri\tauri.conf.json'),
    (Join-Path $repo 'ui\src'),
    (Join-Path $repo 'ui\dist\index.html'),
    (Join-Path $repo 'ui\index.html'),
    (Join-Path $repo 'ui\package.json'),
    (Join-Path $repo 'ui\vite.config.ts')
)

if (-not (Test-Path -LiteralPath $uiDist)) {
    throw "缺少 UI 构建产物 ui\dist\index.html，无法确认桌面端内嵌的是最新前端。请先构建 UI（去掉 -SkipBuild 重跑，或 `cd ui; npm run build`）。"
}

$skipCheck = [bool]$SkipFreshnessCheck
Assert-ArtifactFresh -Artifact $cliExe -Label 'CLI 可执行文件 target\release\nexere.exe' -Source $cliSource -Skip:$skipCheck
Assert-ArtifactFresh -Artifact $webExe -Label 'Web 可执行文件 target\release\nexere-web.exe' -Source $cliSource -Skip:$skipCheck
Assert-ArtifactFresh -Artifact $desktopExe -Label '桌面端可执行文件 apps\desktop\src-tauri\target\release\nexere-desktop.exe' -Source $desktopSource -Skip:$skipCheck

# 二进制版本校验：CLI 用 --version；桌面端读 PE VersionInfo。
$vEsc = [regex]::Escape($ver)
$prevEap = $ErrorActionPreference
$ErrorActionPreference = 'Continue'
try { $cliVer = (& $cliExe --version 2>&1 | Out-String).Trim() } finally { $ErrorActionPreference = $prevEap }
if ($cliVer -notmatch ("(^|\s)$vEsc(\s|$)")) {
    throw "CLI 版本不符：$cliExe --version 输出 '$cliVer'，期望包含 $ver。请重新构建 CLI。"
}
$vi = (Get-Item -LiteralPath $desktopExe).VersionInfo
$fileVer = [string]$vi.FileVersion
$prodVer = [string]$vi.ProductVersion
if (($fileVer -notmatch "^$vEsc(\.0)?$") -or ($prodVer -notmatch "^$vEsc(\.0)?$")) {
    throw ("桌面端可执行文件版本不符：$desktopExe 的 FileVersion='$fileVer'、ProductVersion='$prodVer'，期望 $ver。`n这通常是把旧版本 exe 留在 target 里了：请重新构建桌面端。" )
}

New-Item -ItemType Directory -Path $dist -Force | Out-Null
$zipName = "Nexere_${ver}_x64-portable.zip"
$zipPath = Join-Path $dist $zipName
$sidecarPath = "$zipPath.sha256"

$stage = Join-Path ([System.IO.Path]::GetTempPath()) ("nexere-portable-$ver-" + [guid]::NewGuid().ToString('N').Substring(0, 8))
New-Item -ItemType Directory -Path $stage -Force | Out-Null

try {
    # 暂存：Nexere.exe（桌面端，改名与产品一致）+ CLI + Web + 说明文档
    Copy-Item -LiteralPath $desktopExe -Destination (Join-Path $stage 'Nexere.exe')
    Copy-Item -LiteralPath $cliExe -Destination (Join-Path $stage 'nexere-cli.exe')
    Copy-Item -LiteralPath $webExe -Destination (Join-Path $stage 'nexere-web.exe')
    foreach ($f in @('README.md', 'CHANGELOG.md', 'LICENSE', '使用说明.txt')) {
        $src = Join-Path $repo $f
        if (-not (Test-Path -LiteralPath $src)) { throw "缺少要打包的文档：$src" }
        Copy-Item -LiteralPath $src -Destination (Join-Path $stage $f)
    }
    $stageDocs = Join-Path $stage 'docs'
    New-Item -ItemType Directory -Path $stageDocs -Force | Out-Null
    foreach ($d in @('FEATURES.md', 'USER-GUIDE.md', ("EVIDENCE-$ver.md"))) {
        $srcDoc = Join-Path $repo ("docs\" + $d)
        if (-not (Test-Path -LiteralPath $srcDoc)) { throw "缺少要打包的文档：$srcDoc" }
        Copy-Item -LiteralPath $srcDoc -Destination (Join-Path $stageDocs $d)
    }
    $shotsSrc = Join-Path $repo 'docs\screenshots'
    if (Test-Path -LiteralPath $shotsSrc) {
        Copy-Item -LiteralPath $shotsSrc -Destination (Join-Path $stageDocs 'screenshots') -Recurse
    }

    # 生成 SHA256SUMS.txt：覆盖除自身外的全部文件，格式 `<sha256>  <相对路径>`（/ 分隔），按路径排序。
    $files = @(Get-ChildItem -LiteralPath $stage -Recurse -File | Sort-Object FullName)
    $lines = New-Object System.Collections.Generic.List[string]
    foreach ($f in $files) {
        $rel = $f.FullName.Substring($stage.Length + 1).Replace('\', '/')
        $lines.Add((Get-FileSha256 -Path $f.FullName) + '  ' + $rel)
    }
    $sumsPath = Join-Path $stage 'SHA256SUMS.txt'
    Write-Utf8NoBom -Path $sumsPath -Text (($lines -join "`n") + "`n")
    $files = @(Get-ChildItem -LiteralPath $stage -Recurse -File | Sort-Object FullName)

    if (Test-Path -LiteralPath $zipPath) { Remove-Item -LiteralPath $zipPath -Force }
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    [System.IO.Compression.ZipFile]::CreateFromDirectory($stage, $zipPath, [System.IO.Compression.CompressionLevel]::Optimal, $false)

    # 自检：压缩包可读、关键条目齐全、中文文件名未乱码。
    $zip = [System.IO.Compression.ZipFile]::OpenRead($zipPath)
    try {
        $entryNames = @($zip.Entries | ForEach-Object { $_.FullName.Replace('\', '/') })
        $required = @('Nexere.exe', 'nexere-cli.exe', 'nexere-web.exe', 'README.md', 'CHANGELOG.md', 'LICENSE', '使用说明.txt', 'SHA256SUMS.txt', 'docs/FEATURES.md', 'docs/USER-GUIDE.md', "docs/EVIDENCE-$ver.md", 'docs/screenshots/terminal.png')
        $missing = @($required | Where-Object { $entryNames -notcontains $_ })
        if ($missing.Count -gt 0) { throw ("便携包自检失败，缺少条目：" + ($missing -join ', ')) }
        $before = @(Get-ChildItem -LiteralPath $stage -Recurse -File).Count
        if ($zip.Entries.Count -lt $before) { throw "便携包自检失败：zip 条目数 $($zip.Entries.Count) 少于暂存文件数 $before。" }
    } finally { $zip.Dispose() }

    $zipHash = Get-FileSha256 -Path $zipPath
    Write-Utf8NoBom -Path $sidecarPath -Text ("$zipHash  $zipName`n")
    $sizeMb = [math]::Round((Get-Item -LiteralPath $zipPath).Length / 1MB, 2)

    Write-Host ''
    Write-Host "便携包已生成：$zipPath"
    Write-Host ("  大小：{0} MB；文件数：{1}（含 SHA256SUMS.txt）" -f $sizeMb, $files.Count)
    Write-Host "  SHA-256：$zipHash"
    Write-Host "  校验文件：$sidecarPath"
    Write-Host "  内容：Nexere.exe、nexere-cli.exe、nexere-web.exe、README.md、使用说明.txt、LICENSE、CHANGELOG.md、docs/FEATURES.md、docs/USER-GUIDE.md、docs/EVIDENCE-$ver.md、docs/screenshots/、SHA256SUMS.txt"
} finally {
    if (-not $KeepStage) {
        if (Test-Path -LiteralPath $stage) { Remove-Item -LiteralPath $stage -Recurse -Force -ErrorAction SilentlyContinue }
    } else {
        Write-Host "暂存目录已保留：$stage"
    }
}
