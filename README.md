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
  <a href="#启动">快速启动</a> · <a href="#推送">发送消息</a> · <a href="docs/api.md">接入指南</a> · <a href="https://github.com/saoci/push/pkgs/container/push">容器镜像</a> · <a href="https://github.com/saoci/push/releases/latest">离线下载</a>
</p>

**轻量 Docker 镜像**，内含 Rust 服务、SQLite 和 React + [Kumo](https://github.com/cloudflare/kumo) 控制台。采用单管理员模式，可以为每个脚本单独分配通道、权限和额度。群发后实时查看每个接收人的投递结果，按需重试明确失败项。

| 场景 | 通道 |
| :--- | :--- |
| 团队协作 | 企业微信与飞书的机器人和自建应用、钉钉、Discord |
| 个人通知 | Telegram、Bark、SMTP 邮件、微信测试号、QQ（OneBot） |
| 系统集成 | Webhook、WebSocket、腾讯云告警 |
| 组织与留存 | 通道群组、本地收件箱 |

## 启动

任选一种方式启动，浏览器访问 `http://服务器IP:8976`。Docker 使用桥接网络，将宿主机的 `8976` 映射到容器的 `3000`。端口冲突时只改映射左侧的端口。

> 默认向所有宿主机网卡发布端口，请仅允许可信网络访问。公网部署建议改用 `127.0.0.1:8976:3000` 并配置 HTTPS 反向代理。

### Docker Compose

下载 [docker-compose.yml](docker-compose.yml) 后在文件所在目录启动。数据保存在同级 `./data` 目录，无需预先创建目录或配置令牌。

```sh
docker compose pull
docker compose up -d
docker compose logs push
```

### Docker Run

Docker 自动选择对应架构的镜像，数据保存在当前目录的 `data/` 下。

```sh
docker run --pull always -d --name push --restart unless-stopped \
  -p 8976:3000 --read-only -v "$PWD/data:/data" \
  ghcr.io/saoci/push:latest
docker logs push
```

### 数据与登录

**从旧版升级时**，请先停服并备份完整的 `data/` 目录。启动时会自动将 SQLite 结构升级到版本 5，保留旧群组顺序、Webhook 密钥和原有固定目标。需要回退时，请同时恢复旧镜像和升级前的完整备份。

「设置 → 配置备份与恢复」可用口令[加密迁移通道、群组、Webhook 与消息模板](docs/backup.md)。导入前可预览名称、冲突及目标不可用的规则。此类规则以停用状态恢复，请核对后手动启用。导入会签发新的 Webhook 地址，保留本机默认通道。配置备份不包含登录凭证、推送令牌或历史消息，无法用于整库回滚。

容器启动时以 root 初始化 `/data` 及已有令牌和 SQLite 文件的权限，再以 `65532:65532` 运行服务。请使用专用目录，确保文件系统允许修改属主和权限。

1. 从首次启动日志复制 `ADMIN_TOKEN`，登录管理控制台（[本机访问](http://127.0.0.1:8976)）。令牌保存在宿主机 `./data/admin.token`，重启或重建容器时复用，不再打印。请限制日志和数据目录的访问。
2. 在「设置 → 全局推送令牌」点击「生成推送令牌」，保存只显示一次的 `PUSH_TOKEN`。可随时重新生成或撤销。为不同脚本接入时，建议使用「应用令牌」独立设置权限、限额和有效期。原有通道令牌继续有效。

迁移旧脚本时，可设置环境变量 `PUSH_ALIASES=ci,root` 额外启用 `/push/ci` 和 `/push/root`。默认兼容路径只有 `/push/admin`，别名不创建用户，也不会绕过推送令牌校验。

反向代理部署时，服务默认忽略转发头。仅当代理确实受信且会清理或追加客户端来源时，才设置 `TRUSTED_PROXIES`。例如专用本机代理可设置 `TRUSTED_PROXIES=127.0.0.1`。Docker 桥接网络中应按服务实际看到的代理 IP 配置。详见[应用令牌、代理与限流](docs/access.md)。环境变量需传给运行服务的进程或容器。

### GitHub 登录（可选）

1. 用管理令牌登录，打开「设置 → GitHub 登录」。请使用日常访问的 HTTPS 地址。本机开发也可使用 HTTP 的 `127.0.0.1`、`localhost` 或 `[::1]`。
2. [创建 GitHub OAuth App](https://github.com/settings/applications/new)。Homepage URL 填控制台地址，例如 `https://push.example.com`。Authorization callback URL 从设置页复制，例如 `https://push.example.com/api/auth/github/callback`。
3. 在 GitHub 生成 Client Secret，把它和 Client ID 填回设置页。点击「前往 GitHub 绑定」，确认授权的账号。返回后核对账号名和数字 ID。

只有这一个账号可通过 GitHub 管理控制台。登录时请使用绑定时的协议、域名和端口。服务端需能访问 `github.com` 和 `api.github.com`。反向代理应转发回调查询参数，并避免记录授权码。应用密钥保存在 SQLite 中，请保护数据目录和备份。Push 不保存 GitHub 访问令牌，也不请求仓库权限。

建议先在隐私窗口试一次 GitHub 登录，再取消勾选「允许密码登录（管理令牌）」。关闭后，现有会话仍有效，新的 `ADMIN_TOKEN` 登录会被拒绝。解除绑定会删除本地应用凭据、结束 GitHub 会话并恢复管理令牌登录。推送令牌不受影响。

**无法登录时**，在服务器上停止 Push，备份完整数据目录。使用有权写入该目录的账号执行以下命令，按实际路径替换 `./data`。重启后可使用 `admin.token` 中的原令牌登录。

```sh
sqlite3 ./data/push.db 'UPDATE github_auth SET token_login=1 WHERE id=1;'
```

## 推送

在终端中把 `PUSH_TOKEN` 设为刚复制的值。试发后打开「消息记录」查看，初始默认通道为本地收件箱。

```sh
curl --fail-with-body http://127.0.0.1:8976/push \
  -H "Authorization: Bearer $PUSH_TOKEN" \
  -d 'title=备份完成&content=数据库备份已通过校验'
```

- **群发**　配置通道后追加 `-d 'channel=运维群,我的手机'`。常用组合可存为群组，同一通道能配置不同接收人，去重后最多 16 个目标。
- **防重复**　打开记录保存，为每次事件增加 `-H "Idempotency-Key: $EVENT_ID"`。网络重试时复用同一凭证、事件 ID 和请求内容，默认 24 小时内返回原批次。
- **异步**　追加 `-d 'async=true'`，用返回的 `uuid` 查询进度。本地收件箱和异步投递都需要保存消息记录。
- **失败处理**　同步群发返回 HTTP 502 时，先检查 `results[].failure_kind`。可用原令牌[重试明确失败项](docs/api.md#重试明确失败项)。结果未知或部分送达时，请先核对接收情况，避免重复推送。

控制台的「消息记录」支持按批次、通道、接收人、日期和失败原因筛选。可以对单条消息撤销分享或重建有期限的链接。在「概览」展开通道统计，查看成功率、失败率、平均耗时和常见失败原因。

[接入指南](docs/api.md) · [Webhook 预设](docs/api.md#webhook) · [消息模板](docs/templates.md) · [通道管理](docs/channels.md) · [长消息与诊断](docs/providers.md)

<details>
<summary><strong>构建与镜像体积</strong></summary>

运行镜像基于 `scratch`，以非 root 用户启动，静态程序内嵌控制台。默认使用 [UPX](https://github.com/upx/upx/releases/tag/v5.3.1) 压缩，受限环境可用 `docker build --build-arg PACK=0 -t ghcr.io/saoci/push:latest .` 关闭。

| Linux | 参考镜像 | 参考离线包 | 关闭压缩 | [v0.1.0 镜像](https://github.com/saoci/push/actions/runs/53110829838) |
| :--- | ---: | ---: | ---: | ---: |
| amd64 | 1.96 MB | 1.96 MB | 5.55 MB | 7.10 MB |
| arm64 | 1.81 MB | 1.81 MB | 4.87 MB | 6.71 MB |

上表为本地历史构建参考，arm64 原生运行，amd64 通过 Rosetta 运行。镜像大小取自 `docker image inspect`，离线包按导出后的文件大小计，1 MB = 1,000,000 字节。

仅在发布 GitHub Release 时自动构建并测试两个架构，上传镜像、离线包及 SHA-256 校验文件。单架构超过 50 MB 时停止发布，正式版同步更新 `latest`。

直接运行源码时默认监听 `127.0.0.1:3000`，首次启动的管理令牌会输出到终端。

```sh
(cd frontend && npm ci && npm test && npm run build)
(cd backend && cargo run --locked)
```

</details>

---

灵感来自 [message-pusher](https://github.com/songquanpeng/message-pusher) · [MIT 许可证](LICENSE)
