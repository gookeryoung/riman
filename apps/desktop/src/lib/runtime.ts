import { ApiError, createApi, type ApiClient } from "./api";

export interface RuntimeConfig {
  baseUrl: string;
  token: string;
  /** 仅开发模式生效：`?mock=1` 使用内存语料。 */
  demo: boolean;
  /** 仅开发模式生效：`?mock=1&migration=1` 模拟首次启动的迁移态（ADR 0014）。 */
  migrationDemo: boolean;
}

declare global {
  interface Window {
    /** Tauri 壳通过 initialization_script 注入（S0001 §5 第 5 步）。 */
    __RIMSORT__?: { baseUrl?: string; token?: string };
  }
}

export function readRuntimeConfig(): RuntimeConfig {
  const injected = typeof window !== "undefined" ? window.__RIMSORT__ : undefined;
  const params =
    typeof window !== "undefined"
      ? new URLSearchParams(window.location.search)
      : new URLSearchParams();
  const demo = Boolean(import.meta.env.DEV) && params.get("mock") === "1";
  const migrationDemo = demo && params.get("migration") === "1";
  const baseUrl = (injected?.baseUrl ?? params.get("api") ?? "").replace(/\/+$/, "");
  const token = injected?.token ?? params.get("token") ?? "";
  return { baseUrl, token, demo, migrationDemo };
}

export async function createRuntimeClient(config: RuntimeConfig): Promise<ApiClient> {
  if (config.demo) {
    const { createMockApi } = await import("./dev/mockApi");
    return createMockApi({ migration: config.migrationDemo });
  }
  if (!config.baseUrl) {
    throw new ApiError("not_configured", "没有配置本地服务地址");
  }
  return createApi({ baseUrl: config.baseUrl, token: config.token });
}