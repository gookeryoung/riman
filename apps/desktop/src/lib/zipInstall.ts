import type { ZipConflictDetail, ZipConflictPolicy } from "./types";

/** ZIP 安装的冲突策略顺序（与 S0007 / ADR 0022 对齐）。 */
export const ZIP_CONFLICT_POLICIES: readonly ZipConflictPolicy[] = [
  "abort",
  "skip",
  "overwrite",
];

export function isZipConflictPolicy(value: string): value is ZipConflictPolicy {
  return (ZIP_CONFLICT_POLICIES as readonly string[]).includes(value);
}

export function zipConflictLabelKey(policy: ZipConflictPolicy): string {
  return `zip.install.conflict.${policy}`;
}

/** 校验 ZIP 上传文件名（与 server 校验口径一致；返回错误键后缀或 null）。 */
export function validateZipFileName(raw: string): "empty" | "invalid" | "too_long" | null {
  const name = raw.trim();
  if (!name) return "empty";
  if ([...name].length > 128) return "too_long";
  if (
    name === "." ||
    name === ".." ||
    name.includes("..") ||
    name.includes("/") ||
    name.includes("\\") ||
    [...name].some((char) => char.charCodeAt(0) < 0x20 || char.charCodeAt(0) === 0x7f)
  ) {
    return "invalid";
  }
  return null;
}

/** 校验 ZIP 下载地址（仅 http / https，不允许空白和控制字符）。 */
export function validateZipUrl(raw: string): "empty" | "invalid" | null {
  const value = raw.trim();
  if (!value) return "empty";
  if ([...value].some((char) => /\s/.test(char) || char.charCodeAt(0) < 0x20)) {
    return "invalid";
  }
  const lower = value.toLowerCase();
  if (!lower.startsWith("http://") && !lower.startsWith("https://")) return "invalid";
  const authority = value.slice(value.indexOf("://") + 3).split(/[/?#]/, 1)[0];
  return authority ? null : "invalid";
}

/** 从 URL 路径最后一段推导裸模组目录名（去掉 `.zip` 后缀）。 */
export function deriveZipNameFromUrl(raw: string): string | null {
  const value = raw.trim();
  if (validateZipUrl(value)) return null;
  const afterScheme = value.slice(value.indexOf("://") + 3);
  const slash = afterScheme.indexOf("/");
  if (slash < 0) return null;
  const path = afterScheme.slice(slash).split(/[?#]/, 1)[0] ?? "";
  const segment = path.split("/").filter(Boolean).pop() ?? "";
  if (!segment) return null;
  const name = /\.zip$/i.test(segment) ? segment.slice(0, -4) : segment;
  return validateZipFileName(name) ? null : name;
}

/** 判断任务失败 detail 是否为结构化冲突。 */
export function isZipConflictDetail(detail: unknown): detail is ZipConflictDetail {
  if (!detail || typeof detail !== "object") return false;
  const record = detail as Record<string, unknown>;
  return (
    record.code === "zip_conflict" &&
    Array.isArray(record.conflicts) &&
    record.conflicts.every((item) => typeof item === "string") &&
    typeof record.conflict_count === "number"
  );
}

/** 将本地文件转成用于上传的字节数组。 */
export async function readZipFile(file: Blob): Promise<Uint8Array> {
  const buffer = await file.arrayBuffer();
  return new Uint8Array(buffer);
}