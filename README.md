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

## 启动

准备一个容器可以访问的 PostgreSQL 14 或更高版本数据库。建议使用独立的空库，让 Gateway 账号有权在默认 schema 中创建表、索引、函数和触发器。Gateway 首次启动时自动建表。同一 schema 只运行一个 Gateway 实例，更新时请先停止旧实例。正常停服可立即重启，异常退出后可能需要等待 30 秒。

在项目根目录（与 [docker-compose.yml](docker-compose.yml) 同级）创建 `.env`，只需一行，把示例换成实际的连接地址。

```dotenv
DATABASE_URL=postgresql://gateway:password@db.example.com:5432/gateway?sslmode=require
```

用户名或密码中的特殊字符需要按 URL 编码。容器内的 `127.0.0.1` 指向容器自身。请勿提交或分享 `.env`。以下两种启动方式任选一种，默认端口为 `8976`，请仅允许可信网络访问。

### Docker Compose

Compose 自动读取同目录的 `.env`，只启动 Gateway。使用支持 PostgreSQL 的已发布镜像时执行以下命令。

```sh
docker compose pull
docker compose up -d
docker compose logs gateway
```

从当前源码构建并使用本地镜像时，改用以下命令。

```sh
docker build -t ghcr.io/saoci/gateway:latest .
docker compose up -d --pull never
```

官方镜像的控制台版本号和启动日志跟随 GitHub Release 标签。本地构建默认使用 `backend/Cargo.toml` 中的版本号，也可以在 `docker build` 时加上 `--build-arg GATEWAY_RELEASE_TAG=v0.5.0` 指定版本。

### Docker Run

```sh
docker run --pull always -d --name gateway --restart unless-stopped \
  --env-file .env -p 8976:3000 --read-only -v "$PWD/data:/data" \
  ghcr.io/saoci/gateway:latest
docker logs gateway
```

## 首次登录

从首次启动日志中复制 `ADMIN_TOKEN`，打开 [http://127.0.0.1:8976](http://127.0.0.1:8976) 登录。远程访问时，将 `127.0.0.1` 换成服务器 IP。

通道、消息、队列、监控、状态页及其他业务数据都保存在 PostgreSQL 中。管理令牌单独保存在宿主机的 `./data/admin.token`。完整备份需同时保留 PostgreSQL 数据库和管理令牌。

## 服务监控

登录后进入「服务监控 → 添加监控」，选择 HTTP / HTTPS、TCP 端口或心跳任务。故障与恢复通知可以跟随默认通道，也可以指定通道或群组。检测与 Gateway 运行在同一进程，结果和统计存入 PostgreSQL。使用管理接口的脚本需在编辑监控和删除状态页时带上[读取时的版本](docs/api.md#状态页管理接口)。

网站监控可以检查关键词或 JSON 字段，HTTPS 还可按证书到期日提前提醒。计划停机时，在「维护与静默」里指定一次维护时段，期间暂停检测并在公开页显示「维护中」。如果只想暂时停发告警，可在详情页的「更多操作」里静默 1 小时或 24 小时，检测和故障记录照常保留。通知标题和正文可以在保存前预览。

每个监控默认仅管理员可见。开启「在默认状态页公开」并填写别名后，可以从登录页进入[免登录状态页](http://127.0.0.1:8976/status)。

在「服务监控 → 管理状态页」可以为不同业务新建独立页面，例如 `/status/web`。每页单独选服务、填写公开名称、分组和调整顺序，可以自定义标题与 Logo，也可以设置多条定时维护公告。新页面默认保存为草稿。发布后任何知道地址的人都可以访问，其他页面的选择不受影响。要彻底撤下某个服务，请检查监控详情中列出的所有状态页。

如果通过反向代理只公开状态页，请精确放行需要的 `/status` 和 `/api/status`，或每个子页对应的 `/status/{slug}` 与 `/api/status/{slug}`，另需放行 `/api/site`、`/assets/` 下的静态文件和 `/gateway.svg` 的读取。保留管理接口 `/api/status-pages` 的访问限制。不要在代理缓存中保留已下线的页面数据。

默认禁止探测回环和内网地址。确需检测内网服务时，给 Gateway 进程设置 `ALLOW_LOCAL_MONITORS=1`，与 `ALLOW_LOCAL_WEBHOOKS` 相互独立。容器内的 `127.0.0.1` 指向容器自身。监控数据随 PostgreSQL 数据库备份，控制台的配置导出不包含监控。详见[监控接口、心跳示例与留存规则](docs/api.md#服务监控)。

## 本地开发与测试

后端优先读取进程环境中的 `DATABASE_URL`，也会从当前目录或父目录的 `.env` 查找该项。可直接在 `backend/` 下运行 `cargo run --locked`。

后端测试优先使用环境变量 `TEST_DATABASE_URL`，未设置时使用 `DATABASE_URL`。请使用独立的测试库，账号需有创建 schema 的权限。每个数据库测试使用随机命名的临时 schema，结束时自动清理。建议在本机 PostgreSQL 上运行完整测试，避免网络延迟影响带超时的用例。
