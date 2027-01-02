<h1 align="center">
  <img src="frontend/public/gateway.svg" width="32" height="32" alt=""> Gateway
</h1>

<p align="center">
  <strong>轻量、自托管的消息推送服务</strong><br>
  一次 HTTP 请求，把部署通知、备份报告和监控告警发往多个通道。
</p>

<p align="center">
  <a href="https://github.com/saoci/gateway/releases/latest"><img alt="最新版本" src="https://img.shields.io/github/v/release/saoci/gateway?style=flat-square&amp;label=Release&amp;color=2563eb"></a>
  <a href="https://github.com/saoci/gateway/actions/workflows/docker.yml"><img alt="Docker 构建状态" src="https://img.shields.io/github/actions/workflow/status/saoci/gateway/docker.yml?branch=main&amp;style=flat-square&amp;label=Docker"></a>
  <a href="LICENSE"><img alt="MIT 许可证" src="https://img.shields.io/github/license/saoci/gateway?style=flat-square&amp;label=License&amp;color=64748b"></a>
</p>

<p align="center">
  <a href="#启动">快速启动</a> · <a href="docs/api.md#发送与查询">发送消息</a> · <a href="docs/api.md">接入指南</a> · <a href="https://github.com/saoci/gateway/pkgs/container/gateway">容器镜像</a> · <a href="https://github.com/saoci/gateway/releases/latest">离线下载</a>
</p>

## 功能特点

- **多通道推送**　一次请求即可将消息发往企业微信、飞书、钉钉、Telegram、邮件等多个通道。
- **投递追踪**　支持异步发送，按通道查看投递结果，单独重试失败项。
- **服务监控**　监测网站、TCP 端口和定时任务心跳，发送故障与恢复通知，支持公开状态页。
- **DNS 管理**　集中管理多个服务商的解析记录，接收解析变更和域名到期提醒。

## 启动

部署时使用 `ghcr.io/saoci/gateway:latest` 或指定版本标签。`buildcache-*` 标签仅供发布流程复用编译依赖。

准备一个容器可访问的 PostgreSQL 14+ 数据库。Gateway 账号需有权在默认 schema 中创建表、索引、函数和触发器。首次启动会自动建表，每个 schema 只运行一个实例。

在 [docker-compose.yml](docker-compose.yml) 所在目录创建 `.env`，填入实际连接地址。用户名和密码中的特殊字符需做 URL 编码。请勿提交或分享 `.env`。

```dotenv
DATABASE_URL=postgresql://gateway:password@db.example.com:5432/gateway?sslmode=require
```

在该目录启动 Gateway，仅向可信网络开放端口 `8976`。

```sh
docker compose pull
docker compose up -d
```

## 首次登录

运行 `sudo cat ./data/admin.token` 获取管理令牌，打开[控制台](http://127.0.0.1:8976)登录。远程访问时将 `127.0.0.1` 换成服务器 IP。

在「设置」中生成 `PUSH_TOKEN`，再到「API 接入」复制[发送示例](docs/api.md#发送与查询)。管理令牌仅用于登录。

## 备份与升级

升级前先停服，备份 PostgreSQL 数据库和 `./data/` 目录。启用 DNS 管理后，务必保留 `./data/dns.key`。[配置导出](docs/backup.md)不包含消息历史、监控和 DNS 数据。

## 使用指南

[通道管理](docs/channels.md) · [应用令牌](docs/access.md) · [消息模板](docs/templates.md) · [服务监控与状态页](docs/api.md#服务监控) · [DNS 管理](docs/dns.md)
