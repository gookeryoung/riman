import { describe, expect, it } from "vitest";

import { escapeHtml, unityRichTextToHtml } from "./richtext";

describe("unityRichTextToHtml", () => {
  it("把 b/i/u 映射成强/斜/下划线，并支持嵌套", () => {
    expect(unityRichTextToHtml("[b]粗[/b] [i]斜[/i] [u]线[/u]")).toBe(
      "<strong>粗</strong> <em>斜</em> <u>线</u>",
    );
    expect(unityRichTextToHtml("[b][i]both[/i][/b]")).toBe("<strong><em>both</em></strong>");
  });

  it("颜色支持十六进制、命名色与带引号写法", () => {
    expect(unityRichTextToHtml('<color=#ff8800>橙</color>')).toBe(
      '<span style="color:#ff8800">橙</span>',
    );
    expect(unityRichTextToHtml('<color="red">红</color>')).toBe('<span style="color:red">红</span>');
  });

  it("非法颜色按文本转义，不进入 style", () => {
    const html = unityRichTextToHtml("<color=url(javascript:1)>x</color>");
    expect(html).not.toContain("style=");
    expect(html).toContain("&lt;color=url(javascript:1)&gt;");
  });

  it("字号被限制在 8–72px", () => {
    expect(unityRichTextToHtml("<size=24>字</size>")).toBe(
      '<span style="font-size:24px;line-height:1.2">字</span>',
    );
    expect(unityRichTextToHtml("<size=999>大</size>")).toContain("font-size:72px");
    expect(unityRichTextToHtml("<size=1>小</size>")).toContain("font-size:8px");
  });

  it("换行与 [br] 都变成 <br>", () => {
    expect(unityRichTextToHtml("a\nb")).toBe("a<br>b");
    expect(unityRichTextToHtml("a\r\nb[br]c")).toBe("a<br>b<br>c");
  });

  it("HTML 注入被转义", () => {
    expect(unityRichTextToHtml("<script>alert(1)</script>")).toBe(
      "&lt;script&gt;alert(1)&lt;/script&gt;",
    );
    expect(unityRichTextToHtml('<img src=x onerror="alert(1)">')).toBe(
      "&lt;img src=x onerror=&quot;alert(1)&quot;&gt;",
    );
  });

  it("Unity 的链接与图片标签不会被当作 HTML", () => {
    const html = unityRichTextToHtml("[url=javascript:alert(1)]点我[/url]");
    expect(html).not.toContain("<a");
    expect(html).toContain("[url=javascript:alert(1)]");
    expect(unityRichTextToHtml("前[img]http://x/y.png[/img]后")).toBe("前后");
  });

  it("未闭合标签自动闭合，错配标签按栈收口", () => {
    expect(unityRichTextToHtml("[b]没关")).toBe("<strong>没关</strong>");
    expect(unityRichTextToHtml("[b][i]x[/b]y")).toBe("<strong><em>x</em></strong>y");
    expect(unityRichTextToHtml("</b>孤立")).toBe("&lt;/b&gt;孤立");
    expect(unityRichTextToHtml("<b>不是 Unity 标签</b>")).toBe(
      "&lt;b&gt;不是 Unity 标签&lt;/b&gt;",
    );
  });

  it("孤立的 < 与方括号按文本保留", () => {
    expect(unityRichTextToHtml("a < b [c]")).toBe("a &lt; b [c]");
  });

  it("空输入返回空串", () => {
    expect(unityRichTextToHtml("")).toBe("");
  });

  it("超长输入被截断，不产生平方级输出", () => {
    const html = unityRichTextToHtml("x".repeat(300_000));
    expect(html.length).toBeLessThan(210_000);
  });
});

describe("escapeHtml", () => {
  it("五个字符都转义", () => {
    expect(escapeHtml(`&<>"'`)).toBe("&amp;&lt;&gt;&quot;&#39;");
  });
});