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
ADMIN_TOKEN=$(openssl rand -hex 24)
PUSH_TOKEN=$(openssl rand -hex 24)
export ADMIN_TOKEN PUSH_TOKEN
url=http://127.0.0.1:18376
ready() {
  local status
  for _ in {1..30}; do
    if status=$(curl -fs "$url/healthz") && [[ "$status" == ok ]]; then return; fi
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
index=$(curl -fsS "$url/")
[[ "$index" == *'id="root"'* ]]
script=$(sed -n 's/.*src="\(\/assets\/[^"]*\.js\)".*/\1/p' <<< "$index")
style=$(sed -n 's/.*href="\(\/assets\/[^"]*\.css\)".*/\1/p' <<< "$index")
[[ -n "$script" && -n "$style" ]]
[[ $(curl -fsS -o /dev/null -w '%{content_type}' "$url$script") == text/javascript* ]]
[[ $(curl -fsS -o /dev/null -w '%{content_type}' "$url$style") == text/css* ]]
[[ $(curl -s -o /dev/null -w '%{http_code}' -d 'content=no' "$url/push") == 401 ]]
curl -fsS -H "Authorization: Bearer $PUSH_TOKEN" -d 'content=smoke' "$url/push" \
  | jq -e '.success and .results[0].kind=="inbox"'
docker restart "$container"
ready
curl -fsS -c "$cookie" -X POST -H "Authorization: Bearer $ADMIN_TOKEN" "$url/api/session" >/dev/null
curl -fsS -b "$cookie" -H 'X-Push-Client: web' "$url/api/messages" \
  | jq -e '.total==1 and .items[0].content=="smoke"'

# Exercise persistent jobs and the channel-bound API without leaving loopback.
admin() {
  curl --fail-with-body -sS -b "$cookie" -H 'X-Push-Client: web' \
    -H 'Content-Type: application/json' "$@"
}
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
admin "$url/api/messages" | jq -e '.total==3 and .items[0].content=="release test"'
