import { useState } from "react"
import { LayerCard, Select } from "@cloudflare/kumo"
import { CodeHighlighted, ShikiProvider } from "@cloudflare/kumo/code"
import { CopyValue } from "../components/Secrets"

const examples = {
  basic: "发送消息",
  group: "群组与 Markdown",
  once: "防止重复投递",
  async: "异步投递",
  status: "查询状态",
  retry: "重试明确失败项",
  legacy: "兼容接口",
  socket: "WebSocket",
  hook: "入站 Webhook",
}
type Example = keyof typeof examples

function sample(kind: Example) {
  const origin = location.origin
  let path = "/push"
  let auth = '  -H "Authorization: Bearer $PUSH_TOKEN"'
  let note =
    "在「设置」中为脚本创建应用令牌并保存为 PUSH_TOKEN。也可使用已有的全局或通道令牌。绑定通道时省略 channel 和 to。"
  let payload: Record<string, unknown> | undefined = { title: "部署完成", content: "所有实例运行正常" }
  switch (kind) {
    case "once":
      auth += ' \\\n  -H "Idempotency-Key: $EVENT_ID"'
      note = "开启消息记录，将 EVENT_ID 设为事件的唯一编号。超时重试时复用相同编号和消息，返回原 uuid 和 replayed。相同编号改发其他内容会返回 409。"
      break
    case "group":
      payload = {
        channel: "生产告警",
        title: "备份完成",
        content: "**校验通过**",
        render_mode: "markdown",
      }
      note = "先创建名为「生产告警」的通道群组，同一通道可添加多个不同的接收人。也可把 channel 换为 channels 数组，列出多个通道名。"
      break
    case "async":
      payload = { ...payload, async: true }
      note = "开启记录保存后，服务会返回 HTTP 202 和 uuid。用相同的推送令牌查询最终结果。"
      break
    case "status":
      path = "/api/message/status/$UUID"
      payload = undefined
      note =
        "将 UUID 设为发送时返回的批次编号。状态码 1 为发送中，2 为成功，3 为失败，4 为排队中。每个目标的结果见 results。"
      break
    case "retry":
      path = "/api/message/$UUID/retry"
      payload = undefined
      note = "使用原推送令牌。批次结束后，仅重试仍有记录的明确失败项。返回 202 和新 UUID，结果未知或部分送达的目标需手动核对。"
      break
    case "legacy":
      path = "/push/admin"
      payload = { title: "任务完成", short: "每日备份", desp: "**校验通过**" }
      note =
        "兼容 short、desp 和 openid 字段。只支持 SendKey 地址的工具可用 /{推送令牌}.send。优先使用请求头，网址可能进入调用方日志。"
      break
    case "hook":
      path = "/webhook/$HOOK_KEY"
      auth = ""
      payload = { repository: { name: "Gateway" }, release: { tag_name: "v0.3.0" } }
      note =
        "在 Webhook 页面选择 GitHub 版本发布，指定固定通道或跟随默认通道。将 HOOK_KEY 设为所生成地址的最后一段。"
      break
    case "socket":
      return {
        url: origin.replace(/^http/, "ws") + "/api/register_client/admin",
        note: "添加 WebSocket 通道后，将 WS_KEY 设为其连接密钥。客户端需响应 Ping，每个通道同时保留一个连接。也可将 admin 替换为 URL 编码后的通道名。",
        code:
          'websocat -H="Authorization: Bearer $WS_KEY" "' +
          origin.replace(/^http/, "ws") +
          '/api/register_client/admin"',
      }
  }
  const url = origin + path
  const code = [
    'curl --fail-with-body ' + (kind === "retry" ? "-X POST " : "") + '"' + url + '"',
    auth,
    payload ? "  -H 'Content-Type: application/json'" : "",
    payload ? "  -d '" + JSON.stringify(payload, null, 2) + "'" : "",
  ]
    .filter(Boolean)
    .join(" \\\n")
  return { code, url, note }
}

export default function Guide() {
  const [example, select] = useState<Example>("basic")
  const { url, code, note } = sample(example)
  return (
    <>
      <LayerCard className="guide-panel">
        <div className="inline-item between wrap-items">
          <h2>接入示例</h2>
          <Select<Example>
            aria-label="选择接入示例"
            value={example}
            items={examples}
            onValueChange={(v) => v && select(v)}
          />
        </div>
        <CopyValue key={url} label="请求地址" value={url} />
        <p>{note}</p>
        <ShikiProvider
          engine="javascript"
          languages={["bash"]}
          labels={{ copy: "复制", copied: "已复制" }}
        >
          <CodeHighlighted lang="bash" code={code} />
        </ShikiProvider>
      </LayerCard>
      <LayerCard className="guide-panel">
        <h2>推送字段</h2>
        <p>
          <code>/push</code> 支持 POST JSON、表单与 GET 查询参数，令牌通过 Authorization 请求头传递。
        </p>
        <dl>
          {[
            ["title", "标题可选，最多 200 个字符。"],
            [
              "content",
              "消息正文。支持 desp。仅传 description 时用它作为正文，摘要与正文共 1 至 12,000 个字符。",
            ],
            ["description", "摘要，和正文分别传递。也接受 short。"],
            [
              "channel",
              "指定通道或群组名称，多个名称用英文逗号分隔。JSON 也可用 channels 数组，展开后最多 16 个目标。",
            ],
            [
              "to",
              "可选接收人。群组按成员顺序用 | 分隔，空位使用默认值。能否指定接收人或 @all 取决于通道。",
            ],
            ["url", "可选 HTTP(S) 原文链接。"],
            ["render_mode", "raw 为纯文本，markdown 为富文本，code 为代码块。具体显示取决于接收平台。"],
            ["async", "传 true 时先排队，返回 uuid。关闭记录保存后仅支持同步外部投递。"],
            ["persisted", "是否已保存记录。queryable 为 false 时，当前凭证无法查询该批次。"],
            ["replayed", "为 true 表示命中原幂等键，未重复投递。"],
            ["diagnostic", "失败时提供脱敏错误码、检查建议和重试建议。duration_ms 为投递耗时。"],
            ["results", "同步投递失败时返回 HTTP 502。请检查每个目标的状态和 failure_kind。"],
            ["failure_kind", "rejected 表示明确失败，unknown 结果未知，partial 部分送达。后两种需先核实接收情况。"],
          ].map(([k, v]) => (
            <div key={k}>
              <dt>
                <code>{k}</code>
              </dt>
              <dd>{v}</dd>
            </div>
          ))}
        </dl>
      </LayerCard>
    </>
  )
}
