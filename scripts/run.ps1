#requires -Version 7
<#
.SYNOPSIS
  启动 BiliStage：桌面客户端（CPUI 原生壳 + 3D 舞台）或 --web 纯本地服务模式。

.DESCRIPTION
  默认优先使用 dist\BiliStage\bili-stage.exe（已打包版本），否则回退到 target 下的构建产物；
  加 -Build 可先执行对应配置的 cargo 构建。
  临时目录与数据目录全部落在项目内（.runtime\ 或发布版 exe 同级的 data\）。

.EXAMPLE
  pwsh -File scripts\run.ps1                 # 启动 debug 构建（不存在则先构建）
  pwsh -File scripts\run.ps1 -Release        # 启动 release 打包版本
  pwsh -File scripts\run.ps1 -Web -Port 17860  # 只启动本地服务，浏览器访问 3D 网页版
#>
param(
    [switch]$Release,
    [switch]$Web,
    [int]$Port = 17860,
    [switch]$Build,
    [string]$StartRoute = ''
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$runtime = Join-Path $root '.runtime'
foreach ($d in @($runtime, (Join-Path $runtime 'tmp'))) { New-Item -ItemType Directory -Force -Path $d | Out-Null }
$env:TEMP = Join-Path $runtime 'tmp'
$env:TMP = $env:TEMP
$env:CARGO_TARGET_DIR = Join-Path $root 'target'
$cargoBin = Join-Path $env:USERPROFILE '.cargo\bin'
if (-not (($env:PATH -split ';') | Where-Object { $_ -and (Test-Path (Join-Path $_ 'cargo.exe')) })) {
    $env:PATH = "$cargoBin;$env:PATH"
}

$packaged = Join-Path $root 'dist\BiliStage\bili-stage.exe'
$exe = $null
if ($Release) {
    if (Test-Path $packaged) { $exe = $packaged }
    elseif (Test-Path (Join-Path $root 'target\release\bili-stage.exe')) { $exe = Join-Path $root 'target\release\bili-stage.exe' }
} else {
    if (Test-Path (Join-Path $root 'target\debug\bili-stage.exe')) { $exe = Join-Path $root 'target\debug\bili-stage.exe' }
}

if ($Build -or -not $exe) {
    Push-Location $root
    try {
        if ($Release) { cargo build --release } else { cargo build }
        if ($LASTEXITCODE -ne 0) { throw "cargo build 失败（exit $LASTEXITCODE）" }
    } finally { Pop-Location }
    $exe = if ($Release) { Join-Path $root 'target\release\bili-stage.exe' } else { Join-Path $root 'target\debug\bili-stage.exe' }
}
if (-not (Test-Path $exe)) { throw "找不到可执行文件：$exe" }

if ($StartRoute) { $env:BILISTAGE_START_ROUTE = $StartRoute } else { Remove-Item Env:BILISTAGE_START_ROUTE -ErrorAction SilentlyContinue }

if ($Web) {
    Write-Host "启动本地服务：$exe --web --port $Port" -ForegroundColor Cyan
    Write-Host "3D 网页版：http://127.0.0.1:$Port/?standalone=1" -ForegroundColor Green
    & $exe --web --port $Port
} else {
    Write-Host "启动桌面客户端：$exe" -ForegroundColor Cyan
    Start-Process -FilePath $exe -WorkingDirectory (Split-Path -Parent $exe)
}