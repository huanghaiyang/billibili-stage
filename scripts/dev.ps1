#requires -Version 7
<#
.SYNOPSIS
  开发模式：启动 Rust 本地服务（--web）+ Vite 开发服务器（HMR），用浏览器打开 3D 网页版。

.DESCRIPTION
  1. 以 debug 配置编译 Rust（cargo build）；
  2. 后台启动 `bili-stage.exe --web --port <Port>`（数据目录为 .runtime\data）；
  3. 等待 /api/health 就绪后运行 Vite dev server（127.0.0.1:5173，代理 /api 与 /ws 到 Rust 服务）；
  4. 关闭 Vite（Ctrl+C）后自动结束后台 Rust 服务。

.EXAMPLE
  pwsh -File scripts\dev.ps1
  pwsh -File scripts\dev.ps1 -Port 17860 -NoBrowser
#>
param(
    [int]$Port = 17860,
    [switch]$NoBrowser
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$runtime = Join-Path $root '.runtime'
foreach ($d in @($runtime, (Join-Path $runtime 'tmp'), (Join-Path $runtime 'npm-cache'))) {
    New-Item -ItemType Directory -Force -Path $d | Out-Null
}
$env:TEMP = Join-Path $runtime 'tmp'
$env:TMP = $env:TEMP
$env:npm_config_cache = Join-Path $runtime 'npm-cache'
$env:CARGO_TARGET_DIR = Join-Path $root 'target'
$cargoBin = Join-Path $env:USERPROFILE '.cargo\bin'
if (-not (($env:PATH -split ';') | Where-Object { $_ -and (Test-Path (Join-Path $_ 'cargo.exe')) })) {
    $env:PATH = "$cargoBin;$env:PATH"
}

Push-Location $root
$backend = $null
try {
    Write-Host '编译 debug 后端…' -ForegroundColor Cyan
    cargo build
    if ($LASTEXITCODE -ne 0) { throw "cargo build 失败（exit $LASTEXITCODE）" }

    $exe = Join-Path $root 'target\debug\bili-stage.exe'
    $outLog = Join-Path $runtime 'logs\dev-web.out.log'
    $errLog = Join-Path $runtime 'logs\dev-web.err.log'
    $backend = Start-Process -FilePath $exe -ArgumentList @('--web', '--port', "$Port") -PassThru -WindowStyle Hidden `
        -RedirectStandardOutput $outLog -RedirectStandardError $errLog

    $ready = $false
    for ($i = 0; $i -lt 60; $i++) {
        Start-Sleep -Milliseconds 500
        try {
            $h = Invoke-RestMethod "http://127.0.0.1:$Port/api/health" -TimeoutSec 2
            if ($h.ok) { $ready = $true; break }
        } catch { }
        if ($backend.HasExited) { break }
    }
    if (-not $ready) {
        Write-Host "Rust 服务未能就绪，请查看 $errLog" -ForegroundColor Red
        if (Test-Path $errLog) { Get-Content $errLog -Tail 20 }
        return
    }
    Write-Host "Rust 服务已就绪：http://127.0.0.1:$Port （健康检查正常）" -ForegroundColor Green

    $env:BILISTAGE_BACKEND = "http://127.0.0.1:$Port"
    if (-not $NoBrowser) {
        Start-Process "http://127.0.0.1:5173/?standalone=1"
    }
    Write-Host '启动 Vite dev server：http://127.0.0.1:5173/?standalone=1 （Ctrl+C 结束）' -ForegroundColor Cyan
    Push-Location (Join-Path $root 'web')
    try {
        npm run dev
    } finally {
        Pop-Location
    }
} finally {
    if ($backend -and -not $backend.HasExited) {
        Stop-Process -Id $backend.Id -Force -ErrorAction SilentlyContinue
        Write-Host '已关闭后台 Rust 服务。' -ForegroundColor DarkGray
    }
    Pop-Location
}