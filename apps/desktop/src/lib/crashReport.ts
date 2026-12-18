import type { CrashConfidence, CrashReport, CrashStatus } from "./types";

export type ReportLanguage = "zh" | "en";

const CONFIDENCE_LABELS: Record<ReportLanguage, Record<CrashConfidence, string>> = {
  zh: { high: "高", medium: "中", low: "低" },
  en: { high: "high", medium: "medium", low: "low" },
};

const STATUS_LABELS: Record<ReportLanguage, Record<CrashStatus, string>> = {
  zh: {
    ok: "已定位候选模组",
    no_errors: "日志中没有错误或异常",
    unattributed: "发现错误，但未能归因到已安装模组",
    unavailable: "未找到 Player.log",
  },
  en: {
    ok: "Candidate mods found",
    no_errors: "No errors or exceptions in the log",
    unattributed: "Errors found, but no installed mod matched",
    unavailable: "Player.log not found",
  },
};

export function crashStatusLabel(status: CrashStatus, lang: ReportLanguage): string {
  return STATUS_LABELS[lang][status];
}

export function crashConfidenceLabel(confidence: CrashConfidence, lang: ReportLanguage): string {
  return CONFIDENCE_LABELS[lang][confidence];
}

/** 按当前界面语言拼装可复制的纯文本报告（ADR 0038 D7）。 */
export function crashReportToText(report: CrashReport, lang: ReportLanguage): string {
  const zh = lang === "zh";
  const lines: string[] = [];
  lines.push(zh ? "riman 崩溃排查报告" : "riman crash report");
  lines.push(`${zh ? "状态" : "Status"}: ${STATUS_LABELS[lang][report.status]}`);
  if (report.available) {
    lines.push(
      zh
        ? `扫描字节: ${report.scanned_bytes} · 错误/异常行: ${report.error_lines}`
        : `Scanned bytes: ${report.scanned_bytes} · Error/exception lines: ${report.error_lines}`,
    );
    if (report.truncated) {
      lines.push(zh ? "仅分析日志末尾 8 MiB" : "Only the last 8 MiB of the log was analyzed");
    }
  }
  if (report.candidates.length > 0) {
    lines.push("");
    lines.push(zh ? `候选模组（${report.candidates.length}）` : `Candidate mods (${report.candidates.length})`);
    report.candidates.forEach((candidate, index) => {
      lines.push(
        `${index + 1}. ${candidate.name} (${candidate.package_id}) · ${
          zh ? "置信度" : "confidence"
        }: ${CONFIDENCE_LABELS[lang][candidate.confidence]} · ${zh ? "评分" : "score"}: ${
          candidate.score
        }`,
      );
      for (const evidence of candidate.evidence) {
        lines.push(`   L${evidence.line}: ${evidence.text}`);
      }
    });
  }
  if (report.recent_changes.backup_available) {
    const changes = report.recent_changes;
    lines.push("");
    lines.push(
      zh
        ? `最近变更（备份 ${changes.backup_id ?? "-"}）：新增 ${changes.added_count}，移除 ${changes.removed_count}`
        : `Recent changes (backup ${changes.backup_id ?? "-"}): ${changes.added_count} added, ${changes.removed_count} removed`,
    );
    if (changes.added.length > 0) {
      lines.push(
        `${zh ? "新增" : "Added"}: ${changes.added
          .map((item) => (item.name ? `${item.name} (${item.package_id})` : item.package_id))
          .join(", ")}`,
      );
    }
    if (changes.removed.length > 0) {
      lines.push(
        `${zh ? "移除" : "Removed"}: ${changes.removed
          .map((item) => `${item.name} (${item.package_id})`)
          .join(", ")}`,
      );
    }
  }
  if (report.latest_save.available) {
    const save = report.latest_save;
    lines.push("");
    lines.push(
      zh
        ? `与最新存档 ${save.save_id ?? "-"} 对照：新增 ${save.added_count}，移除 ${save.removed_count}`
        : `Compared with latest save ${save.save_id ?? "-"}: ${save.added_count} added, ${save.removed_count} removed`,
    );
    if (save.order_changed) {
      lines.push(zh ? "共有模组顺序与当前不同" : "Shared mods are in a different order than the current list");
    }
    if (save.added.length > 0) {
      lines.push(
        `${zh ? "新增" : "Added"}: ${save.added
          .map((item) => (item.name ? `${item.name} (${item.package_id})` : item.package_id))
          .join(", ")}`,
      );
    }
    if (save.removed.length > 0) {
      lines.push(
        `${zh ? "移除" : "Removed"}: ${save.removed
          .map((item) => `${item.name} (${item.package_id})`)
          .join(", ")}`,
      );
    }
  }
  return lines.join("\n");
}