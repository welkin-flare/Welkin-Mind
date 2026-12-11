param(
    [string]$Image = $(if ($env:WELKIN_SANDBOX_IMAGE) { $env:WELKIN_SANDBOX_IMAGE } else { "welkin-sandbox:py311-v2" }),
    [string]$PipIndexUrl = $env:WELKIN_PIP_INDEX_URL
)

$ErrorActionPreference = "Stop"
$dockerBin = if ($env:WELKIN_DOCKER_BIN) {
    $env:WELKIN_DOCKER_BIN
} elseif (Test-Path "C:\Program Files\Docker\Docker\resources\bin\docker.exe") {
    "C:\Program Files\Docker\Docker\resources\bin\docker.exe"
} else {
    "docker"
}

Write-Host "[1/3] 检查 Docker 守护进程..."
& $dockerBin info | Out-Null
if ($LASTEXITCODE -ne 0) {
    Write-Error "Docker 守护进程未启动。请先启动 Docker Desktop / Docker Engine 后再运行本脚本。"
    exit 1
}

Write-Host "[2/3] 构建 Welkin-Mind 沙盒镜像: $Image ..."
$buildArgs = @("build", "-t", $Image, "-f", "docker/Dockerfile.sandbox")
if ($PipIndexUrl) {
    $buildArgs += @("--build-arg", "PIP_INDEX_URL=$PipIndexUrl")
}
$buildArgs += "docker"
& $dockerBin @buildArgs
if ($LASTEXITCODE -ne 0) {
    Write-Error "沙盒镜像构建失败。"
    exit 1
}

Write-Host "[3/3] 校验沙盒容器隔离运行..."
& $dockerBin run --rm --network none $Image python -c "import json, matplotlib, numpy, pdfplumber, fitz, PIL; print('Welkin Sandbox Ready')"
if ($LASTEXITCODE -ne 0) {
    Write-Error "沙盒镜像自检失败。"
    exit 1
}

Write-Host "Docker 沙盒环境已就绪，现在可以启动 Welkin-Mind！"
