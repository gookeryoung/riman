/**
 * Unity 富文本 → 安全 HTML 子集（ADR 0007 D7）。
 *
 * 只放行 `b / i / u`、`<color>`、`<size>` 与换行；其余输入一律转义。
 * 描述来自第三方模组，任何「先拼 HTML 再过滤」的做法都不在这里出现。
 */

const MAX_INPUT = 200_000;

type SpanKind = "strong" | "em" | "u" | "color" | "size";

interface OpenTag {
  kind: SpanKind;
  tag: string;
}

const BRACKET_TAGS: Record<string, { kind: SpanKind; tag: string }> = {
  b: { kind: "strong", tag: "strong" },
  i: { kind: "em", tag: "em" },
  u: { kind: "u", tag: "u" },
};

const COLOR_NAME = /^[a-zA-Z]{3,20}$/;
const COLOR_HEX = /^#(?:[0-9a-fA-F]{3}|[0-9a-fA-F]{4}|[0-9a-fA-F]{6}|[0-9a-fA-F]{8})$/;

export function escapeHtml(text: string): string {
  return text
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;")
    .replace(/'/g, "&#39;");
}

function safeColor(value: string): string | null {
  const trimmed = value.trim();
  if (COLOR_HEX.test(trimmed)) return trimmed;
  if (COLOR_NAME.test(trimmed) && trimmed.toLowerCase() !== "expression") return trimmed;
  return null;
}

function safeSize(value: string): string | null {
  if (!/^\d{1,3}$/.test(value.trim())) return null;
  const px = Number.parseInt(value.trim(), 10);
  if (px < 8) return "8px";
  if (px > 72) return "72px";
  return `${px}px`;
}

function closeTo(stack: OpenTag[], kind: SpanKind, out: string[]): void {
  let index = -1;
  for (let i = stack.length - 1; i >= 0; i -= 1) {
    if (stack[i]?.kind === kind) {
      index = i;
      break;
    }
  }
  if (index < 0) return;
  // 关掉目标之上的所有标签，保证输出始终是良构 HTML。
  while (stack.length > index) {
    const tag = stack.pop();
    if (tag) out.push(`</${tag.tag}>`);
  }
}

export function unityRichTextToHtml(input: string): string {
  if (!input) return "";
  const source = input.length > MAX_INPUT ? input.slice(0, MAX_INPUT) : input;
  const out: string[] = [];
  const stack: OpenTag[] = [];

  let i = 0;
  while (i < source.length) {
    const rest = source.slice(i);
    const lower = rest.toLowerCase();

    // 图片不渲染也不留原始链接：Unity 的 [img] 在这里一律丢弃。
    if (lower.startsWith("[img]")) {
      const end = lower.indexOf("[/img]");
      i += end >= 0 ? end + 6 : 5;
      continue;
    }

    const bracket = /^\[(\/?)([a-zA-Z]+)\]/.exec(rest);
    if (bracket) {
      const closing = bracket[1] === "/";
      const name = (bracket[2] ?? "").toLowerCase();
      const spec = BRACKET_TAGS[name];
      if (spec) {
        if (closing) closeTo(stack, spec.kind, out);
        else {
          stack.push(spec);
          out.push(`<${spec.tag}>`);
        }
      } else if (name === "br" && !closing) {
        out.push("<br>");
      } else {
        out.push(escapeHtml(bracket[0]));
      }
      i += bracket[0].length;
      continue;
    }

    const colorOpen = /^<color=(?:"([^"]*)"|([^>]*))>/i.exec(rest);
    if (colorOpen) {
      const raw = colorOpen[1] ?? colorOpen[2] ?? "";
      const color = safeColor(raw);
      if (color) {
        stack.push({ kind: "color", tag: "span" });
        out.push(`<span style="color:${color}">`);
      } else {
        out.push(escapeHtml(colorOpen[0]));
      }
      i += colorOpen[0].length;
      continue;
    }

    if (/^<\/color>/i.test(rest)) {
      closeTo(stack, "color", out);
      i += 8;
      continue;
    }

    const sizeOpen = /^<size=(\d{1,3})\s*>/i.exec(rest);
    if (sizeOpen) {
      const size = safeSize(sizeOpen[1] ?? "");
      if (size) {
        stack.push({ kind: "size", tag: "span" });
        out.push(`<span style="font-size:${size};line-height:1.2">`);
      } else {
        out.push(escapeHtml(sizeOpen[0]));
      }
      i += sizeOpen[0].length;
      continue;
    }

    if (/^<\/size>/i.test(rest)) {
      closeTo(stack, "size", out);
      i += 7;
      continue;
    }

    // 普通文本：一直取到下一个可能是标签的位置。
    let next = i + 1;
    while (next < source.length && source[next] !== "[" && source[next] !== "<") next += 1;
    const text = source.slice(i, next).replace(/\r\n/g, "\n");
    out.push(
      text
        .split("\n")
        .map((line) => escapeHtml(line))
        .join("<br>"),
    );
    i = next;
  }

  while (stack.length > 0) {
    const tag = stack.pop();
    if (tag) out.push(`</${tag.tag}>`);
  }

  return out.join("");
}