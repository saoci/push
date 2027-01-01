# 长消息与投递诊断

每个投递目标保留一条记录。长消息按顺序逐段发送，全部确认后才算成功。平台会把各段计入各自的频率限制，开启机器人关键词限制时也可能逐段校验。

| 通道 | 本服务采用的单段上限 | 超长时的处理 |
| --- | --- | --- |
| [Telegram](https://core.telegram.org/bots/api#sendmessage) | 4,096 个 UTF-16 代码单元 | 按分段重新计算富文本实体的偏移和长度 |
| [Discord](https://docs.discord.com/developers/resources/webhook#execute-webhook) | 2,000 个 UTF-16 代码单元，包含提醒前缀 | 保留原文，长 Markdown 和代码中的格式符转义 |
| [企业微信群机器人](https://developer.work.weixin.qq.com/document/path/91770) | 文本 2,048 字节，Markdown 4,096 字节 | 改用文本分段 |
| [企业微信应用](https://developer.work.weixin.qq.com/document/path/90236) | 文本和 Markdown 各 2,048 字节。微信卡片标题 128 字符、描述 512 字符、链接 2,048 字节 | 改用文本分段，保留卡片链接 |
| [飞书群机器人](https://open.feishu.cn/document/client-docs/bot-v3/add-custom-bot?lang=zh-CN)、[钉钉群机器人](https://developer.aliyun.com/ask/617255) | 完整请求体按 20,000 字节保守估算，包括 JSON 转义、提及及请求体内签名 | 改用文本分段 |
| [飞书应用](https://open.feishu.cn/document/uAjLw4CM/ukTMukTMukTM/reference/im-v1/message/create) | 文本请求 150,000 字节，卡片请求 30,000 字节 | 卡片超限先切换到文本，必要时继续分段 |
| [Bark](https://github.com/Finb/bark-server/blob/a0ee81bd96c271cb344a1b779f30a85444a19937/apns/apns.go) | 依据 [APNs 4,096 字节限制](https://developer.apple.com/documentation/usernotifications/generating-a-remote-notification)，为服务端字段预留 512 字节 | 标题与链接保留在首段。两者占满额度时并入正文。自建接收端如果添加较多自定义字段，可能仍需缩短内容 |

字节数按 UTF-8 计算。机器人只在首段附加配置的提醒对象，应用消息每段都保留接收人。降级为文本时，Markdown 源文本中的链接和格式符会随正文一起发送。WebSocket、SMTP、自定义 Webhook、OneBot、微信测试号和腾讯云告警按原有协议整条发送。

## 如何核对失败

- `rejected` 表示目标明确拒绝，或服务在实际发送前失败。检查返回的错误码和配置建议。遇到限流先降低频率，待额度恢复后再重试。
- `partial` 包括部分接收人无效，以及前面的分段成功、后续被拒绝或未确认。此时应核对已送达范围，只补发缺失内容。
- `unknown` 包括首次发送超时、连接中断、HTTP 408、409、5xx 或回执无法识别。先核对目标平台记录，避免重复发送。

`diagnostic.code` 可为平台数字错误码字符串、HTTP 状态（如 `HTTP 429`）或空值。`hint` 给出检查建议，`retry_recommended` 仅提示临时故障排除后是否值得重试。实际重试仍要通过批次权限、配置版本和重复提交校验。

诊断信息只保留识别出的数字码与本地生成的原因、建议。平台返回的原始地址、令牌和接收人不会拼入错误信息。可对照[机器人常见错误码](https://www.alibabacloud.com/help/zh/sls/error-codes)、[企业微信全局错误码](https://developer.work.weixin.qq.com/document/path/90313)及 [Discord 状态码](https://docs.discord.com/developers/topics/opcodes-and-status-codes)进一步排查。
