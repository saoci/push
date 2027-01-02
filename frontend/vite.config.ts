import { defineConfig, type Plugin } from "vite"

const backend = "http://127.0.0.1:3000"

// The API guide uses Kumo's JavaScript highlighter with Bash only. Its
// dynamic loader otherwise retains every grammar and a second (WASM) engine.
// Specialize that loader at build time. Fall back to stock Kumo on changes.
function shellExamples(): Plugin {
  return {
    name: "gateway-shell-examples",
    apply: "build",
    transform(source, id) {
      if (!id.endsWith("/@cloudflare/kumo/dist/code.js")) return
      const languages = /const BUNDLED_LANGS = \{[^}]+\};/.exec(source)?.[0]
      const bash = languages?.match(/bash: \(\) => import\("[^"]+"\)/)?.[0]
      if (!languages || !bash) return
      return source
        .replace(languages, "const BUNDLED_LANGS = { " + bash + " };")
        .replace('engine === "wasm"', "false")
    },
  }
}

export default defineConfig({
  plugins: [shellExamples()],
  server: {
    host: "127.0.0.1",
    proxy: {
      "/api": { target: backend, ws: true },
      "/push": backend,
      "/webhook/": backend,
      "/heartbeat/": backend,
      "/message/": backend,
      "^/[^/]+\\.send(?:\\?|$)": backend,
    },
  },
  build: {
    rolldownOptions: {
      output: {
        codeSplitting: {
          includeDependenciesRecursively: false,
          groups: [
            { name: "react", test: /node_modules\/(react|react-dom|scheduler)\// },
            { name: "controls", test: /node_modules\/(@base-ui|@floating-ui)\// },
            { name: "zrender", test: /node_modules\/zrender\// },
          ],
        },
      },
      onwarn(warning, warn) {
        if (warning.code === "MODULE_LEVEL_DIRECTIVE" && warning.message.includes("use client")) return
        warn(warning)
      },
    },
  },
})
