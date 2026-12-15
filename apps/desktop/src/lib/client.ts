import { ApiError, type ApiClient } from "./api";

let client: ApiClient | null = null;

export function setApiClient(next: ApiClient): void {
  client = next;
}

export function getApi(): ApiClient {
  if (!client) throw new ApiError("not_configured", "API 客户端尚未初始化");
  return client;
}

export function hasApi(): boolean {
  return client !== null;
}