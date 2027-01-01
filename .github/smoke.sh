#!/usr/bin/env bash
set -euo pipefail
image=${1:?missing image}
size=$(docker image inspect --format '{{.Size}}' "$image")
echo "Docker image size: $size bytes" | tee -a "$GITHUB_STEP_SUMMARY"
(( size <= 50000000 ))

volume=$(docker volume create)
container=""
cookie=$(mktemp)
cleanup() {
  if [[ -n "$container" ]]; then docker rm -f "$container" >/dev/null; fi
  docker volume rm "$volume" >/dev/null
  rm -f "$cookie"
}
trap cleanup EXIT
export ADMIN_TOKEN="$(openssl rand -hex 24)"
export PUSH_TOKEN="$(openssl rand -hex 24)"
url=http://127.0.0.1:18376
ready() {
  for _ in {1..30}; do
    if curl -fs "$url/healthz" | grep -qx ok; then return; fi
    sleep 1
  done
  docker logs "$container"
  exit 1
}
container=$(docker run -d --network host --read-only -v "$volume:/data" \
  -e ADMIN_TOKEN -e PUSH_TOKEN -e PORT=18376 "$image")
ready
bytes=$(docker export "$container" | wc -c)
echo "Uncompressed filesystem archive: $bytes bytes" | tee -a "$GITHUB_STEP_SUMMARY"
(( bytes <= 50000000 ))
curl -fsS "$url/" | grep -q 'id="root"'
[[ $(curl -s -o /dev/null -w '%{http_code}' -d 'content=no' "$url/push") == 401 ]]
curl -fsS -H "Authorization: Bearer $PUSH_TOKEN" -d 'content=smoke' "$url/push" \
  | jq -e '.success and .results[0].kind=="inbox"'
docker restart "$container"
ready
curl -fsS -c "$cookie" -X POST -H "Authorization: Bearer $ADMIN_TOKEN" "$url/api/session" >/dev/null
curl -fsS -b "$cookie" -H 'X-Push-Client: web' "$url/api/messages" \
  | jq -e '.total==1 and .items[0].content=="smoke"'
