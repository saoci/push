import { defineConfig } from "vite"

export default defineConfig({
  server: {
    host: "127.0.0.1",
    proxy: { "/api": "http://127.0.0.1:3000", "/push": "http://127.0.0.1:3000" },
  },
  build: {
    rolldownOptions: {
      onwarn(warning, warn) {
        if (warning.code === "MODULE_LEVEL_DIRECTIVE" && warning.message.includes("use client")) return
        warn(warning)
      },
    },
  },
})
