import { defineConfig } from "vite";

// 前端由 Rust 本地服务（127.0.0.1:随机端口）同源托管；开发时用 Vite 代理到 `bili-stage --web`。
const backend = process.env.BILISTAGE_BACKEND || "http://127.0.0.1:17860";

export default defineConfig({
  base: "./",
  server: {
    host: "127.0.0.1",
    port: 5173,
    strictPort: true,
    proxy: {
      "/api": { target: backend, changeOrigin: true },
      "/ws": { target: backend.replace(/^http/, "ws"), ws: true },
    },
  },
  build: {
    outDir: "dist",
    emptyOutDir: true,
    target: "es2022",
    sourcemap: false,
    chunkSizeWarningLimit: 1400,
    assetsInlineLimit: 0,
  },
});