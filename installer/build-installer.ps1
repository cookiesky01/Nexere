# 编译 Nexere Windows 安装程序（NSIS：installer\nexere.nsi）。
#
# 用法（在仓库根目录；先确保桌面端已按当前源码构建，通常先跑 build-portable.ps1）：
#   powershell -ExecutionPolicy Bypass -File installer\build-installer.ps1
#
# 产物：
#   dist\Nexere_<version>_x64-setup.exe
#   dist\Nexere_<version>_x64-setup.exe.sha256
#
# 默认行为：严格校验版本号一致（含 nsi 的 PRODUCT_VERSION 与 VIProductVersion）、文档已同步、
# 桌面端 exe 晚于源码（含 ui/dist 与 ui/src），并校验生成的安装包版本资源。
# -SkipFreshnessCheck   跳过"桌面端晚于源码"校验（仅调试用）
# -SkipDocSync          跳过"文档已同步到该版本"校验（仅调试用）
# -Version <x.y.z>      额外断言版本；默认从 Cargo.toml 读取
# -Makensis <path>      指定 makensis.exe（默认依次找 NEXERE_MAKENSIS、PATH、%LOCALAPPDATA%\tauri\NSIS）
# -DistDir <dir>        输出目录；默认 <repo>\dist
[CmdletBinding()]
param(
    [string]$Version = '',
    [string]$Makensis = '',
    [switch]$SkipFreshnessCheck,
    [switch]$SkipDocSync,
    [string]$DistDir = ''
)

. (Join-Path $PSScriptRoot 'common.ps1')

$repo = Get-RepoRoot -ScriptRoot $PSScriptRoot
$dist = Resolve-DistDir -RepoRoot $repo -DistDir $DistDir
$ver = Assert-VersionConsistency -RepoRoot $repo -Version $Version
if (-not $SkipDocSync) { Assert-DocsSync -RepoRoot $repo -Version $ver }
$makensisPath = Resolve-Makensis -Explicit $Makensis

$desktopExe = Join-Path $repo 'apps\desktop\src-tauri\target\release\nexere-desktop.exe'
$uiDist = Join-Path $repo 'ui\dist\index.html'
if (-not (Test-Path -LiteralPath $uiDist)) {
    throw "缺少 UI 构建产物 ui\dist\index.html；无法确认桌面端内嵌的是最新前端。请先执行 `cd ui; npm run build` 或重跑 build-portable.ps1。"
}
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
Assert-ArtifactFresh -Artifact $desktopExe -Label '桌面端可执行文件 apps\desktop\src-tauri\target\release\nexere-desktop.exe' -Source $desktopSource -Skip:([bool]$SkipFreshnessCheck)

$vEsc = [regex]::Escape($ver)
$vi = (Get-Item -LiteralPath $desktopExe).VersionInfo
if (([string]$vi.FileVersion -notmatch "^$vEsc(\.0)?$") -or ([string]$vi.ProductVersion -notmatch "^$vEsc(\.0)?$")) {
    throw ("桌面端可执行文件版本不符：FileVersion='{0}'、ProductVersion='{1}'，期望 {2}。请重新构建桌面端后再编译安装程序。" -f $vi.FileVersion, $vi.ProductVersion, $ver)
}

New-Item -ItemType Directory -Path $dist -Force | Out-Null
$setupName = "Nexere_${ver}_x64-setup.exe"
$setupPath = Join-Path $dist $setupName
$sidecarPath = "$setupPath.sha256"
if (Test-Path -LiteralPath $setupPath) { Remove-Item -LiteralPath $setupPath -Force }

Write-Host "编译安装程序（makensis：$makensisPath）..."
Push-Location -LiteralPath $PSScriptRoot
try {
    $prevEap = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try { & $makensisPath '/V2' 'nexere.nsi'; $code = $LASTEXITCODE } finally { $ErrorActionPreference = $prevEap }
} finally { Pop-Location }
if ($code -ne 0) { throw "makensis 失败（退出码 $code）；请检查 installer\nexere.nsi 与上方输出。" }
if (-not (Test-Path -LiteralPath $setupPath)) { throw "makensis 退出码为 0，但未找到产物：$setupPath（检查 nsi 的 OutFile 与版本号）。" }

# 校验生成的安装包版本资源与文件描述。
$vi = (Get-Item -LiteralPath $setupPath).VersionInfo
$fileVer = [string]$vi.FileVersion
$prodVer = [string]$vi.ProductVersion
if (($fileVer -notmatch "^$vEsc(\.0)?$") -or ($prodVer -notmatch "^$vEsc(\.0)?$")) {
    throw ("安装包版本资源不符：FileVersion='{0}'、ProductVersion='{1}'，期望 {2}。`n请检查 installer\nexere.nsi 的 PRODUCT_VERSION 与 VIProductVersion 是否同步。" -f $fileVer, $prodVer, $ver)
}

$hash = Get-FileSha256 -Path $setupPath
Write-Utf8NoBom -Path $sidecarPath -Text ("$hash  $setupName`n")
$sizeMb = [math]::Round((Get-Item -LiteralPath $setupPath).Length / 1MB, 2)

Write-Host ''
Write-Host "安装包已生成：$setupPath"
Write-Host ("  大小：{0} MB" -f $sizeMb)
Write-Host "  SHA-256：$hash"
Write-Host "  校验文件：$sidecarPath"
Write-Host ("  版本资源：FileVersion={0}，ProductVersion={1}，FileDescription={2}" -f $fileVer, $prodVer, $vi.FileDescription)
