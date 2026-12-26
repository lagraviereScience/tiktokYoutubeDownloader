#!/usr/bin/env bash
set -euo pipefail

# Build local TYDL Docker image and deploy/update Portainer stack
# "media_youtube_tiktok_download" without ever printing the API token.

REPO_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
STACK_NAME="media_youtube_tiktok_download"
DATA_DIR="/home/mrjay/Desktop/apps/tiktokYoutubeDownloader"
PORTAINER_URL="${PORTAINER_URL:-http://localhost:9999}"
TOKEN_FILE="${PORTAINER_TOKEN_FILE:-/home/mrjay/.config/portainer.token}"
SHORT_SHA="$(git -C "$REPO_ROOT" rev-parse --short HEAD)"
IMAGE_TAG="tydl:${SHORT_SHA}"

if [[ ! -f "$TOKEN_FILE" ]]; then
  echo "ERROR: Portainer token file not found at $TOKEN_FILE" >&2
  exit 1
fi

mkdir -p "$DATA_DIR"
chown 1000:1000 "$DATA_DIR" 2>/dev/null || true

if ! docker network inspect tydl_ingress >/dev/null 2>&1; then
  echo "[deploy] Creating Docker network tydl_ingress..."
  docker network create tydl_ingress >/dev/null
fi

echo "[deploy] Building ${IMAGE_TAG} (and tydl:latest) with BuildKit parallelism..."
DOCKER_BUILDKIT=1 docker build -t "$IMAGE_TAG" -t "tydl:latest" "$REPO_ROOT"

echo "[deploy] Deploying stack '${STACK_NAME}' to Portainer..."
python3 - "$PORTAINER_URL" "$TOKEN_FILE" "$STACK_NAME" "$REPO_ROOT/compose.yaml" "$IMAGE_TAG" <<'PY'
import json, sys, urllib.request, urllib.error

url, token_file, stack_name, compose_path, image_tag = sys.argv[1:6]
with open(token_file, "r", encoding="utf-8") as f:
    token = f.read().strip()
with open(compose_path, "r", encoding="utf-8") as f:
    compose_content = f.read().replace("image: tydl:latest", f"image: {image_tag}")

def req(method, path, payload=None):
    data = json.dumps(payload).encode("utf-8") if payload is not None else None
    headers = {"X-API-Key": token}
    if data is not None:
        headers["Content-Type"] = "application/json"
    r = urllib.request.Request(f"{url}/api{path}", data=data, headers=headers, method=method)
    with urllib.request.urlopen(r, timeout=60) as resp:
        raw = resp.read().decode("utf-8")
        return json.loads(raw) if raw else {}

endpoints = req("GET", "/endpoints")
endpoint_id = endpoints[0]["Id"]
stacks = req("GET", "/stacks")
existing = next((s for s in stacks if s.get("Name") == stack_name), None)

if existing:
    sid = existing["Id"]
    req("PUT", f"/stacks/{sid}?endpointId={endpoint_id}", {
        "stackFileContent": compose_content,
        "env": [],
        "prune": True,
        "pullImage": False,
    })
    print(f"[deploy] Updated existing stack '{stack_name}' (id={sid}) with image {image_tag}.")
else:
    created = req("POST", f"/stacks/create/standalone/string?endpointId={endpoint_id}", {
        "name": stack_name,
        "stackFileContent": compose_content,
        "env": [],
        "fromAppTemplate": False,
    })
    print(f"[deploy] Created stack '{stack_name}' (id={created.get('Id')}) with image {image_tag}.")
PY
