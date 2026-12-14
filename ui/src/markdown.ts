/**
 * 轻量 Markdown 渲染器（预览面板的"渲染"视图用）。
 *
 * 为什么自己写：`marked` + `dompurify` 两个包加条约 60KB，
 * 而我们只需要 README / 笔记这类文档的常见语法。自己写的好处是
 * **全流程转义**——先 `esc()` 再套标签，原文里的 `<script>` 只会变成字面量，
 * 天然不可能 XSS，不需要再挂一个消毒库。
 *
 * 支持：标题、段落、粗体/斜体/删除线、行内代码、围栏代码块（带语法高亮）、
 * 有序/无序列表、引用、分割线、链接、图片、表格。
 * 不支持：原始 HTML（会被转义显示）、脚注、定义列表。
 */
import { esc, fenceLang, highlight } from "./syntax";

/** 属性值里只留安全字符，挡掉 `" onerror=` 这类注入；控制字符直接删掉 */
function escapeAttr(v: string): string {
  return v
    .replace(/[\u0000-\u001f\u007f]/g, "")
    .replace(/[<>"'`]/g, (c) => `&#${c.charCodeAt(0)};`);
}

/** 把 HTML 实体还原一次（与浏览器解码属性值的行为对齐），只用于 scheme 白名单判断 */
function decodeEntitiesOnce(v: string): string {
  return v
    .replace(/&#(\d+);/g, (_m, n: string) => String.fromCodePoint(Number(n)))
    .replace(/&#x([0-9a-f]+);/gi, (_m, n: string) => String.fromCodePoint(parseInt(n, 16)))
    .replace(/&amp;/g, "&")
    .replace(/&quot;/g, '"')
    .replace(/&lt;/g, "<")
    .replace(/&gt;/g, ">");
}

/**
 * 链接/图片地址白名单。
 *
 * 这里必须按**解码后**的真实协议判断：`esc()`/`escapeAttr()` 只做实体编码，
 * 浏览器会把它解回 `javascript:`，仅靠属性转义挡不住。
 * - 链接只允许 http/https/mailto；
 * - 图片只允许 http/https 与 base64 的 png/jpeg/gif/webp/bmp；
 * 其它一律不生成可点击/可加载标签（返回 null，由调用方退化成纯文本）。
 */
function safeUrl(raw: string, image: boolean): string | null {
  const decoded = decodeEntitiesOnce(raw).trim();
  if (!decoded) return null;
  // 浏览器会忽略 URL 里的制表/换行，`java\tscript:` 仍是 javascript:，先整体拒绝
  if (/[\u0000-\u001f\u007f]/.test(decoded)) return null;
  if (image) {
    const dataImage = /^data:image\/(?:png|jpe?g|gif|webp|bmp);base64,[a-z0-9+/=]+$/i;
    if (!/^https?:\/\//i.test(decoded) && !dataImage.test(decoded)) return null;
  } else if (!/^(?:https?:|mailto:)/i.test(decoded)) {
    return null;
  }
  return escapeAttr(raw);
}

/** 行内元素：**粗** *斜* ~~删~~ `code` [文字](链接) ![alt](图) */
function inline(src: string): string {
  let s = esc(src);

  // 行内代码先抽走，避免里面的 * _ 被当成强调
  const codes: string[] = [];
  s = s.replace(/`([^`]+)`/g, (_m, c: string) => {
    codes.push(c);
    return `\u0000${codes.length - 1}\u0000`;
  });

  // 图片要在链接之前，否则 ![]() 的前缀 ! 会被漏掉
  s = s.replace(
    /!\[([^\]]*)\]\(([^)\s]+)\)/g,
    (_m, alt: string, src2: string) => {
      const url = safeUrl(src2, true);
      return url
        ? `<img class="md-img" src="${url}" alt="${alt}" loading="lazy" />`
        : alt;
    }
  );
  s = s.replace(
    /\[([^\]]+)\]\(([^)\s]+)\)/g,
    (_m, text: string, href: string) => {
      const url = safeUrl(href, false);
      return url
        ? `<a class="md-link" href="${url}" rel="noreferrer">${text}</a>`
        : text;
    }
  );
  s = s.replace(/\*\*([^*]+)\*\*/g, "<strong>$1</strong>");
  s = s.replace(/(^|[^*])\*([^*\n]+)\*/g, "$1<em>$2</em>");
  s = s.replace(/~~([^~]+)~~/g, "<del>$1</del>");

  s = s.replace(/\u0000(\d+)\u0000/g, (_m, i: string) => `<code class="md-code">${codes[+i]}</code>`);
  return s;
}

const HR = /^\s*(?:-{3,}|\*{3,}|_{3,})\s*$/;
const UL = /^\s*[-*+]\s+(.*)$/;
const OL = /^\s*\d+[.)]\s+(.*)$/;
const H = /^(#{1,6})\s+(.*)$/;
const QUOTE = /^\s*>\s?(.*)$/;

export function renderMarkdown(src: string): string {
  const lines = src.replace(/\r\n?/g, "\n").split("\n");
  const out: string[] = [];
  let i = 0;

  /** 列表项的连续收集：同一层级连续的 UL/OL 合成一个 <ul>/<ol> */
  const listBlock = (ordered: boolean) => {
    const re = ordered ? OL : UL;
    const items: string[] = [];
    while (i < lines.length) {
      const m = lines[i].match(re);
      if (!m) break;
      items.push(`<li>${inline(m[1])}</li>`);
      i++;
    }
    out.push(`<${ordered ? "ol" : "ul"} class="md-list">${items.join("")}</${ordered ? "ol" : "ul"}>`);
  };

  while (i < lines.length) {
    const line = lines[i];

    // 围栏代码块
    const fence = line.match(/^\s*```(\S*)\s*$/);
    if (fence) {
      const tag = fence[1] ?? "";
      const body: string[] = [];
      i++;
      while (i < lines.length && !/^\s*```\s*$/.test(lines[i])) {
        body.push(lines[i]);
        i++;
      }
      i++; // 跳过闭合的 ```
      const lang = fenceLang(tag) ?? "text";
      out.push(
        `<pre class="md-pre"><code class="lang-${lang}">${highlight(
          body.join("\n"),
          lang
        )}</code></pre>`
      );
      continue;
    }

    if (!line.trim()) {
      i++;
      continue;
    }

    if (HR.test(line)) {
      out.push('<hr class="md-hr" />');
      i++;
      continue;
    }

    const h = line.match(H);
    if (h) {
      const lv = h[1].length;
      out.push(`<h${lv} class="md-h">${inline(h[2])}</h${lv}>`);
      i++;
      continue;
    }

    // 表格：本行含 |，下一行是 |---| 分隔
    if (line.includes("|") && /^\s*\|?[\s:-]*\|[\s:|-]*$/.test(lines[i + 1] ?? "")) {
      const cells = (l: string) =>
        l
          .trim()
          .replace(/^\||\|$/g, "")
          .split("|")
          .map((c) => c.trim());
      const head = cells(line);
      i += 2;
      const rows: string[][] = [];
      while (i < lines.length && lines[i].includes("|") && lines[i].trim()) {
        rows.push(cells(lines[i]));
        i++;
      }
      out.push(
        `<table class="md-table"><thead><tr>${head
          .map((c) => `<th>${inline(c)}</th>`)
          .join("")}</tr></thead><tbody>${rows
          .map((r) => `<tr>${r.map((c) => `<td>${inline(c)}</td>`).join("")}</tr>`)
          .join("")}</tbody></table>`
      );
      continue;
    }

    if (QUOTE.test(line)) {
      const buf: string[] = [];
      while (i < lines.length && QUOTE.test(lines[i])) {
        buf.push(lines[i].match(QUOTE)![1]);
        i++;
      }
      out.push(`<blockquote class="md-quote">${inline(buf.join(" "))}</blockquote>`);
      continue;
    }

    if (UL.test(line)) {
      listBlock(false);
      continue;
    }
    if (OL.test(line)) {
      listBlock(true);
      continue;
    }

    // 普通段落：连续非空行合并
    const buf: string[] = [];
    while (
      i < lines.length &&
      lines[i].trim() &&
      !/^\s*```/.test(lines[i]) &&
      !H.test(lines[i]) &&
      !UL.test(lines[i]) &&
      !OL.test(lines[i]) &&
      !QUOTE.test(lines[i]) &&
      !HR.test(lines[i])
    ) {
      buf.push(lines[i]);
      i++;
    }
    out.push(`<p class="md-p">${inline(buf.join(" "))}</p>`);
  }

  return out.join("\n");
}