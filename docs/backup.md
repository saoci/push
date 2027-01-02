# 配置备份与恢复

## 在控制台迁移

1. 在源站「设置 → 配置备份与恢复」点击「导出备份」，输入独立口令并再次确认。下载加密 JSON 文件。请将口令与文件分开保管，口令丢失后无法找回。
2. 在目标站点击「导入备份」，选择文件并填写原口令，点击「预览备份」。核对通道、群组、Webhook、消息模板和本机默认通道。预览不保留导入的数据，也不向任何通道发送消息。
3. 处理所有同名冲突后再次预览。确认导入会一次性新增整包配置。原有配置及本机默认通道保持不变，任何一项校验或写入失败都会回滚。
4. 导入完成后立即保存新生成的 Webhook 地址，并在调用方替换旧地址。新密钥仅显示一次。若未保存可重置对应接口地址。迁移推送客户端时，在新站单独创建所需的推送令牌。

请通过本机或可信的 HTTPS 连接操作。服务端负责加解密，口令会在请求体中传给当前站点。确认使用的是可信站点，避免代理记录请求体或包括密钥在内的响应体。

## 迁移范围

| 内容 | 处理方式 |
|---|---|
| 外部通道 | 包含名称、类型、启停、备注、投递地址、默认接收人、凭据、签名密钥和通道配置，包括 HTTP 认证及自定义请求头 |
| 群组 | 保留成员顺序和接收人，在导入时为每个引用映射新编号。内置收件箱映射到本机收件箱 |
| 接收 Webhook | 保留名称、字段、模板和目标。固定通道或群组绑定到新编号，跟随默认的规则使用目标站默认通道。原本停用的规则保持停用 |
| 消息模板 | 保留名称与完整模板，变量在使用时填写 |
| 保留在原站 | 登录凭据、会话、GitHub 绑定、所有推送令牌、原 Webhook 入口密钥、消息记录、分享链接、队列、幂等记录、统计、默认通道选择和系统设置 |

若已启用的 Webhook 指向停用通道、含停用成员的群组，或目标站的记录设置无法支持其投递方式，预览会在 `summary.disabled_hooks` 中列出名称。导入时这些规则以停用状态恢复。请先修复目标或记录设置，预览事件后手动启用。

配置导出不包含消息历史、监控、状态页和 DNS 数据。完整恢复需要停服后备份 PostgreSQL 数据库及 `DATA_DIR/admin.token`。使用 DNS 管理时，还要保留同一实例的 `DATA_DIR/dns.key`。请将密钥与数据库备份分开妥善保管。[DNS 恢复步骤](dns.md#备份与恢复)包含文件权限要求。

目标站的本地地址访问策略、消息记录开关和通道校验仍会生效。例如，源站允许本地 HTTP 地址而目标站未允许时，导入对应配置会失败。

## 管理接口

所有接口均需[管理员会话与请求头](api.md)。发送 `Content-Type: application/json`，请勿把口令写入 URL 或日志。口令至少 12 个字符，最多 1024 字节，前后空格会保留。备份包含的外部通道、群组、Webhook 和消息模板合计不超过 4096 项，明文 JSON 上限为 4 MiB。预览和导入的请求体上限为 6 MiB，其他接口沿用各自的限制。

| 请求 | JSON 请求体 | 成功结果 |
|---|---|---|
| `POST /api/backup/export` | `{"passphrase":"..." }` | 200，完整加密包，原样保存为 JSON |
| `POST /api/backup/preview` | `{"passphrase":"...","backup":{...}}` | 200，配置名称、默认目标、冲突列表和确认值 |
| `POST /api/backup/import` | `{"passphrase":"...","backup":{...},"confirm":"..."}` | 200，导入结果和新接口密钥 |

`backup` 必须是导出得到的完整对象。预览成功后，将响应的 `confirmation` 原样作为 `confirm`，同时传入完全相同的文件和口令。导入会重新校验文件与目标站配置。确认值关联文件密文、本机默认通道编号与版本、消息记录开关及本地地址访问策略。同名配置不会被覆盖。如预览发现冲突，`summary.conflicts` 会列出名称且 `confirmation` 为 `null`。

预览响应示例如下。

```json
{
  "summary": {
    "channels": ["监控机器人"],
    "groups": ["值班组"],
    "webhooks": ["告警"],
    "templates": ["部署结果"],
    "follows_default": ["告警"],
    "disabled_hooks": [],
    "default_channel": "本地收件箱",
    "conflicts": []
  },
  "confirmation": "<确认值>",
  "imported": false,
  "keys": []
}
```

确认成功后 `imported` 为 `true`，`confirmation` 为 `null`。`keys` 中每一项包含 `name` 与 `key`，新地址为 `/webhook/{key}`。若导入连接中断，请先查看本机配置是否已新增，再决定是否重新导入。避免反复创建或重置接口。

口令错误、篡改、文件格式或引用错误返回 400，未登录返回 401，同名冲突或确认值失效返回 409，容量超限返回 413，处理名额已满返回 429。每个实例并发执行最多两个密钥派生任务。

## 文件格式

版本 1 的 JSON 外层只含 `header` 和 Base64 编码的 `ciphertext`。`header` 按下列字段顺序序列化成紧凑 JSON，用作认证附加数据。每次导出都会生成 16 字节随机盐和 12 字节随机 nonce。使用 UTF-8 口令通过 PBKDF2-HMAC-SHA256 派生 32 字节密钥，再以 AES-256-GCM 加密并附加认证标签。版本、算法和迭代次数均固定，读取时先校验，避免文件指定任意计算量。实现使用 [ring 的 AEAD 接口](https://docs.rs/ring/latest/ring/aead/struct.LessSafeKey.html)，迭代参数参考 [OWASP 的 PBKDF2 建议](https://cheatsheetseries.owasp.org/cheatsheets/Password_Storage_Cheat_Sheet.html#pbkdf2)。

```json
{
  "header": {
    "format": "gateway-config",
    "version": 1,
    "cipher": "AES-256-GCM",
    "kdf": "PBKDF2-HMAC-SHA256",
    "iterations": 600000,
    "salt": "<Base64>",
    "nonce": "<Base64>"
  },
  "ciphertext": "<Base64>"
}
```
