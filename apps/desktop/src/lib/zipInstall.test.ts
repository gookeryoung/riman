import { describe, expect, it } from "vitest";

import {
  ZIP_CONFLICT_POLICIES,
  deriveZipNameFromUrl,
  isZipConflictDetail,
  isZipConflictPolicy,
  validateZipFileName,
  validateZipUrl,
  zipConflictLabelKey,
} from "./zipInstall";

describe("zipInstall 辅助逻辑", () => {
  it("枚举冲突策略并生成 i18n 键", () => {
    expect(ZIP_CONFLICT_POLICIES).toEqual(["abort", "skip", "overwrite"]);
    expect(isZipConflictPolicy("skip")).toBe(true);
    expect(isZipConflictPolicy("replace")).toBe(false);
    expect(zipConflictLabelKey("overwrite")).toBe("zip.install.conflict.overwrite");
  });

  it("校验上传文件名", () => {
    expect(validateZipFileName("CoolMod.zip")).toBeNull();
    expect(validateZipFileName("")).toBe("empty");
    expect(validateZipFileName("../evil.zip")).toBe("invalid");
    expect(validateZipFileName("a/b.zip")).toBe("invalid");
    expect(validateZipFileName("a\\b.zip")).toBe("invalid");
    expect(validateZipFileName("bad\u0001.zip")).toBe("invalid");
    expect(validateZipFileName(`${"x".repeat(129)}.zip`)).toBe("too_long");
  });

  it("校验下载地址并推导裸模组目录名", () => {
    expect(validateZipUrl("https://example.com/files/CoolMod.zip")).toBeNull();
    expect(validateZipUrl("http://127.0.0.1:8080/a.zip?x=1")).toBeNull();
    expect(validateZipUrl("")).toBe("empty");
    expect(validateZipUrl("ftp://example.com/a.zip")).toBe("invalid");
    expect(validateZipUrl("https://example.com/a b.zip")).toBe("invalid");
    expect(deriveZipNameFromUrl("https://example.com/files/CoolMod.zip?download=1")).toBe("CoolMod");
    expect(deriveZipNameFromUrl("https://example.com/")).toBeNull();
  });

  it("识别结构化冲突 detail", () => {
    expect(
      isZipConflictDetail({
        code: "zip_conflict",
        conflicts: ["Alpha"],
        conflict_count: 1,
      }),
    ).toBe(true);
    expect(isZipConflictDetail({ code: "other", conflicts: [], conflict_count: 0 })).toBe(false);
    expect(isZipConflictDetail(null)).toBe(false);
  });
});