import { parseSync, Visitor } from "vite"
import { expect, test } from "vitest"

const sources = import.meta.glob<string>("../src/**/*.{tsx,jsx}", { eager: true, query: "?raw", import: "default" })
const controls = new Set(["button", "a", "select", "textarea", "table", "details", "summary", "datalist", "input"])

function nativeControls(path: string, source: string) {
  const { program, errors } = parseSync(path, source)
  expect(errors, path).toEqual([])
  const violations: string[] = []
  new Visitor({
    JSXOpeningElement({ name, attributes, start }) {
      if (name.type !== "JSXIdentifier" || !controls.has(name.name)) return
      // Password managers and file pickers need hidden native inputs.
      if (name.name === "input" && attributes.some((attr) => {
        if (attr.type !== "JSXAttribute" || attr.name.type !== "JSXIdentifier") return
        const value = attr.value?.type === "JSXExpressionContainer" ? attr.value.expression : attr.value
        if (attr.name.name === "hidden") return !value || (value.type === "Literal" && value.value === true)
        return attr.name.name === "type" && value?.type === "Literal" && value.value === "hidden"
      })) return
      violations.push(`${path}:${source.slice(0, start).split("\n").length} <${name.name}>`)
    },
  }).visit(program)
  return violations
}

test("通用控件使用 Kumo，不直接渲染原生控件或可见输入框", () => {
  expect(Object.keys(sources).length).toBeGreaterThan(0)
  expect(Object.entries(sources).flatMap(([path, source]) => nativeControls(path, source))).toEqual([])
})

test("仅忽略静态隐藏的输入框、组件和文本中的标签", () => {
  const source = [
    "<><Input /><input type=\"hidden\" /><input hidden type=\"file\" />{\"<a>\"}",
    "<input hidden={false} /><button onClick={() => true} /></>",
  ].join("\n")
  expect(nativeControls("test.tsx", source)).toEqual(["test.tsx:2 <input>", "test.tsx:2 <button>"])
})
