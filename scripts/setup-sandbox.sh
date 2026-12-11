#!/usr/bin/env bash
set -euo pipefail

IMAGE="${WELKIN_SANDBOX_IMAGE:-welkin-sandbox:py311-v2}"
DOCKER_BIN="${WELKIN_DOCKER_BIN:-docker}"
PIP_INDEX_URL="${WELKIN_PIP_INDEX_URL:-}"

echo "[1/3] 检查 Docker 守护进程..."
if ! "$DOCKER_BIN" info >/dev/null 2>&1; then
  echo "错误：Docker 守护进程未启动。请先启动 Docker Engine / Docker Desktop 后再运行本脚本。" >&2
  exit 1
fi

echo "[2/3] 构建 Welkin-Mind 沙盒镜像: $IMAGE ..."
if [ -n "$PIP_INDEX_URL" ]; then
  "$DOCKER_BIN" build --build-arg "PIP_INDEX_URL=$PIP_INDEX_URL" -t "$IMAGE" -f docker/Dockerfile.sandbox docker
else
  "$DOCKER_BIN" build -t "$IMAGE" -f docker/Dockerfile.sandbox docker
fi

echo "[3/3] 校验沙盒容器隔离运行..."
"$DOCKER_BIN" run --rm --network none "$IMAGE" python -c "import json, matplotlib, numpy, pdfplumber, fitz, PIL; print('Welkin Sandbox Ready')"
echo "Docker 沙盒环境已就绪，现在可以启动 Welkin-Mind！"
