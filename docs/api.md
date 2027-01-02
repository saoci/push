# 接入指南

[启动 Gateway](../README.md#启动) 后，在控制台「API 接入」复制当前地址的调用示例。从 [数据目录的 admin.token 文件](../README.md#首次登录) 读取的 `ADMIN_TOKEN` 只用于登录。在「设置」中生成 `PUSH_TOKEN` 后即可发往任意已启用的通道，建议为每个调用方创建有明确权限和期限的[应用令牌](access.md)。

[通道管理与 WebSocket](channels.md) · [DNS 管理](dns.md) · [消息模板](templates.md) · [自定义 HTTP](outbound.md) · [平台分段与投递诊断](providers.md) · [配置备份与恢复](backup.md)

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

删除部分记录后，`removed` 和 `removed_failed` 分别表示已删除总数和其中的失败数。已删除的失败项仍计入批次状态。全部记录删除后计数也会清除，查询返回 404。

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

## 服务监控

在「服务监控」添加网站、端口或心跳任务。选择固定通道、群组，或跟随当前默认通道。主动检测连续失败 3 次确认故障，连续成功 2 次确认恢复。首次成功即正常，短暂失败会计入检测统计。故障持续期间默认不重复提醒。「立即检测」计入统计和连续次数，「测试通知」只发送测试消息。

### 心跳上报

为定时任务选择「心跳监控」，创建时复制一次性显示的地址。比如每天执行一次备份，上报间隔设为 86400 秒，允许延迟 3600 秒。将完整地址保存在任务环境变量 `HEARTBEAT_URL`，成功完成任务后才上报。

```sh
./backup.sh && curl --fail --silent --show-error --max-time 10 -X POST "$HEARTBEAT_URL"
```

`POST /heartbeat/{key}` 无需会话或推送令牌，无需请求体，成功返回 204。超过上报间隔加允许延迟即告警，创建或继续监控后从当前时间开始计时，下一次上报立即恢复。密钥只在创建和重置时返回，重置前的地址或暂停中的监控返回 404。请用 HTTPS，避免在代理日志里记录完整上报地址。心跳上报按来源 IP 独立应用设置中的每分钟限额。

### 免登录状态页

登录页的「查看服务状态」指向默认页 `/status`。独立页面使用 `/status/{slug}`，例如 `/status/web`。各页单独选择服务和公开名称，同一监控可以只出现在子页，也可以在多个页面使用不同的别名。公开页不列出其他页面。链接不提供身份验证，请只发布适合任何人查看的内容。维护公告由管理员手动编写，与实际暂停探测的维护窗口相互独立。

- `GET /api/status` 和 `GET /api/status/{slug}` 无需登录，同一来源合计每分钟最多 60 次请求。草稿、已下线、已删除及不存在的子页返回 404。
- 返回服务器 Unix 秒数 `at`、页面标题 `title`、页面图标 `logo`、当前展示的维护公告 `announcements` 和本页服务 `items`。图标为空时沿用 `GET /api/site` 的图标。公告含标题、正文、展示起止时间。尚未生效和过期的公告不返回。
- 每项服务只包含本页公开名称 `name`、可选分组 `group`、检测类型 `kind`、确认状态 `status`、最近 24 小时统计 `day` 及近 90 天日统计 `days`。状态取值为 `unknown`、`up`、`down`、`paused`、`maintenance`。日历按 UTC 划分，每项为 `[当天起始秒,成功次数,总次数]`。无记录的日期留空。实际检测地址、内部名称、密钥、故障详情、维护和静默配置等不会返回。
- 页面可按状态、别名和分组搜索筛选。自定义分组按首次出现的顺序排列，同名分组合并，可跨检测类型。未填分组的服务按检测类型归类。悬停、触摸或用方向键查看每日结果。页面可见时每 30 秒刷新一次，下线或撤销后已打开的页面在下次刷新时更新。

### 状态页管理接口

在「服务监控 → 管理状态页」管理页面。以下接口需要控制台会话和 `X-Gateway-Client: web`。默认页固定为 `id=1`、`slug=""` 且始终发布，可修改标题、Logo、公告及成员。其他页面可保存为草稿、发布、下线或删除。

| 请求 | 行为 |
| --- | --- |
| `GET /api/status-pages` | 列出页面的 `id`、`revision`、`slug`、`title`、`published`、服务数 `service_count` 和全部公告数 `announcement_count` |
| `GET /api/status-pages/{id}` | 读取完整配置和当前版本，包括未展示的公告 |
| `POST /api/status-pages` | 提交新配置，201 返回完整页面及 `id`、`revision` |
| `PUT /api/status-pages/{id}` | 完整替换配置，带上读取时的 `revision` 并去掉 `id`，成功返回新版本。版本过期或短名称重复返回 409 |
| `DELETE /api/status-pages/{id}?revision=3` | 将 3 换成确认删除时看到的页面版本。删除子页及其展示配置后返回 204，保留监控与检测历史。缺少版本返回 400，版本过期返回 409，页面不存在返回 404 |

创建子页草稿的示例。将 `monitor_id` 换成实际监控编号。确认内容后使用 PUT 将 `published` 改为 `true`。

```json
{
  "slug": "web",
  "title": "网站与接口",
  "logo": "",
  "published": false,
  "services": [
    { "monitor_id": 1, "name": "个人博客", "group": "网站服务" },
    { "monitor_id": 2, "name": "公共 API", "group": "开发者服务" }
  ],
  "announcements": [
    { "title": "数据库例行维护", "content": "周六凌晨升级数据库，期间接口可能短暂中断。", "start": null, "end": null }
  ]
}
```

- 短名称支持 1 至 48 位小写字母、数字和短横线，首尾不能使用短横线。更改短名称后旧链接失效。标题和每项公开名称均为 1 至 80 个字符。Logo 为空字符串或不超过 96 × 96 像素的 PNG Data URL。整个请求体限制为 256 KiB。
- `services` 数组决定显示顺序。同一页面不能重复选择相同监控。分组可空，最多 60 个字符。删除监控会从所有页面同步移除该服务。
- 每页最多 20 条纯文本公告，标题 1 至 80 个字符，正文 1 至 2000 个字符。`start` 和 `end` 使用 Unix 秒，控制台按本地时间输入。开始时刻包含在内，结束时刻不包含在内，留空或 `null` 表示该侧不限。发布时间仅影响公告可见性，不触发通知、不改变探测计划。

### 监控管理接口

以下接口均需控制台会话和 `X-Gateway-Client: web`。创建或更新时提交 JSON，例如

```json
{
  "name": "主站健康检查",
  "kind": "http",
  "target": "https://example.com/health",
  "channel_id": null,
  "interval": 60,
  "timeout": 10,
  "retry": 20,
  "failures": 3,
  "recoveries": 2,
  "repeat": 0,
  "recovery": true,
  "public_name": ""
}
```

| 请求 | 行为 |
| --- | --- |
| `GET /api/monitors` | 列出配置、当前状态、下次检测时间、24 小时和每日统计 |
| `POST /api/monitors` | 201 返回 `id` 和 `key`。只有心跳任务的 `key` 非空 |
| `GET /api/monitors/{id}` | 补充 7 天和 30 天统计，最近 240 条检测、100 条故障事件及 100 条告警记录 |
| `PUT /api/monitors/{id}` | 提交完整的 `config` 对象，保留原 `revision`。不能更改类型。修改目标或响应条件会结束当前故障并重新判定状态，保留过往统计 |
| `PUT /api/monitors/{id}/pause` | 提交 `{"paused":true}` 暂停，传 `false` 继续。暂停结束当前故障，不发送恢复通知 |
| `PUT /api/monitors/{id}/mute` | 在 `until` 字段指定未来的 Unix 秒数，传 `{"until":0}` 取消静默。成功返回 204 |
| `POST /api/monitors/preview` | 用模拟事件预览标题和正文，无需先创建监控，不触发投递 |
| `POST /api/monitors/{id}/check` | HTTP 或 TCP 立即检测一次，204 表示已记录检测结果。暂停、维护、并发检测或执行期间因编辑等原因丢弃结果时返回 409 |
| `POST /api/monitors/{id}/test` | 按已保存模板发送标记为「测试」的模拟故障通知，返回逐项投递结果，静默时仍可手动测试 |
| `POST /api/monitors/{id}/rotate` | 重置心跳地址，返回新 `key` |
| `DELETE /api/monitors/{id}` | 删除监控及所属统计、故障和告警记录，保留已进入推送系统的消息 |
| `GET /api/monitors/summary` | 返回各确认状态的数量。可选 `?edges=…` 同时返回所有监控的分段统计 `days` |
| `GET /api/monitors/stream` | SSE 仅推送变更序号，收到后重新读取监控数据 |

- 概览的 `edges` 与推送统计共用浏览器本地日期边界。传入 2 至 32 个逗号分隔的递增 Unix 秒数，相邻边界最多间隔 26 小时。`days` 按顺序返回每个左闭右开区间的 `[成功次数,总次数]`。无检测返回 `[0,0]`，此时可用率为空。使用近 90 天的小时统计，非整点边界在该小时的原始检测仍完整保留时精确到秒，否则向下取整到小时。
- 列表和详情中的 `config.revision` 是版本字符串。新建时不传，编辑时原样提交到请求体的 `revision` 字段。缺失返回 400。配置、静默截止时间或默认页公开名称发生变化后，旧版提交返回 409。请重新获取并核对最新内容后再编辑。日常检测和其他状态页的调整不会使版本失效。
- `name` 必填，最多 80 个字符。`public_name` 选填，最多 80 个字符，填写即在默认页公开此别名及该监控的历史统计。留空或关闭「在默认状态页公开」只撤下默认页中的服务。列表和详情的 `status_pages` 返回该监控所在各页的标题、短名称、发布状态和公开别名。
- `kind` 默认 `http`。HTTP(S) 的 `target` 为完整地址，默认 GET 收到 2xx 响应头即成功，不跟随重定向。TCP 的 `kind` 为 `tcp`，目标示例为 `example.com:443`，建立连接即成功。心跳的 `kind` 为 `heartbeat`，无需目标地址。
- 时间单位均为秒。`interval` 为 10 至 2678400，默认 60。`timeout` 为 1 至 60，默认 10，覆盖整个探测过程，包括连接和 TLS 握手。`retry` 为 5 至 3600，默认 20，用于确认故障或恢复期间的再次检测。`failures`、`recoveries` 各为 1 至 10。心跳只看上报间隔和允许延迟 `grace`（0 至 604800，接口默认 0），无需多次确认。心跳超时判定不占用网络探测并发名额。
- `repeat` 为 0 时关闭重复提醒，开启时为 60 至 2678400。达到提醒间隔且再次检测仍失败时通知。`recovery` 默认开启。`channel_id` 为已有通道或群组编号，省略或传 `null` 跟随默认通道。开启消息记录时走持久化队列，关闭时仅支持同步外部投递。再次启用已停用的通道前，无法向该通道发送告警。
- 修改 `retry` 或 `repeat` 会根据上次检测和告警时间重新计算适用的检测计划。已到期的任务由下一轮调度处理。
- 指定固定通道或群组时，若从告警产生到进入推送系统之间，通道、群组或成员的配置版本发生变化，系统会取消这次投递，告警记录显示失败原因。已进入消息队列的任务照常处理。跟随默认通道时，在进入推送系统时读取当前默认通道。
- 群组告警会保留部分已删除消息的成功与失败计数，直至该批次最后一条消息被删除，届时投递结果显示为未知。
- `day`、`week`、`month` 为 `[成功次数,总次数]`，30 天按小时精度计算。可用率为实际成功次数占检测次数的比例。停机期间不补造样本。原始检测保留 7 天，小时统计 90 天，日统计 365 天，每小时清理。故障事件和告警记录保留至删除监控。监控与 Gateway 同进程，建议在其他主机上探测 Gateway 自身的 `/healthz`。

### 响应检查与证书

只有 `kind: "http"` 支持以下选项。省略 `assertion` 或传 `null` 时只判断状态码。开启后，收到 2xx 再检查正文。正文超过 1 MiB、读取失败或条件不符均计为一次失败，沿用连续次数阈值。不会在故障原因里写入响应内容或预期值。

- `"assertion": {"kind":"keyword","text":"ready","negate":false}` 要求 UTF-8 正文包含指定文本，区分大小写。关键词为 1 至 512 个字符。把 `negate` 设为 `true` 可要求不包含该文本。
- `"assertion": {"kind":"json","path":"items.0.ready","equals":true}` 要求路径存在且值相等。路径支持点分隔的字段和数组下标，或 JSON Pointer，如 `/items/0/ready`。预期值支持布尔值、数字和最多 128 字节的字符串，字符串 `"true"` 与布尔值 `true` 不相等。
- `cert_days` 默认 0，表示关闭提醒。HTTPS 可设为 1 至 365 天。从本次通过 TLS 校验的连接读取站点证书，`state.cert_expires_at` 为到期时间的 Unix 秒数。进入提醒期且尚未过期时，相同到期时间只提醒一次。即将到期不影响可用率，TLS 连接失败仍计入检测失败。

### 维护与静默

配置时间使用 Unix 秒数，控制台按浏览器本地时间输入和显示。

- `maintenance` 接受一个含 `start` 和 `end` 的对象，起始时间包含在内，结束时间不包含在内。传 `null` 取消。进入维护会结束未关闭的故障，不发送恢复通知。维护期间暂停检测，心跳上报返回 204 且不采样。结束后恢复主动检测，心跳任务重新计时。手动暂停优先，维护结束不会解除手动暂停。
- `mute_until` 指定静默截止时间，传 `null` 取消。静默期间照常统计检测和故障，抑制新产生的自动告警，已经进入投递流程的消息不受影响。静默期间首次确认的故障会在静默结束后重新检查，仍故障时通知一次，已恢复则无需补发。证书提醒在下次检测时重新判断。

### 监控通知模板

`alert_title` 最多 200 个字符且限单行，`alert_content` 最多 12000 个字符。两项分别留空时使用默认文案。如果实际展开后超限，自动告警回退到默认文案。支持纯文本和下列变量，缺失的值显示为「—」。

| 变量 | 内容 |
| --- | --- |
| `$name`、`$event` | 管理名称、事件名称 |
| `$reason`、`$duration` | 故障原因、持续时间 |
| `$time`、`$expires` | 事件时间、证书到期时间，均为 UTC |
| `$latency`、`$$` | 检测耗时（毫秒）、字面量美元符号 |

向 `POST /api/monitors/preview` 提交以下 JSON，读取返回的 `title` 和 `content`。这里的 `kind` 是事件类型，可选 `down`、`reminder`、`recovery` 或 `certificate`。

```json
{
  "name": "主站",
  "kind": "down",
  "alert_title": "$name · $event",
  "alert_content": "$time · $reason · $latency"
}
```

## DNS 管理

全部接口要求[控制台会话和 `X-Gateway-Client: web`](#控制台登录)。应用令牌、通道令牌、全局推送令牌均无权访问。时间为 Unix 秒。请使用 HTTPS 或可信的本机连接，关闭代理对这些请求和响应正文的记录。

| 请求 | 行为 |
| --- | --- |
| `GET /api/dns` | 返回 `providers`、`accounts`、`zones` 和 `allow_local`。账号的 `config` 仅含非密钥字段，`selection` 为已选域名键数组，`null` 表示全量。每个域名包含 `id`、`account_id`、`name`、`group`、`remark`、`registered_at`、`expires_at`、`checked_at`、`manual_dates`、`expiry_notify`、`count`、`synced_at`、`revision`。未知数量或时间为 `null` |
| `POST /api/dns/accounts/verify` | 提交 `provider` 和 `config`。验证已有账号可同时提供 `id` 和 `revision`。返回 `count` 和 `zones`，每项含 `key`、`name`、`count`。只核对域名列表访问权限，不执行写入测试 |
| `POST /api/dns/accounts` | 验证凭据并同步域名，201 返回账号。名称唯一，最长 80 个字符 |
| `PUT /api/dns/accounts/{id}` | 提交完整配置和原 `revision`，返回新版账号。不可修改服务商。留空的密钥沿用原值，改动 `endpoint` 需重填密钥 |
| `DELETE /api/dns/accounts/{id}` | 提交 `{"revision":1}`，204 移除本地账号、域名和快照，保留变更记录，服务商数据不变 |
| `POST /api/dns/accounts/{id}/sync` | 按保存的导入范围同步，返回实际导入的 `count`。已消失的域名从本地移除 |
| `PUT /api/dns/zones/{id}` | 提交 `{"revision":1,"group":"生产"}`，204 保存本地设置。分组最多 60 个字符，空字符串移出分组。可同时提交下述可选字段 |
| `POST /api/dns/zones/{id}/registration` | 无需请求体。向公开注册局查询并保存时间，返回更新后的域名。查询失败保留已有日期 |
| `POST /api/dns/zones/registration` | 提交 `{"ids":[1,2,3]}`，HTTP 202 返回 `{"queued":3}`。每次提交 1 至 50,000 个本地域名 ID，最多 2 MiB。重复、已排队、手动填写日期或不存在的域名不计入新增任务 |
| `PUT /api/dns/zones/expiry-notify` | 批量设置到期提醒，提交 `{"enabled":true,"zones":[{"id":1,"revision":2,"account_revision":3}]}`。每次 1 至 10,000 个不同的本地域名 ID，最多 2 MiB。返回 `{"updated":1,"skipped":0}`。跳过不存在、域名或账号版本变化、状态相同的域名。开启时还会跳过无到期时间或账号未开启通知的域名，关闭时可处理已暂停的提醒。仅对实际修改的域名记录本地变更，不写入服务商 |
| `GET /api/dns/zones/{id}/records` | 返回 `account_id`、`account_revision`、`zone_name`、`capabilities`、`records`、`lines`、`min_ttl`、`version`、`synced_at`、`stale` 和 `error`。远端不可用且存在快照时，`stale=true` 且 `version` 为空，仅供查看 |
| `POST /api/dns/zones/{id}/changes` | 提交刚读取的 `version` 和同一域名的 1 至 50 项 `changes`，整个 JSON 最多 256 KiB |
| `GET /api/dns/changes` | 返回 `total` 和 `items`。支持 `page`、`limit`（默认 20，最多 100）、`account_id`、`status` 和 `q`（域名、账号名和主机记录） |

新增账号的 JSON 示例如下。可用的服务商标识、字段和原生能力以 `GET /api/dns` 中的 `providers` 为准。每项 `fields` 包含 `key`、`label`、`optional`、`secret` 和可选值 `choices`。默认 `notify=true`、`watch=false`，`channel_id=null` 跟随默认通道，数字指定通道或群组。

```json
{
  "name": "生产",
  "provider": "cloudflare",
  "config": {"token": "YOUR_SCOPED_API_TOKEN"},
  "notify": true,
  "channel_id": null,
  "watch": false
}
```

新增或更新账号时，顶层 `"import":"all"` 表示同步全部可见域名，`"import":{"only":["KEY_FROM_VERIFY"]}` 表示仅导入所选域名。键取自同一账号验证结果，按托管区域区分同名域名。列表必须非空、无重复，且保存时仍可访问。省略 `import` 时，新账号默认全量，已有账号保留原范围。新增和更新账号的请求体上限为 2 MiB。

验证或更新已有账号时，在请求顶层传 `"clear_secrets":["session_token"]` 可显式移除 AWS 临时令牌。仅可移除可选的密钥字段。不要同时在 `config` 中提交同名字段。验证请求不会更改已保存的凭据。

保存账号或同步时新导入的域名会自动排队查询注册和到期时间，不等待注册局响应。通过 `GET /api/dns` 返回的域名字段 `rdap_pending` 判断是否仍在排队或查询，`rdap_error` 为最近一次后台批量或导入查询的错误信息，空字符串表示无错误。查询失败保留已有日期。自动查询与批量查询均不改变提醒开关。

更新域名设置时，`revision` 和 `group` 必填。可选字段省略时保留原值。

- `remark` 为本地备注，最多 200 个字符，空字符串清除。
- `dates` 例如 `{"registered_at":1577836800,"expires_at":1893456000}`。手动填写时必须指定到期时间，注册时间可留空或为 `null`，如填写须早于到期时间。`manual_dates=true` 时暂停自动查询，主动查询到到期时间后恢复。`checked_at` 表示上次成功查询或手动登记的时间。
- `expiry_notify` 按域名开启或关闭，默认关闭。开启前需要账号 `notify=true`，并已有到期时间或随本次请求填写。提醒使用账号通道，[触发时间和续期规则](dns.md#注册时间和到期提醒)见使用说明。

打开记录页时，请核对 `account_id`、`account_revision` 和 `zone_name` 与所选账号、域名一致。不一致时重新读取账号与域名列表。操作以本次返回的 `capabilities` 为准，`types` 为空表示整个区域只读。`scope` 的值为 `record`、`rrset` 或 `zone`，分别表示单条、记录集和整域写入。

新增、更新和删除使用同一个变更接口。新增时省略记录 `id`，更新时提交从最新列表取得的完整记录并保留字符串 `id`，删除只需 `action` 和 `id`。记录字段和不同写入范围见[服务商说明](dns.md#解析记录)。

```json
{
  "version": "VERSION_FROM_RECORDS",
  "changes": [
    {"action":"create","record":{"name":"www","type":"A","ttl":300,"value":"192.0.2.10"}}
  ]
}
```

写入前检查完整列表与计划。HTTP 400 表示请求无效，409 表示版本冲突或账号重名，502 表示读取服务商数据失败，503 表示服务暂不可用。收到冲突请重新读取并核对差异。进入执行阶段后按顺序逐项回读确认，HTTP 200 时仍须检查返回的 `status`、`completed`、`total` 和 `error`。返回的 `id` 对应变更记录。

| 字段 | 含义 |
| --- | --- |
| `status` | `pending` 处理中（仅历史查询）、`success` 已确认、`failed` 明确失败、`partial` 部分已确认、`unknown` 无法确认 |
| `action` | `create`、`update`、`delete`、`batch`、`external`（检查到变化）、`verify`、`sync`、`account`、`zone`（域名设置）、`expiry`（到期提醒，含 `expires_at`） |
| `details` | 记录的 `before` 和 `after`，不存在的一侧为 `null`。只保存脱敏摘要，最多 50 项。对照 `completed` 判断哪些计划已确认 |
| `notification` | `off`、`pending`、`queued`、`sending`、`success`、`failed`、`unknown`。另有 `notify_error` 和可查询时的消息批次 `batch` |

超时、HTTP 500、中断或部分完成时请先核对历史和服务商现状。不要自动重发写请求。一个批次可能产生多个服务商调用，已成功的步骤不会自动撤销。通知投递失败不改变 DNS 结果。

## Webhook

**接收事件**　在「Webhook」新建接口，选择 GitHub 版本发布、GitLab 流水线、Grafana 告警或 Uptime Kuma 监控预设，使用附带的示例预览效果。创建时选择固定通道、固定群组或跟随系统默认通道，复制只显示一次的接口地址。下面的请求适用于 GitHub 版本发布预设。

```sh
curl --fail-with-body "$HOOK_URL" \
  -H 'Content-Type: application/json' \
  -d '{"repository":{"name":"Gateway"},"release":{"tag_name":"v1.2.0"}}'
```

自定义字段映射 `{"name":"repository.name","version":"release.tag_name"}` 配合模板 `{"title":"$name 发布新版本","content":"版本号 $version"}`，将生成一条标题为「Gateway 发布新版本」的消息。模板仅能设置 `title`、`description`、`content`、`url`、`render_mode`、`async`。任何持有地址的人都能触发投递，泄露后请立即轮换。

**提取与预览**　路径支持根节点 `$`、点分路径、数组下标（如 `items[0].name`）和 JSON Pointer（如 `/a~1b` 读取键 `a/b`）。每条点分路径可用一个 `#`。`alerts.#` 取数组长度，`alerts.#.status` 将各项的状态提取为 JSON 数组文本。字符串规则缺字段时拒绝该事件。还支持下列常用 GJSON 条件语法。规则不执行脚本。

| 规则 | 结果 |
| --- | --- |
| `rows.#[0]` | 读取二维数组每行的第一个值，兼容旧版下标语法 |
| `{"path":"data.*","literal":true}` | 只读取名为 `*` 的键。 |
| `alerts.#(status=="firing").name` | 首个匹配的名称 |
| `alerts.#(severity=="critical")#.name` | 全部匹配的名称，未匹配时返回空数组 |
| `alerts.#(name%"api-*")#.status` | 名称符合通配符的全部状态，`*` 匹配任意个字符，`?` 匹配单个字符 |
| `{"path":"host","default":"未命名"}` | 值为空值或缺失时使用默认字符串 |
| `{"path":"externalURL","optional":true}` | 值为空值或缺失时使用空字符串 |
| `{"path":"alerts.#.labels.alertname","join":"、"}` | 将数组元素拼接成字符串 |

条件支持 `==`、`!=`、`<`、`<=`、`>`、`>=`、`%` 和 `!%`。路径中的字符串条件值使用双引号，放入 JSON 时要转义。路径最多 256 字节，默认值最多 2048 字节，分隔符最多 64 字节。每条规则最多 32 个变量。对象键含特殊字符时请使用 JSON Pointer。

管理接口为 `GET /api/webhooks`、`POST /api/webhooks`、`PUT /api/webhooks/{id}`、`DELETE /api/webhooks/{id}` 和 `POST /api/webhooks/{id}/rotate`。创建和编辑都要显式传 `channel_id`，整数表示固定目标，`null` 表示每次新事件受理时解析当前默认通道。

展开「用示例 JSON 预览消息」即可查看转换结果。管理接口 `POST /api/webhooks/preview` 需要控制台会话和 `X-Gateway-Client: web` 请求头。提交 `{"hook":{"name":"监控","channel_id":1,"enabled":true,"fields":{"n":"alerts.#"},"template":{"content":"告警数 $n"}},"payload":{"alerts":[{},{}]}}`，响应中的 `message.content` 为「告警数 2」，`async` 为 `false`。预览及启用规则时会校验转换结果和目标是否可用，包括成员状态与存储要求。预览不保存规则、不创建投递记录，也不测试实际连通性。若已保存规则的通道或存储设置后来改变，列表会提示受影响的规则。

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

登录页可通过 `GET /api/site` 读取公开的网站名称 `name` 和图标 `logo`，默认值为 `{"name":"Gateway","logo":""}`。

以下接口仅供管理员会话使用，需 `X-Gateway-Client: web` 和会话 Cookie。请求体为 JSON。时间均为 Unix 秒，日期区间包含起点 `from`，不包含终点 `until`。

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

按[绑定步骤](#github-登录可选)配置 GitHub。控制台使用 `X-Gateway-Client: web`，管理接口还需有效的 `gateway_sid` 会话 Cookie。下表中的 `origin` 为浏览器的 `location.origin`，不含路径或末尾斜杠。POST 和 PUT 的请求体使用 JSON。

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
2. [创建 GitHub OAuth App](https://github.com/settings/applications/new)。Homepage URL 填控制台地址，例如 `https://gateway.example.com`。Authorization callback URL 从设置页复制，例如 `https://gateway.example.com/api/auth/github/callback`。
3. 在 GitHub 生成 Client Secret，把它和 Client ID 填回设置页。点击「前往 GitHub 绑定」，确认授权的账号。返回后核对账号名和数字 ID。

只有这一个账号可通过 GitHub 管理控制台。登录时请使用绑定时的协议、域名和端口。服务端需能访问 `github.com` 和 `api.github.com`。反向代理应转发回调查询参数，并避免记录授权码。应用密钥保存在 PostgreSQL 中，请限制数据库和备份的访问权限。Gateway 不保存 GitHub 访问令牌，也不请求仓库权限。

建议先在隐私窗口试一次 GitHub 登录，再取消勾选「允许密码登录（管理令牌）」。关闭后，现有会话仍有效，新的 `ADMIN_TOKEN` 登录会被拒绝。解除绑定会删除本地应用凭据、结束 GitHub 会话并恢复管理令牌登录。推送令牌不受影响。

**无法登录时**，先停服并备份 PostgreSQL 数据库。使用有写权限的账号连接 Gateway 使用的数据库，在对应 schema 中执行以下 SQL。重启后可使用 `admin.token` 中的原令牌登录。

```sql
UPDATE github_auth SET token_login=TRUE WHERE id=1;
```

## 运行与数据

- **监听**　示例在 Docker 宿主机执行，远程调用时将 `127.0.0.1` 换成服务器 IP。镜像内监听 `0.0.0.0:3000`，默认映射至宿主机 `8976`。直接运行二进制默认监听 `127.0.0.1:3000`，可通过 `BIND_ADDR` 和 `PORT` 调整。外部系统回调时，通过同机 HTTPS 反向代理按需开放路径，避免记录令牌和请求体。
- **出站**　默认禁止访问本地和私网目标。确需连接内网 Webhook、OneBot、Bark 或 SMTP 时才设置 `ALLOW_LOCAL_WEBHOOKS=1`。
- **留存**　记录默认长期保存。设置保留天数后按小时清理，`0` 表示永久。关闭保存前须将默认通道改为外部通道或不含本地收件箱的群组。关闭后仅支持同步外发，新消息无法查询状态、重试或分享。清理会跳过排队和发送中的任务。
- **分享**　默认关闭。启用并设置服务地址后，持有 `/message/{随机密钥}` 链接的人可阅读对应消息。可为新链接设置默认有效期，单条消息可独立撤销或重新生成。关闭分享或更换地址会撤销全部已有链接。
- **存储**　[配置 PostgreSQL 连接](../README.md#启动)后首次启动会自动建表。每个 schema 仅运行一个实例。升级前先停服，备份 PostgreSQL 数据库、`DATA_DIR/admin.token` 和已生成的 `DATA_DIR/dns.key`（容器内目录为 `/data`），再用新镜像连接同一数据库并挂载同一目录。
