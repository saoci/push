import { useState, useEffect } from "react"
import { CodeBlock, Link, linkVariants, Loader } from "@cloudflare/kumo"
import { api, reason, type Content } from "../api"
import { Alert } from "./Common"

// The server renders Markdown anchors, so share Kumo Link's classes with them.
const currentLink = linkVariants({ variant: "current" }).split(" ")

// Only insert markup returned by the server's restricted Markdown renderer.
// Never feed user-supplied HTML or a provider response to the browser.
export function MessageBody({ message }: { message: Content }) {
  const { title, render_mode, url } = message
  const content = message.content.trim() ? message.content : message.description
  const description = message.description === content ? "" : message.description
  const [html, setHtml] = useState<string | null>(null)
  const [error, setError] = useState("")
  useEffect(() => {
    let active = true
    setError("")
    setHtml(null)
    if (render_mode === "markdown") {
      void api<{ html: string }>("preview", "POST", { title, description, content, render_mode, url })
        .then((v) => {
          if (active) setHtml(v.html)
        })
        .catch((e) => {
          if (active) setError(reason(e))
        })
    }
    return () => {
      active = false
    }
  }, [title, description, content, render_mode, url])
  return (
    <article className="message-body">
      {title && <h2>{title}</h2>}
      {render_mode === "markdown" ? (
        error ? (
          <Alert text={error} />
        ) : html === null ? (
          <Loader size="sm" aria-label="正在渲染消息" />
        ) : html.trim() ? (
          <div
            className="markdown"
            ref={(body) => body?.querySelectorAll("a").forEach((link) => link.classList.add(...currentLink))}
            dangerouslySetInnerHTML={{ __html: html }}
          />
        ) : (
          <p className="muted">没有可显示的内容</p>
        )
      ) : (
        <>
          {description && <p className="body-text">{description}</p>}
          {render_mode === "code" ? (
            <CodeBlock code={content} />
          ) : (
            <p className="body-text">{content}</p>
          )}
          {url && /^https?:\/\//i.test(url) && (
            <Link href={url} variant="current" rel="noreferrer" target="_blank">
              查看原文
            </Link>
          )}
        </>
      )}
    </article>
  )
}
