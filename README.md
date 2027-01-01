<h1 align="center">
  <img src="https://api.iconify.design/ph/paper-plane-tilt-fill.svg?color=%23f76b00" width="32" height="32" alt=""> Push
</h1>

<p align="center">
  <strong>轻量、自托管的消息推送服务</strong><br>
  一次 HTTP 请求，把部署通知、备份报告和监控告警发往多个通道。
</p>

<p align="center">
  <a href="https://github.com/saoci/push/releases/latest"><img alt="最新版本" src="https://img.shields.io/github/v/release/saoci/push?style=flat-square&amp;label=Release&amp;color=2563eb"></a>
  <a href="https://github.com/saoci/push/actions/workflows/docker.yml"><img alt="Docker 构建状态" src="https://img.shields.io/github/actions/workflow/status/saoci/push/docker.yml?branch=main&amp;style=flat-square&amp;label=Docker"></a>
  <a href="LICENSE"><img alt="MIT 许可证" src="https://img.shields.io/github/license/saoci/push?style=flat-square&amp;label=License&amp;color=64748b"></a>
</p>

<p align="center">
  <a href="#启动">快速启动</a> · <a href="#推送">发送消息</a> · <a href="docs/api.md">接入指南</a> · <a href="https://github.com/saoci/push/pkgs/container/push">容器镜像</a> · <a href="https://github.com/saoci/push/releases/latest">离线下载</a>
</p>

**约 2 MB 的 Docker 镜像**，内含 Rust 服务、SQLite 和 React + [Kumo](https://github.com/cloudflare/kumo) 控制台。采用单管理员模式，可为脚本分配独立的通道令牌。群发后实时查看每个目标的投递结果，失败项可单独重发。

| 场景 | 通道 |
| :--- | :--- |
| 团队协作 | 企业微信与飞书的机器人和自建应用、钉钉、Discord |
| 个人通知 | Telegram、Bark、SMTP 邮件、微信测试号、QQ（OneBot） |
| 系统集成 | Webhook、WebSocket、腾讯云告警 |
| 组织与留存 | 通道群组、本地收件箱 |

## 启动

在源码根目录构建当前版本。Linux Docker 使用主机网络，服务仅监听 `127.0.0.1:3000`。

```sh
docker build -t push:local .
export ADMIN_TOKEN="$(openssl rand -hex 24)"
export PUSH_TOKEN="$(openssl rand -hex 24)"

docker run -d --name push --restart unless-stopped \
  --network host --read-only -v push-data:/data \
  -e ADMIN_TOKEN -e PUSH_TOKEN push:local
```

请分别保存两个令牌。用 `ADMIN_TOKEN` 登录[管理控制台](http://127.0.0.1:3000)，脚本只需 `PUSH_TOKEN`。数据卷含通道密钥和消息原文，升级前请停服备份。

> 使用已发布版本时，跳过构建并将 `push:local` 换成 `ghcr.io/saoci/push:latest`。可用功能以 [Release](https://github.com/saoci/push/releases/latest) 为准。

## 推送

在同一终端试发一条消息，打开「消息记录」即可查看。初始默认通道为本地收件箱。

```sh
curl --fail-with-body http://127.0.0.1:3000/push \
  -H "Authorization: Bearer $PUSH_TOKEN" \
  -d 'title=备份完成&content=数据库备份已通过校验'
```

- **群发**　配置通道后追加 `-d 'channel=运维群,我的手机'`。常用组合可存为群组，展开后最多 16 个通道。
- **异步**　追加 `-d 'async=true'`，用返回的 `uuid` 查询进度。同步群发返回 HTTP 502 时，检查 `results` 并只重试失败项。

[接入指南](docs/api.md) · [Webhook 模板](docs/api.md#webhook) · [通道与接收人](docs/api.md#通道与接收人)

<details>
<summary><strong>构建与镜像体积</strong></summary>

运行镜像基于 `scratch`，以非 root 用户启动，静态程序内嵌控制台。默认使用 [UPX](https://github.com/upx/upx/releases/tag/v5.3.1) 压缩，受限环境可用 `docker build --build-arg PACK=0 -t push:local .` 关闭。

| Linux | 当前源码镜像 | 当前离线包 | 关闭压缩 | [v0.1.0 镜像](https://github.com/saoci/push/actions/runs/53110829838) |
| :--- | ---: | ---: | ---: | ---: |
| amd64 | 1.96 MB | 1.96 MB | 5.55 MB | 7.10 MB |
| arm64 | 1.81 MB | 1.81 MB | 4.87 MB | 6.71 MB |

当前源码在本地用完整 Dockerfile 构建，arm64 原生运行，amd64 通过 Rosetta 运行。镜像大小取自 `docker image inspect`，离线包按导出后的文件大小计，1 MB = 1,000,000 字节。

发布 Release 时自动测试两个架构，上传镜像、离线包及 SHA-256 校验文件。单架构超过 50 MB 时停止发布，正式版同步更新 `latest`。

使用源码启动时，先设置上面的令牌，再运行以下命令。

```sh
(cd frontend && npm ci && npm run build)
(cd backend && cargo run --locked)
```

</details>

---

灵感来自 [message-pusher](https://github.com/songquanpeng/message-pusher) · [MIT 许可证](LICENSE)
