import { svelte } from "@sveltejs/vite-plugin-svelte";
import { defineConfig } from "vitest/config";

// Tauri 通过 file:// 加载产物，base 必须相对；开发端口与 tauri.conf.json 的 devUrl 对齐。
export default defineConfig({
  plugins: [svelte()],
  base: "./",
  // svelte-check 用 tsconfig 的 paths，Vite 这里必须显式声明，否则 dev 阶段无法解析 `$lib`。
  resolve: {
    alias: {
      $lib: "/src/lib",
    },
  },
  build: {
    target: "es2022",
    assetsInlineLimit: 4096,
    chunkSizeWarningLimit: 600,
  },
  server: {
    port: 1420,
    strictPort: true,
  },
  test: {
    environment: "node",
    include: ["src/**/*.test.ts"],
  },
});