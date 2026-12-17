import { ApiError, createApi, type ApiClient } from "./api";

export interface RuntimeConfig {
  baseUrl: string;
  token: string;
  /** 仅开发模式生效：`?mock=1` 使用内存语料。 */
  demo: boolean;
  /** 仅开发模式生效：`?mock=1&migration=1` 模拟首次启动的迁移态（ADR 0014）。 */
  migrationDemo: boolean;
}

/** 桌面壳注入的原生保存：弹出文件对话框并写盘，取消返回 null，成功返回保存路径。 */
export type SaveModlistExportFn = (content: string) => Promise<string | null>;

declare global {
  interface Window {
    /** Tauri 壳通过 initialization_script 注入（S0001 §5 第 5 步）。 */
    __RIMSORT__?: {
      baseUrl?: string;
      token?: string;
      saveModlistExport?: SaveModlistExportFn;
    };
  }
}

/** 桌面壳原生保存导出；浏览器 / mock 模式缺省，调用方需回退浏览器下载。 */
export function nativeSaveModlistExport(): SaveModlistExportFn | undefined {
  if (typeof window === "undefined") return undefined;
  return window.__RIMSORT__?.saveModlistExport;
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