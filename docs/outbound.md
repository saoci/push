# 自定义出站 Webhook

在「推送通道」添加 Webhook，填写接收地址。展开「请求方法、认证和请求头」设置 HTTP 选项。默认使用 POST 和 JSON 请求体，发送到已允许的目标。可同时使用[请求体模板和业务回执](api.md#webhook)。

## 管理接口

登录控制台后通过 `POST /api/channels` 创建通道，或通过 `PUT /api/channels/{id}` 编辑通道。请求需要会话和 `X-Gateway-Client: web`。下例中的地址和凭据仅用于展示字段。

```json
{
  "name": "备份状态",
  "kind": "webhook",
  "enabled": true,
  "secret": "https://notify.example.org/api/backups",
  "config": {
    "http": {
      "method": "PATCH",
      "timeout_seconds": 8,
      "auth": { "kind": "bearer", "token": "YOUR_TOKEN" },
      "headers": [{ "name": "X-Service", "value": "backup" }]
    },
    "template": { "summary": "$title", "message": "$content", "request_id": "$uuid" },
    "receipt": { "path": "success", "equals": true, "error_path": "code" }
  }
}
```

| 字段 | 约束 |
| --- | --- |
| `method` | `POST`、`PUT` 或 `PATCH`，默认 `POST`。始终发送 JSON |
| `timeout_seconds` | 1 至 30 的整数，默认 12。自定义请求的总时限包括解析地址、连接和读取所需回执，建立连接另限 5 秒。超时按结果未知处理 |
| `auth` | 无认证用 `{"kind":"none"}`。Bearer 用 `{"kind":"bearer","token":"YOUR_TOKEN"}`，令牌不含空白字符或前缀。Basic 用 `{"kind":"basic","username":"USER","password":"PASSWORD"}`，账号不能含冒号 |
| `headers` | 最多 16 个名称和值的组合，合计最多 8192 字节。名称为 1 至 64 位英文字母、数字、连字符或下划线，不区分大小写，不能重复。值为 1 至 2048 个可见 ASCII 字符，允许中间空格 |

自定义头适合 `X-API-Key` 等接收方要求的字段。`Host`、`Content-Type`、`Content-Length`、`Authorization`、`Cookie`、连接和代理转发相关字段由系统管理。仅请求体模板展开变量，消息内容不能改变方法、地址、认证或头值。

## 凭据的保留和移除

保存后，创建、编辑和查询结果只显示认证类别和请求头名称。复制通道会保留请求设置，新通道默认停用。通道 URL、账号、密码、令牌和头值不会回显。**这些配置保存在 PostgreSQL 中，请限制数据库和备份的访问权限。** 不要把凭据写入通道名、备注、头名称或请求体模板。

- 地址不变时，编辑中省略 `config.http` 会保留已有 HTTP 设置。提供 `http` 对象时应带上想保留的方法和超时，省略这两个字段会使用默认值。
- 保留原认证方式且凭据留空时，沿用原值。更改 Basic 账号时需重新填写密码。传 `"auth":{"kind":"none"}` 移除认证。
- 省略 `headers` 会保留原列表。传入列表会替换原列表，同名请求头值留空时沿用保存值。传 `"headers":[]` 移除所有自定义头。
- 修改 URL 时需重新填写认证和头值，或显式移除。即使只改路径或查询参数，也不会自动转交旧凭据。

## 传输边界

对带认证或自定义头的公网请求，服务仅接受 HTTPS。[Basic 凭据](https://www.rfc-editor.org/rfc/rfc7617.html#section-4)与 [Bearer 令牌](https://www.rfc-editor.org/rfc/rfc6750.html#section-5.3)应通过受保护的连接传输。只有显式设置 `ALLOW_LOCAL_WEBHOOKS=1` 后，回环、私有 IP 字面量和 `localhost` 才能使用带凭据的明文 HTTP。请仅在受控网络使用该例外，所有解析出的地址都必须属于允许的本地范围。

请求不会使用系统代理、跟随重定向或自动重试。默认以 HTTP 2xx 判断成功。接收方通过 JSON 返回业务状态时，请同时配置 `receipt`。状态未知时应先核实接收端记录再决定是否补发。

## 业务回执

`receipt.path` 和可选的 `error_path` 接受点分路径或 JSON Pointer。预期值 `equals` 支持布尔值、数字和最多 128 字节的字符串。例如 `{"path":"data.code","equals":0,"error_path":"message"}` 接受数字 `0` 和 `0.0`。字符串 `"0"` 与数字类型不同，结果会标为未知。控制台拒绝超出 JavaScript 安全整数范围的数值。服务端可直接比较 JSON 整数，涉及浮点数且绝对值达到 2 的 53 次方时会标为未知。

仅当路径末尾为 `code`、`errcode`、`error_code`、`retcode`、`statuscode`、`status_code` 或 `errorcode`（忽略大小写），且值为 32 位有符号整数时，诊断才会包含该数字。其他错误信息只按限流、凭据、参数和配额等类别生成固定提示。服务不会把原始回执或任意消息字段中的数字写入投递记录。
