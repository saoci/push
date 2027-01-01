# Push

单管理员自托管消息推送服务。Rust + SQLite，内嵌 React 与 [Kumo](https://github.com/cloudflare/kumo) 控制台。支持多通道群发、查询投递结果和重发。

支持本地收件箱、Webhook、企业微信、飞书、钉钉、Telegram、Discord 和 Bark。机器人使用文本消息。

## 启动

Linux Docker 使用主机网络，服务只监听 `127.0.0.1:3000`。首次运行前生成并妥善保存两个独立令牌。

```sh
export ADMIN_TOKEN="$(openssl rand -hex 24)"
export PUSH_TOKEN="$(openssl rand -hex 24)"
docker run -d --name push --restart unless-stopped --network host \
  -e ADMIN_TOKEN -e PUSH_TOKEN -v push-data:/data ghcr.io/saoci/push:latest
```

打开 [控制台](http://127.0.0.1:3000)，用 `ADMIN_TOKEN` 登录。通道密钥和消息原文保存在数据卷中，请限制访问。自定义 Webhook 默认仅允许公网地址。

## 推送

```sh
curl --fail-with-body http://127.0.0.1:3000/push \
  -H "Authorization: Bearer $PUSH_TOKEN" \
  -d 'title=部署完成&content=服务运行正常'
```

默认写入本地收件箱。群发可追加 `-d 'channel=运维,备份'`。也支持 JSON 和 GET，详见控制台「API 接入」。

## 构建

`docker build -t push .`。本地开发先在 `frontend/` 执行 `npm ci && npm run build`，再在 `backend/` 执行 `cargo run --locked`。

发布 [Release](https://github.com/saoci/push/releases) 时自动构建 Linux amd64 / arm64 镜像，单架构超过 50 MB 则停止发布。正式版同步更新 `latest`。

灵感来自 [message-pusher](https://github.com/songquanpeng/message-pusher) · [MIT](LICENSE)
