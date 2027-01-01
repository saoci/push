import { LayerCard, Input } from "@cloudflare/kumo"
import { CodeHighlighted, ShikiProvider } from "@cloudflare/kumo/code"

export default function Guide() {
  const url = location.origin + "/push"
  const example = [
    'curl --fail-with-body "' + url + '"',
    '  -H "Authorization: Bearer $PUSH_TOKEN"',
    "  -H 'Content-Type: application/json'",
    '  -d \'{"title":"部署完成","content":"所有实例运行正常"}\'',
  ].join(" \\\n")
  return (
    <>
      <LayerCard className="guide-panel">
        <h2>推送接口</h2>
        <Input readOnly label="请求地址" value={url} onFocus={(e) => e.target.select()} />
        <p>
          先在终端设置部署时生成的 <code>PUSH_TOKEN</code>
          ，再运行下列命令。默认通道可在「推送通道」中更改。
        </p>
        <ShikiProvider
          engine="javascript"
          languages={["bash"]}
          labels={{ copy: "复制", copied: "已复制" }}
        >
          <CodeHighlighted lang="bash" code={example} />
        </ShikiProvider>
      </LayerCard>
      <LayerCard className="guide-panel">
        <h2>请求字段</h2>
        <p>支持 POST JSON、表单或 GET 查询参数。鉴权令牌仅通过 Authorization 请求头传递。</p>
        <dl>
          {[
            ["content", "消息正文，必填，最多 12,000 个字符。也可用 description 或 desp。"],
            ["title", "可选标题，最多 200 个字符。"],
            ["channel", "指定通道名称，多个名称用英文逗号分隔。JSON 也可用 channels 数组，最多 16 个。"],
            ["results", "每个通道返回一条记录。若有投递失败，接口返回 HTTP 502，请仅重试失败的通道。"],
          ].map(([key, value]) => (
            <div key={key}>
              <dt>
                <code>{key}</code>
              </dt>
              <dd>{value}</dd>
            </div>
          ))}
        </dl>
      </LayerCard>
    </>
  )
}
