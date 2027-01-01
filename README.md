<h1 align="center">
  <img src="frontend/public/push.svg" width="32" height="32" alt=""> Push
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
  <a href="#启动">快速启动</a> · <a href="docs/api.md#发送与查询">发送消息</a> · <a href="docs/api.md">接入指南</a> · <a href="https://github.com/saoci/push/pkgs/container/push">容器镜像</a> · <a href="https://github.com/saoci/push/releases/latest">离线下载</a>
</p>

## 启动

以下两种方式任选一种。默认端口为 `8976`，请仅允许可信网络访问。

### Docker Compose

下载 [docker-compose.yml](docker-compose.yml)，在文件所在目录执行：

```sh
docker compose pull
docker compose up -d
docker compose logs push
```

### Docker Run

```sh
docker run --pull always -d --name push --restart unless-stopped \
  -p 8976:3000 --read-only -v "$PWD/data:/data" \
  ghcr.io/saoci/push:latest
docker logs push
```

## 首次登录

从首次启动日志中复制 `ADMIN_TOKEN`，打开 [http://127.0.0.1:8976](http://127.0.0.1:8976) 登录。远程访问时，将 `127.0.0.1` 换成服务器 IP。

数据保存在宿主机的 `./data/` 目录，管理令牌可在 `./data/admin.token` 中查看。升级前请停服并备份整个目录。
