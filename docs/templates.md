# 消息模板

在「发送消息」中选好通道、接收人和是否异步发送，再点「消息模板」。可以从当前草稿新建，也可以选择已保存的模板，编辑名称或内容。

- 「预览模板」只替换变量并校验消息，不会发送、入队或写入消息记录。
- 「套用到草稿」会填入标题、摘要、正文、格式和链接，保留通道、接收人和异步设置。点击「恢复原草稿」可以撤销本次套用。
- 「直接发送」和「直接加入队列」使用按钮上方列出的当前目标，保留原草稿。切换目标请先点「返回草稿」。
- 删除前需要确认。删除模板不会删除已经投递的消息。

## 管理接口

所有接口使用[管理会话](api.md)鉴权。模板独立于入站 Webhook 的字段提取规则及出站 HTTP 请求模板。模板列表会返回完整正文，请勿写入凭据。

| 请求 | 成功响应 |
|---|---|
| `GET /api/templates` | 200，按更新时间从新到旧排列的模板数组 |
| `POST /api/templates` | 201，已创建的模板 |
| `PUT /api/templates/{id}` | 200，完整替换后的模板 |
| `DELETE /api/templates/{id}` | 204，无响应体 |
| `POST /api/templates/preview` | 200，`{"message":{...}}`，不修改任何记录 |

创建和更新使用同一种 JSON 请求体。

```json
{
  "name": "部署完成",
  "template": {
    "title": "$project 已部署",
    "content": "版本 $version 已部署到 $environment",
    "render_mode": "raw",
    "url": "$link"
  }
}
```

返回对象含 `id`、`name`、`template`、去重并排序的 `variables` 名称数组，以及 Unix 秒时间戳 `created_at`、`updated_at`。名称会去除首尾空白，限 1 至 48 个字符。重名返回 409，修改或删除不存在的记录返回 404。

预览时提交模板对象和变量值，不需要先保存模板。

```json
{
  "template": {
    "title": "$project 已部署",
    "content": "版本 $version 已部署到 $environment",
    "render_mode": "raw",
    "url": "$link"
  },
  "variables": {
    "project": "Gateway",
    "version": "v1.2.0",
    "environment": "测试环境",
    "link": "https://example.org/releases/v1.2.0"
  }
}
```

`template` 只允许字符串字段 `title`、`description`、`content`、`url` 和 `render_mode`。正文格式使用固定值 `raw`、`markdown` 或 `code`。其余字段支持 `$变量名`，变量名由 1 至 64 个 ASCII 字母、数字或下划线组成，每个模板最多 32 个不同变量。`$$` 表示字面量 `$`。变量值必须为字符串，既不会再次替换，也不会被解析成新的 JSON 字段。变量名称必须与模板中引用的集合一致，无变量时可以省略 `variables`。

替换后的消息沿用推送接口的长度、格式及 HTTP(S) 链接校验。仅填写摘要时预览会保留空正文，发送时再使用摘要作为正文。管理控制台将预览结果中的可编辑字段与当前选择的通道和接收人合并，调用 `POST /api/send`。模板内的 `channel`、`channels`、`to`、`openid`、`async`、`token` 等字段会被拒绝。
