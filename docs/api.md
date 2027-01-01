# 接入指南

[启动 Push](../README.md#启动) 后，在控制台「API 接入」复制当前地址的调用示例。首次启动日志中的 `ADMIN_TOKEN` 只用于登录。在「设置」中生成 `PUSH_TOKEN` 后即可发往任意已启用的通道，建议为每个调用方创建有明确权限和期限的[应用令牌](access.md)。

[通道管理与 WebSocket](channels.md) · [消息模板](templates.md) · [自定义 HTTP](outbound.md) · [平台分段与投递诊断](providers.md) · [配置备份与恢复](backup.md)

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

发送响应中的 `persisted` 表示记录已保存，`queryable` 表示该批次可供有权的调用方查询。关闭保存后两者均为 `false`，UUID 只用于关联请求。多目标发送按请求中的通道顺序和群组成员顺序返回 `results`，相同目标取第一次出现的位置。并发完成顺序不影响返回顺序。

同步发送成功返回 HTTP 200，部分或全部失败返回 502。参数错误检查 400，凭证与权限检查 401、403。429 表示请求过多或队列已满，请稍后再试。默认每个来源 IP 每分钟共享 120 次推送请求，每个凭证另有限额。未设置 `TRUSTED_PROXIES` 时只认直连地址，详见[反向代理设置](access.md#可信反向代理)。

**幂等发送**　打开消息记录后，可添加 `Idempotency-Key` 请求头。令牌相同且规范化后的消息和目标相同，重复请求返回原 UUID 和 `replayed: true`。相同键对应不同请求返回 409，原记录已删除或不完整返回 410。新键默认保留 24 小时，可在设置里修改。详见[幂等规则及示例](access.md#幂等发送)。

**通道令牌** 在「推送通道」生成，只显示一次。调用时省略 `channel` 和 `to`，只向该通道或群组的预设接收人发送。轮换或撤销后旧令牌立即失效。

**兼容接口** 支持 `GET /push/admin`、`POST /push/admin` 和 `/{推送令牌}.send`，可用 `short`、`desp`、`openid` 表示摘要、正文和接收人。仅提供 `title` 时将其转为正文。兼容路径接受 GET 查询、JSON、URL 编码和 multipart 文本表单。字段名不区分英文大小写，忽略未知字段和 JSON 的 `null`，已知字段仍校验类型。重复字段、冲突的令牌或接收人会返回 400。可用 `PUSH_ALIASES` 配置更多用户名路径，所有别名共用同一鉴权规则。`/push` 仍严格校验字段。`/push/admin` 也接受 `token` 参数。URL 可能被日志记录，优先使用请求头。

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

成功返回 HTTP 202 和 `{"success":true,"uuid":"新批次 UUID","count":1}`。用新 UUID 查询本次结果。原记录保留原状态，`retry_uuid` 指向新批次，子记录的 `retry_of` 指向原批次。`completed_at` 为完成时间（Unix 秒），`duration_ms` 为投递耗时。旧记录或尚未完成的消息可能没有这些字段的值。失败项的 `diagnostic` 有可空的 `code`、排查建议 `hint` 和布尔值 `retry_recommended`，详见[长消息与投递诊断](providers.md)。若请求响应丢失，可查询原批次确认是否已入队。并发请求只会为同一条记录创建一次重试。

- 令牌接口仅适用于通过该全局、通道或具备重试权限的应用令牌发送并保存的消息。控制台和入站 Webhook 产生的消息可在管理员批次详情中处理。
- 请求体非空、UUID 格式错误或关闭记录保存时返回 400。令牌无效返回 401，查不到可见记录返回 404。
- 批次未结束、没有可重试项、令牌与原请求不符或相关通道、群组已编辑或删除时返回 409。达到推送限额或队列已满时返回 429。
- 服务重启后只继续处理尚未领取的排队任务。没有失败分类的早期记录按 `unknown` 处理。控制台「消息记录」可按失败类型筛选，核对后可手动编辑再发。

## Webhook

**接收事件**　在「Webhook」新建接口，选择 GitHub 版本发布、GitLab 流水线、Grafana 告警或 Uptime Kuma 监控预设，使用附带的示例预览效果。创建时选择固定通道、固定群组或跟随系统默认通道，复制只显示一次的接口地址。下面的请求适用于 GitHub 版本发布预设。

```sh
curl --fail-with-body "$HOOK_URL" \
  -H 'Content-Type: application/json' \
  -d '{"repository":{"name":"Push"},"release":{"tag_name":"v1.2.0"}}'
```

自定义字段映射 `{"name":"repository.name","version":"release.tag_name"}` 配合模板 `{"title":"$name 发布新版本","content":"版本号 $version"}`，将生成一条标题为「Push 发布新版本」的消息。模板仅能设置 `title`、`description`、`content`、`url`、`render_mode`、`async`。任何持有地址的人都能触发投递，泄露后请立即轮换。

**提取与预览**　路径支持根节点 `$`、点分路径、数组下标（如 `items[0].name`）和 JSON Pointer（如 `/a~1b` 读取键 `a/b`）。每条点分路径可用一个 `#`。`alerts.#` 取数组长度，`alerts.#.status` 将各项的状态提取为 JSON 数组文本。字符串规则缺字段时拒绝该事件。还支持下列常用 GJSON 条件语法。规则不执行脚本。

| 规则 | 结果 |
| --- | --- |
| `rows.#[0]` | 读取二维数组每行的第一个值，兼容旧版下标语法 |
| `{"path":"data.*","literal":true}` | 只读取名为 `*` 的键。升级时旧版含 `*` 或 `?` 的点分路径自动保留字面匹配 |
| `alerts.#(status=="firing").name` | 首个匹配的名称 |
| `alerts.#(severity=="critical")#.name` | 全部匹配的名称，未匹配时返回空数组 |
| `alerts.#(name%"api-*")#.status` | 名称符合通配符的全部状态，`*` 匹配任意个字符，`?` 匹配单个字符 |
| `{"path":"host","default":"未命名"}` | 值为空值或缺失时使用默认字符串 |
| `{"path":"externalURL","optional":true}` | 值为空值或缺失时使用空字符串 |
| `{"path":"alerts.#.labels.alertname","join":"、"}` | 将数组元素拼接成字符串 |

条件支持 `==`、`!=`、`<`、`<=`、`>`、`>=`、`%` 和 `!%`。路径中的字符串条件值使用双引号，放入 JSON 时要转义。路径最多 256 字节，默认值最多 2048 字节，分隔符最多 64 字节。每条规则最多 32 个变量。对象键含特殊字符时请使用 JSON Pointer。

管理接口为 `GET /api/webhooks`、`POST /api/webhooks`、`PUT /api/webhooks/{id}`、`DELETE /api/webhooks/{id}` 和 `POST /api/webhooks/{id}/rotate`。创建和编辑都要显式传 `channel_id`，整数表示固定目标，`null` 表示每次新事件受理时解析当前默认通道。旧规则升级后仍为固定目标。

展开「用示例 JSON 预览消息」即可查看转换结果。管理接口 `POST /api/webhooks/preview` 需要控制台会话和 `X-Push-Client: web` 请求头。提交 `{"hook":{"name":"监控","channel_id":1,"enabled":true,"fields":{"n":"alerts.#"},"template":{"content":"告警数 $n"}},"payload":{"alerts":[{},{}]}}`，响应中的 `message.content` 为「告警数 2」，`async` 为 `false`。预览及启用规则时会校验转换结果和目标是否可用，包括成员状态与存储要求。预览不保存规则、不创建投递记录，也不测试实际连通性。若已保存规则的通道或存储设置后来改变，列表会提示受影响的规则。

**向外发送**　在「推送通道」选择 Webhook。可通过 `config.http` 设置[请求方法、Basic 或 Bearer 认证、自定义头和超时](outbound.md)。默认 POST 一个含 `title`、`content`、`channel` 的 JSON 对象，接收端应返回 2xx。自定义请求模板支持 `$title`、`$description`、`$content`、`$url`、`$channel`、`$to`、`$uuid`。两类模板都只替换字符串值，字面量 `$` 写作 `$$`。

**业务回执**　默认将 HTTP 2xx 视为成功。启用校验后，在出站通道的 `config` 中设置 `"receipt":{"path":"data.code","equals":0,"error_path":"message"}`。路径支持点分形式和 JSON Pointer，成功值可用布尔、数字或字符串。HTTP 2xx 且目标字段类型和值相同视为成功，数字 `0` 与 `0.0` 等价。可确认的同类型值不符为明确失败。字段缺失、类型不符、数值精度不足或响应格式异常时，结果标为未知。`error_path` 可省略，见[回执诊断规则](outbound.md#业务回执)。

## 通道与接收人

群组按成员顺序配置，可为每个成员预设接收人。传入 `to` 时，用 `|` 为每个成员留一个位置，空位使用该通道的默认接收人。群组不可嵌套。同一个通道可按顺序添加多次并指定不同接收人。组内不允许重复目标，同一批次中不同群组指向同一通道和同一实际接收人只发一次。自定义 Webhook 的请求体模板需要使用 `$to` 才能区分不同接收人。单次展开去重后最多 16 个投递目标，每个目标独立记录结果。

SMTP、企业微信应用及支持多人提醒的机器人按接收人集合比较，顺序不同的相同列表视作同一目标。单个列表中重复、两个列表部分重叠，或同一通道上同时指定全员和个人时，整次请求在投递前返回 400。SMTP 仅忽略邮箱域名的大小写。修改成员通道的默认接收人或 Webhook 模板时会重新检查引用它的群组，出现目标冲突则撤销本次修改。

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

## 记录、统计与分享

登录页可通过 `GET /api/site` 读取公开的网站名称 `name` 和图标 `logo`，默认值为 `{"name":"Push","logo":""}`。

以下接口仅供管理员会话使用，需 `X-Push-Client: web` 和会话 Cookie。请求体为 JSON。时间均为 Unix 秒，日期区间包含起点 `from`，不包含终点 `until`。

| 接口 | 说明 |
| --- | --- |
| `GET /api/messages` | 可组合 `q`、`status`、`channel_id`（通道或群组 ID）、`from`、`until`、`batch`（完整 UUID）、`recipient`、`error`。接收人和错误字段按记录中保存的文本进行子串匹配。页码 `page` 从 1 开始，`limit` 默认 20，最多 100 |
| `GET /api/messages?grouped=true` | 返回匹配的批次数量和每批一条代表记录。按 `batches[uuid]` 获取整批 `total`、`success`、`failed`、`removed`，包含已删除项的计数。没有批次号的早期消息请用普通列表查询 |
| `GET /api/messages/{id}` | 消息正文、目标、状态、耗时、脱敏诊断、重试关系及仍有效的分享地址 |
| `GET /api/batches/{uuid}` | 原批次 `uuid`、尚存的逐项记录 `items`、已删除计数 `removed` 与 `removed_failed`，可重试的记录编号 `retryable_ids` |
| `POST /api/batches/{uuid}/retry` | 提交 `{"ids":[2,3]}`，使用详情返回的编号，可选一个或多个目标。202 返回新批次 `uuid` 和 `count`。不允许覆盖接收人、内容或通道 |
| `PUT /api/messages/{id}/share` | 分享已开启时，提交 `{"hours":24}` 生成新链接并立刻撤销旧链接，返回更新后的记录。仍在排队时返回 409，此时可撤销原链接。0 为长期，最大 87600。过期后 `share_url` 为空，访问原地址返回 404 |
| `DELETE /api/messages/{id}/share` | 仅撤销此条记录的链接，返回 204 |
| `GET /api/stats/channels?from=…&until=…` | 最多 32 天。按通道 ID 统计 `total`、`success`、`failed`、`average_ms` 和有计时数据的 `timed`，另返回整体前十个失败原因及次数。通道比例以成功数与失败数之和为分母 |
| `PUT /api/site` | 管理员同时提交 `name`（去除首尾空白后 1 至 32 个字符）和 `logo`（宽高均不超过 96 像素的静态 PNG，格式为 `data:image/png;base64,...`，空字符串恢复默认图标）。控制台会在本地转换所选图片 |
| `GET /api/settings`、`PUT /api/settings` | 读取或提交完整设置。`idempotency_hours` 可选 1 至 168，`share_hours` 为新分享链接的默认有效期，默认 0。两项均只影响新记录。旧客户端省略这两项时保留当前设置 |

批次完全结束并开启记录保存后，管理员可以重试明确失败项。与令牌重试共用一次性入队标记。重复重试、已删除、配置版本不符、结果未知和部分送达等任一不合格项目都会阻止整次请求。旧记录若缺少管理员所需的通道和群组版本证明，请使用仍有效的原令牌接口或人工核对。

控制台的「设置」还提供[应用令牌管理](access.md#令牌管理接口)和[加密备份及恢复](backup.md)，「推送通道」提供[复制、批量启停和连接状态](channels.md)，「发送消息」内置[消息模板及预览](templates.md)。

## 控制台登录

按[绑定步骤](#github-登录可选)配置 GitHub。控制台使用 `X-Push-Client: web`，管理接口还需有效的 `push_sid` 会话 Cookie。下表中的 `origin` 为浏览器的 `location.origin`，不含路径或末尾斜杠。POST 和 PUT 的请求体使用 JSON。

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

## 运行与数据

- **监听**　示例在 Docker 宿主机执行，远程调用时将 `127.0.0.1` 换成服务器 IP。镜像内监听 `0.0.0.0:3000`，默认映射至宿主机 `8976`。直接运行二进制默认监听 `127.0.0.1:3000`，可通过 `BIND_ADDR` 和 `PORT` 调整。外部系统回调时，通过同机 HTTPS 反向代理按需开放路径，避免记录令牌和请求体。
- **出站**　默认禁止访问本地和私网目标。确需连接内网 Webhook、OneBot、Bark 或 SMTP 时才设置 `ALLOW_LOCAL_WEBHOOKS=1`。
- **留存**　记录默认长期保存。设置保留天数后按小时清理，`0` 表示永久。关闭保存前须将默认通道改为外部通道或不含本地收件箱的群组。关闭后仅支持同步外发，新消息无法查询状态、重试或分享。清理会跳过排队和发送中的任务。
- **分享**　默认关闭。启用并设置服务地址后，持有 `/message/{随机密钥}` 链接的人可阅读对应消息。可为新链接设置默认有效期，单条消息可独立撤销或重新生成。关闭分享或更换地址会撤销全部已有链接。
- **升级**　先停服备份完整的 `DATA_DIR`（容器内为 `/data`），再用新镜像挂载同一目录（默认 `./data`）。服务会自动升级 SQLite。回退时恢复升级前的备份和原镜像。
