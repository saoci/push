import { useState, useEffect } from "react"
import { Loader } from "@cloudflare/kumo"
import { api, reason, type Content } from "../api"
import { Alert } from "./Common"

// Only insert markup returned by the server's restricted Markdown renderer.
// Never feed user-supplied HTML or a provider response to the browser.
export function MessageBody({ message }: { message: Content }) {
  const { title, render_mode, url } = message
  const content = message.content.trim() ? message.content : message.description
  const description = message.description === content ? "" : message.description
  const [html, setHtml] = useState("")
  const [error, setError] = useState("")
  useEffect(() => {
    let active = true
    setError("")
    setHtml("")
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
        ) : html ? (
          <div dangerouslySetInnerHTML={{ __html: html }} />
        ) : (
          <Loader size="sm" aria-label="正在渲染消息" />
        )
      ) : (
        <>
          {description && <p className="body-text">{description}</p>}
          {render_mode === "code" ? (
            <pre>
              <code>{content}</code>
            </pre>
          ) : (
            <p className="body-text">{content}</p>
          )}
          {url && /^https?:\/\//i.test(url) && (
            <a href={url} rel="noreferrer" target="_blank">
              查看原文
            </a>
          )}
        </>
      )}
    </article>
  )
}
