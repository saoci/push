#!/usr/bin/env bash
set -euo pipefail
image=${1:?missing image}
size=$(docker image inspect --format '{{.Size}}' "$image")
echo "Docker image size: $size bytes" | tee -a "$GITHUB_STEP_SUMMARY"
(( size <= 50000000 ))

work=$(mktemp -d)
data="$work/data"
container=""
cookie=$(mktemp)
cleanup() {
  if [[ -n "$container" ]]; then docker rm -f "$container" >/dev/null; fi
  sudo rm -rf -- "$work"
  rm -f "$cookie"
}
trap cleanup EXIT
check_permissions() {
  local pid
  pid=$(docker inspect -f '{{.State.Pid}}' "$container")
  sudo awk '/^(Uid|Gid):/ {for (i=2; i<=5; i++) if ($i!=65532) exit 1; n++} END {if(n!=2) exit 1}' "/proc/$pid/status"
  [[ $(sudo stat -c '%u:%g:%a' "$data") == 65532:65532:700 ]]
  [[ $(sudo stat -c '%u:%g:%a' "$data/admin.token") == 65532:65532:600 ]]
}
url=http://127.0.0.1:8976
ready() {
  local status
  for _ in {1..30}; do
    if status=$(curl -fs "$url/healthz") && [[ "$status" == ok ]]; then return; fi
    sleep 1
  done
  docker logs "$container" 2>&1 | sed '/ADMIN_TOKEN=/d'
  exit 1
}
container=$(docker run -d -p 127.0.0.1:8976:3000 --read-only -v "$data:/data" \
  --network "${POSTGRES_NETWORK:?}" -e "DATABASE_URL=${TEST_DATABASE_URL:?}" \
  "$image")
ready
check_permissions
admin_token=$(sudo cat "$data/admin.token")
[[ "$admin_token" =~ ^[a-f0-9]{64}$ ]]
logs=$(docker logs "$container" 2>&1)
[[ "$logs" != *"$admin_token"* ]]
admin() {
  curl --fail-with-body -sS -b "$cookie" -H 'X-Gateway-Client: web' \
    -H 'Content-Type: application/json' "$@"
}
curl -fsS -c "$cookie" -X POST -H "Authorization: Bearer $admin_token" "$url/api/session" \
  | jq -e --arg version "${TAG#v}" '.version == $version'
admin "$url/api/push-token" | jq -e '.enabled==false'
push_token="push_$(openssl rand -hex 32)"
admin -X PUT -d "$(jq -nc --arg token "$push_token" '{token:$token}')" "$url/api/push-token"
bytes=$(docker export "$container" | wc -c)
echo "Uncompressed filesystem archive: $bytes bytes" | tee -a "$GITHUB_STEP_SUMMARY"
(( bytes <= 50000000 ))
index=$(curl -fsS "$url/")
[[ "$index" == *'id="root"'* ]]
[[ "$index" == *'href="/gateway.svg"'* ]]
[[ $(curl -fsS -o /dev/null -w '%{content_type}' "$url/gateway.svg") == image/svg+xml* ]]
check_assets() {
  local pattern=$1 expected=$2 assets asset actual
  assets=$(grep -oE "$pattern" <<< "$index" | cut -d '"' -f2) || {
    echo "No $expected assets found in index.html" >&2
    return 1
  }
  while IFS= read -r asset; do
    echo "Checking $asset"
    actual=$(curl -fsS -o /dev/null -w '%{content_type}' "$url$asset")
    if [[ ${actual%%;*} != "$expected" ]]; then
      echo "Expected $expected for $asset, got $actual" >&2
      return 1
    fi
  done <<< "$assets"
}
check_assets 'src="/assets/[^"]+\.js"' text/javascript
check_assets 'href="/assets/[^"]+\.css"' text/css
[[ $(curl -s -o /dev/null -w '%{http_code}' -d 'content=no' "$url/push") == 401 ]]
curl -fsS -H "Authorization: Bearer $push_token" -d 'content=smoke' "$url/push" \
  | jq -e '.success and .results[0].kind=="inbox"'
# Simulate a restored directory owned by root, with no access for the service.
docker stop "$container"
sudo chown 0:0 "$data" "$data/admin.token"
sudo chmod 700 "$data"
sudo chmod 600 "$data/admin.token"
docker start "$container"
ready
check_permissions
[[ $(sudo cat "$data/admin.token") == "$admin_token" ]]
logs=$(docker logs "$container" 2>&1)
[[ "$logs" != *"$admin_token"* ]]
curl -fsS -c "$cookie" -X POST -H "Authorization: Bearer $admin_token" "$url/api/session" >/dev/null
curl -fsS -b "$cookie" -H 'X-Gateway-Client: web' "$url/api/messages" \
  | jq -e '.total==1 and .items[0].content=="smoke"'

# Exercise persistent jobs and the channel-bound API without leaving loopback.
curl -fsS -H "Authorization: Bearer $push_token" "$url/push?content=restart" | jq -e '.success'
admin -X DELETE "$url/api/push-token"
[[ $(curl -s -o /dev/null -w '%{http_code}' -H "Authorization: Bearer $push_token" "$url/push?content=no") == 401 ]]
group=$(admin -d '{"kind":"group","name":"smoke","enabled":true,"members":[{"id":1}]}' \
  "$url/api/channels" | jq -er '.id')
token=$(admin -X POST "$url/api/channels/$group/token" | jq -er '.token')
uuid=$(curl -fsS -H "Authorization: Bearer $token" -d 'content=queued&async=true' "$url/push" \
  | jq -er 'select(.success and .results[0].status=="queued") | .uuid')
status_url="$url/api/message/status/$uuid"
for _ in {1..20}; do
  state=$(curl -fsS -H "Authorization: Bearer $token" "$status_url" | jq -er '.status')
  if [[ "$state" == 2 ]]; then break; fi
  sleep 1
done
[[ "$state" == 2 ]]
admin -X DELETE "$url/api/channels/$group/token"
[[ $(curl -s -o /dev/null -w '%{http_code}' -H "Authorization: Bearer $token" "$status_url") == 401 ]]
key=$(admin --data-binary @- "$url/api/webhooks" <<'JSON' | jq -er '.key'
{"name":"demo","enabled":true,"channel_id":1,"fields":{"v":"data.tag"},"template":{"content":"release $v"}}
JSON
)
curl -fsS -H 'Content-Type: application/json' -d '{"data":{"tag":"test"}}' "$url/webhook/$key" \
  | jq -e '.success'
admin "$url/api/messages" | jq -e '.total==4 and .items[0].content=="release test"'
