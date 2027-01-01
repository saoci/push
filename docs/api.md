# 接入指南

[启动 Push](../README.md#启动) 后，在控制台「API 接入」复制当前地址的调用示例。首次启动日志中的 `ADMIN_TOKEN` 只用于登录。在「设置」中生成 `PUSH_TOKEN` 后即可发往任意已启用的通道，建议为每个调用方创建独立的通道令牌。

## 发送与查询

```sh
base=http://127.0.0.1:8976
curl --fail-with-body "$base/push" \
  -H "Authorization: Bearer $PUSH_TOKEN" \
  -H 'Content-Type: application/json' \
  -d '{"title":"部署完成","content":"**全部实例正常**","render_mode":"markdown","async":true}'
```

异步请求返回 HTTP 202，表示已入队。将响应中的 `uuid` 赋给 `UUID`，使用同一令牌查询。

```sh
curl --fail-with-body "$base/api/message/status/$UUID" \
  -H "Authorization: Bearer $PUSH_TOKEN"
```

查询成功时 `success: true` 表示查到了批次。请用 `status` 判断投递进度，`4` 为排队、`1` 为发送中、`2` 为全部成功、`3` 为至少一项未确认成功。`results` 列出当前令牌可见且仍保留的投递记录。

删除部分记录后，`removed` 和 `removed_failed` 分别表示已删除总数和其中的失败数。已删除的失败项仍计入批次状态。全部记录删除后计数也会清除，查询返回 404。升级前已删除的记录无法补计。

`POST /push` 支持 JSON 或 URL 编码的表单，`GET /push` 使用查询参数。两者均从 `Authorization: Bearer …` 读取凭证，正文大小上限 64 KiB。

| 字段 | 规则 |
| :--- | :--- |
| `title` | 可选，最多 200 个字符 |
| `content`、`description` | 正文与摘要合计 1 至 12,000 个字符。只有摘要时，摘要同时填入正文，模板可读取两个字段，消息预览只展示一次 |
| `render_mode` | `raw`（默认）、`markdown`、`code`，具体展示取决于通道 |
| `channel` 或 `channels` | 省略时使用默认通道。`channel` 可传英文逗号分隔的通道名，`channels` 使用 JSON 数组，如 `["邮件","手机"]`。两者只能选一个 |
| `to` | 可选，覆盖默认接收人。多个目标请参阅[通道规则](#通道与接收人) |
| `url` | 可选，使用不含登录凭据的 HTTP(S) 地址 |
| `async` | 默认 `false`。设为 `true` 时需开启记录保存 |

同步发送成功返回 HTTP 200，部分或全部失败返回 502。参数错误检查 400，凭证与权限检查 401、403。429 表示请求过多或队列已满，请稍后再试。默认每个直连 IP 每分钟共享 120 次推送请求，反向代理后的调用共享代理地址的额度。

**通道令牌** 在「推送通道」生成，只显示一次。调用时省略 `channel` 和 `to`，只向该通道或群组的预设接收人发送。轮换或撤销后旧令牌立即失效。

**兼容接口** 支持 `GET /push/admin`、`POST /push/admin` 和 `/{推送令牌}.send`，可用 `short`、`desp`、`openid` 表示摘要、正文和接收人。仅提供 `title` 时将其转为正文。兼容接口的 JSON 请求会忽略未知字段及值为 `null` 的字段，已知字段仍校验类型。`/push` 仍严格校验字段。`/push/admin` 也接受 `token` 参数。URL 可能被日志记录，优先使用请求头。

## 重试明确失败项

同步响应和状态查询均保留 `results[].status` 的 `failed` 值，用 `failure_kind` 进一步区分。非失败项的 `failure_kind` 为 `null`。

| `failure_kind` | 典型情形 | 处理方式 |
| :--- | :--- | :--- |
| `rejected` | 客户端离线、平台明确拒绝、HTTP 429 | 原因排除后可请求重试 |
| `unknown` | 超时、HTTP 5xx、回执无法识别、投递时服务重启 | 先核对平台记录，避免重复投递 |
| `partial` | Telegram 已发送部分分段、企业微信部分接收人无效 | 核对已送达部分，按需补发 |

批次结束后，用原推送令牌发起空请求。服务仅将仍有记录、尚未重试过的 `rejected` 项按原通道、接收人和内容重新入队。重试需要开启记录保存，不能通过请求体改写目标。

```sh
curl --fail-with-body -X POST "$base/api/message/$UUID/retry" \
  -H "Authorization: Bearer $PUSH_TOKEN"
```

成功返回 HTTP 202 和 `{"success":true,"uuid":"新批次 UUID","count":1}`。用新 UUID 查询本次结果。原记录保留原状态，`retry_uuid` 指向新批次。若请求响应丢失，可查询原批次确认是否已入队。并发请求只会为同一条记录创建一次重试。

- 仅适用于升级后通过全局或通道令牌发送并保存的消息。控制台和入站 Webhook 产生的消息不支持此接口。
- 请求体非空、UUID 格式错误或关闭记录保存时返回 400。令牌无效返回 401，查不到可见记录返回 404。
- 批次未结束、没有可重试项、令牌与原请求不符或相关通道、群组已编辑或删除时返回 409。达到推送限额或队列已满时返回 429。
- 服务重启后只继续处理尚未领取的排队任务。升级前的失败记录统一标记为 `unknown`。控制台「消息记录」可按失败类型筛选，核对后可手动编辑再发。

## Webhook

**接收事件**　在「Webhook」新建接口，绑定通道并复制只显示一次的地址。保留默认规则，向该地址发出以下请求。

```sh
curl --fail-with-body "$HOOK_URL" \
  -H 'Content-Type: application/json' \
  -d '{"repository":{"name":"Push"},"release":{"tag_name":"v1.2.0"}}'
```

字段映射 `{"name":"repository.name","version":"release.tag_name"}` 配合模板 `{"title":"$name 发布新版本","content":"版本号 $version"}`，将生成一条标题为「Push 发布新版本」的消息。模板仅能设置 `title`、`description`、`content`、`url`、`render_mode`、`async`。任何持有地址的人都能触发投递，泄露后请立即轮换。

**提取与预览**　路径支持根节点 `$`、点分路径、数组下标（如 `items[0].name`）和 JSON Pointer（如 `/a~1b` 读取键 `a/b`）。每条点分路径可用一个 `#`。`alerts.#` 取数组长度，`alerts.#.status` 将各项的状态提取为 JSON 数组文本。保存时检查路径语法，缺少指定字段时拒绝该事件。暂不支持 GJSON 条件表达式。

展开「用示例 JSON 预览消息」即可查看转换结果。管理接口 `POST /api/webhooks/preview` 需要控制台会话和 `X-Push-Client: web` 请求头。提交 `{"hook":{"name":"监控","channel_id":1,"enabled":true,"fields":{"n":"alerts.#"},"template":{"content":"告警数 $n"}},"payload":{"alerts":[{},{}]}}`，响应中的 `message.content` 为「告警数 2」，`async` 为 `false`。预览仅校验转换结果，不保存规则、不创建投递记录，也不测试通道连通性。

**向外发送**　在「推送通道」选择 Webhook。默认 POST 一个含 `title`、`content`、`channel` 的 JSON 对象，接收端应返回 2xx。自定义请求模板支持 `$title`、`$description`、`$content`、`$url`、`$channel`、`$to`、`$uuid`。两类模板都只替换字符串值，字面量 `$` 写作 `$$`。

## 通道与接收人

群组按成员顺序配置，可为每个成员预设接收人。传入 `to` 时，用 `|` 为每个成员留一个位置，空位使用该通道的默认接收人。群组不可嵌套。单次展开后最多 16 个通道，同一通道与接收人组合只发一次，接收人冲突时整批拒绝。

| 通道 | 配置要点 |
| :--- | :--- |
| 企业微信、飞书、钉钉、Discord 机器人 | 使用官方 Webhook 地址。飞书和钉钉支持签名。指定提醒对象时按平台填写 ID 或手机号 |
| 企业微信应用、飞书自建应用 | 企业微信使用成员 ID。飞书使用 `open_id:…`、`user_id:…`、`union_id:…`、`email:…` 或 `chat_id:…` |
| 微信测试号 | 设置模板 ID 和 OpenID，模板可使用 `title`、`description`、`text`、`content` |
| Telegram、Bark | Telegram 使用 Chat ID，可从最近的更新中选取。Bark 使用设备密钥，可自定义服务地址 |
| SMTP 邮件 | 使用 TLS 或 STARTTLS，多个邮箱以 `\|` 分隔。明文仅限显式允许的匿名本机中继 |
| QQ（OneBot） | 填写服务根地址，使用 `group_群号` 或 `user_QQ号` |
| 腾讯云告警 | 使用已开通的旧版 `SendCustomAlarmMsg` 接口，填写密钥、地域与策略 ID |
| WebSocket | 使用独立连接密钥，每个通道保留一个客户端。应答 Ping，按 JSON 读取消息 |

```sh
websocat -H="Authorization: Bearer $WS_KEY" \
  ws://127.0.0.1:8976/api/register_client/admin
```

`WS_KEY` 是创建通道时填写的连接密钥，长度为 24 至 256 个非空格可打印 ASCII 字符。多个通道共用密钥时，请把 `admin` 换成 URL 编码后的通道名，或使用 `/api/register_client/admin?channel=desktop`。旧客户端也可通过 `secret` 参数传递密钥，注意避免记录完整 URL。

## 控制台登录

按[绑定步骤](../README.md#github-登录可选)配置 GitHub。控制台使用 `X-Push-Client: web`，管理接口还需有效的 `push_sid` 会话 Cookie。下表中的 `origin` 为浏览器的 `location.origin`，不含路径或末尾斜杠。POST 和 PUT 的请求体使用 JSON。

| 路径 | 用途 |
| :--- | :--- |
| `GET /api/auth/github` | 返回 `github` 和 `token_login` 两个布尔值。管理员在绑定后还可看到 `login`、`user_id`（字符串）和 `origin` |
| `POST /api/settings/github` | 管理员提交 `origin`、`client_id`、`client_secret`，返回授权地址 `url`。授权成功后才保存绑定，已有绑定时返回 409 |
| `POST /api/auth/github` | 提交 `origin`，返回登录授权地址 `url`。仅允许使用绑定时的地址 |
| `GET /api/auth/github/callback` | GitHub 的浏览器回调。验证一次性状态和浏览器 Cookie，完成绑定或登录后重定向回控制台 |
| `PUT /api/settings/github` | 管理员提交 `{"token_login":false}` 关闭密码登录，传 `true` 重新开启。未绑定时返回 400 |
| `DELETE /api/settings/github` | 管理员解除绑定，撤销 GitHub 会话及未完成的授权，恢复管理令牌登录 |

在发起授权的浏览器中打开返回的 `url`。授权有效期为 10 分钟，服务重启后需要重新发起。服务端使用 [GitHub OAuth 授权码流程](https://docs.github.com/en/apps/oauth-apps/building-oauth-apps/authorizing-oauth-apps)和 PKCE，每次登录都核对 GitHub 数字 ID。授权失败或取消时，控制台显示提示。

密码登录使用 `POST /api/session` 和 `Authorization: Bearer <ADMIN_TOKEN>`，关闭后返回 403。两种方式共用 12 小时会话，使用 `DELETE /api/session` 退出。推送接口仍使用独立的推送令牌。

## 运行与数据

- **监听**　示例在 Docker 宿主机执行，远程调用时将 `127.0.0.1` 换成服务器 IP。镜像内监听 `0.0.0.0:3000`，默认映射至宿主机 `8976`。直接运行二进制默认监听 `127.0.0.1:3000`，可通过 `BIND_ADDR` 和 `PORT` 调整。外部系统回调时，通过同机 HTTPS 反向代理按需开放路径，避免记录令牌和请求体。
- **出站**　默认禁止访问本地和私网目标。确需连接内网 Webhook、OneBot、Bark 或 SMTP 时才设置 `ALLOW_LOCAL_WEBHOOKS=1`。
- **留存**　记录默认长期保存。设置保留天数后按小时清理，`0` 表示永久。关闭保存前须将默认通道改为外部通道或不含本地收件箱的群组。关闭后仅支持同步外发，新消息无法查询状态、重试或分享。清理会跳过排队和发送中的任务。
- **分享**　默认关闭。启用并设置服务地址后，持有 `/message/{随机密钥}` 链接的人可阅读对应消息。关闭分享或更换地址会撤销已有链接。
- **升级**　先停服备份完整的 `DATA_DIR`（容器内为 `/data`），再用新镜像挂载同一目录（默认 `./data`）。服务会自动升级 SQLite。回退时恢复升级前的备份和原镜像。
