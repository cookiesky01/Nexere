/**
 * 语法高亮引擎（零依赖）。
 *
 * 为什么不用 highlight.js / Prism：
 * - 它们动辄 30–120KB（压缩后也不小），而我们只做"预览"，不需要 200 种语言；
 * - 这里要的是**稳**：任何怪字符都不能让整块文本渲染崩掉，也不能把内容改坏。
 *
 * 做法是单趟字符扫描（不是反复 replace），所以字符串里的 `#` 不会被当成
 * shell 注释，正则字面量里的引号也不会把后面整段吞掉。
 *
 * 输出的 HTML 已经转义，调用方直接 `dangerouslySetInnerHTML` 即可。
 *
 * token 色彩分工（对应 styles.css 的 .tk-*）：
 *   k 关键字   s 字符串   c 注释   n 数字   f 函数/调用
 *   l 字面量   p 括号     h 标题   b 粗体   a 键名/属性
 *   t 类型/标签/选择器   o 操作符   v 变量   r 正则   g 日志级别
 */

export type Lang =
  | "shell"
  | "js"
  | "ts"
  | "json"
  | "python"
  | "rust"
  | "go"
  | "java"
  | "c"
  | "yaml"
  | "toml"
  | "ini"
  | "env"
  | "sql"
  | "xml"
  | "css"
  | "markdown"
  | "dockerfile"
  | "nginx"
  | "conf"
  | "log"
  | "diff"
  | "text";

interface Rules {
  /** 行注释前缀，例如 ["#"] 或 ["//"] */
  line?: string[];
  /** 块注释的起止标记 */
  block?: [string, string];
  /** 字符串定界符 */
  quotes?: string[];
  /** 是否支持三引号（Python） */
  triple?: string[];
  keywords?: string[];
  /** true/false/null 这类字面量 */
  literals?: string[];
  /** 首字母大写的标识符按「类型」染色（Java/C/Rust/TS 常见） */
  types?: boolean;
  /** 键名策略：`{"k": v}` 的字符串键、`k: v` 的裸键、`k = v` 的赋值键 */
  keys?: "json" | "colon" | "assign" | false;
  /** $VAR / ${VAR} */
  vars?: boolean;
  /** --flag 形式的命令行参数 */
  flags?: boolean;
  /** 操作符字符集（默认一段通用集合，给空串可关闭） */
  ops?: string;
  /** 识别 --- 开头的 YAML 文档分隔线 */
  frontmatter?: boolean;
}

/** 各语言共用的操作符字符，注意不要包含引号、括号、逗号。 */
const OPS = "=+-*/%<>!&|^~?:";

const SH_KW = (
  "if then else elif fi for while until do done case esac in function return local " +
  "export readonly declare unset shift source exit break continue eval exec " +
  "set trap alias unalias test let"
).split(" ");

const JS_KW = (
  "const let var function return if else for while do switch case break continue " +
  "class extends new this super typeof instanceof in of delete void await async " +
  "yield try catch finally throw import export from default as static get set"
).split(" ");

const TS_KW = [
  ...JS_KW,
  ..."interface type enum namespace declare public private protected readonly abstract keyof infer satisfies implements".split(
    " "
  ),
];

const LANGS: Record<Lang, Rules> = {
  shell: {
    line: ["#"],
    quotes: ['"', "'"],
    keywords: SH_KW,
    literals: ["true", "false"],
    vars: true,
    flags: true,
  },
  js: {
    line: ["//"],
    block: ["/*", "*/"],
    quotes: ["'", '"', "`"],
    keywords: JS_KW,
    literals: ["true", "false", "null", "undefined", "NaN"],
    keys: "colon",
    ops: OPS,
  },
  ts: {
    line: ["//"],
    block: ["/*", "*/"],
    quotes: ["'", '"', "`"],
    keywords: TS_KW,
    literals: ["true", "false", "null", "undefined", "NaN"],
    types: true,
    keys: "colon",
    ops: OPS,
  },
  json: {
    quotes: ['"'],
    literals: ["true", "false", "null"],
    keys: "json",
    ops: "",
  },
  python: {
    line: ["#"],
    quotes: ['"', "'"],
    triple: ['"""', "'''"],
    keywords: (
      "def class return if elif else for while break continue import from as with " +
      "try except finally raise yield lambda pass global nonlocal assert del in is " +
      "not and or None True False async await match case"
    ).split(" "),
    literals: ["True", "False", "None", "self", "cls"],
    types: true,
    keys: "assign",
    ops: OPS,
  },
  rust: {
    line: ["//"],
    block: ["/*", "*/"],
    quotes: ['"'],
    keywords: (
      "fn let mut pub use mod impl struct enum trait match if else for while loop " +
      "return break continue const static unsafe where as dyn ref move async await " +
      "self Self super crate type in extern"
    ).split(" "),
    literals: ["true", "false", "None", "Some", "Ok", "Err"],
    types: true,
    ops: OPS,
  },
  go: {
    line: ["//"],
    block: ["/*", "*/"],
    quotes: ['"', "`"],
    keywords: (
      "func package import var const type struct interface map chan go select case " +
      "switch default if else for range return break continue defer fallthrough " +
      "goto nil true false iota"
    ).split(" "),
    literals: ["nil", "true", "false", "iota"],
    types: true,
    keys: "colon",
    ops: OPS,
  },
  java: {
    line: ["//"],
    block: ["/*", "*/"],
    quotes: ['"', "'"],
    keywords: (
      "public private protected class interface enum extends implements new return " +
      "if else for while do switch case break continue try catch finally throw throws " +
      "import package static final void abstract synchronized instanceof this super " +
      "int long double float boolean char byte short String var record"
    ).split(" "),
    literals: ["true", "false", "null"],
    types: true,
    ops: OPS,
  },
  c: {
    line: ["//"],
    block: ["/*", "*/"],
    quotes: ['"', "'"],
    keywords: (
      "int long short char float double void unsigned signed struct union enum typedef " +
      "static const return if else for while do switch case break continue goto sizeof " +
      "extern volatile register inline"
    ).split(" "),
    literals: ["NULL", "true", "false"],
    ops: OPS,
  },
  yaml: {
    line: ["#"],
    quotes: ['"', "'"],
    literals: ["true", "false", "null", "yes", "no", "on", "off", "~"],
    keys: "colon",
    frontmatter: true,
    ops: "",
  },
  toml: {
    line: ["#"],
    quotes: ['"', "'"],
    literals: ["true", "false"],
    keys: "assign",
    types: true,
    ops: "",
  },
  ini: {
    line: ["#", ";"],
    quotes: ['"', "'"],
    literals: ["true", "false", "yes", "no", "on", "off"],
    keys: "assign",
    ops: "",
  },
  env: {
    line: ["#"],
    quotes: ['"', "'"],
    keys: "assign",
    vars: true,
    literals: ["true", "false"],
    ops: "",
  },
  sql: {
    line: ["--"],
    block: ["/*", "*/"],
    quotes: ["'", '"'],
    keywords: (
      "select from where insert into values update set delete create table drop " +
      "alter add index primary key foreign references join left right inner outer " +
      "on group by order having limit offset as and or not null is distinct union " +
      "all case when then else end exists between like count sum avg min max " +
      "begin commit rollback transaction grant revoke"
    ).split(" "),
    literals: ["null", "true", "false"],
    types: true,
    ops: OPS,
  },
  xml: {
    block: ["<!--", "-->"],
    quotes: ['"', "'"],
  },
  css: {
    block: ["/*", "*/"],
    quotes: ['"', "'"],
  },
  markdown: {
    line: [],
    quotes: [],
  },
  dockerfile: {
    line: ["#"],
    quotes: ['"', "'"],
    keywords: (
      "FROM RUN CMD LABEL EXPOSE ENV ADD COPY ENTRYPOINT VOLUME USER WORKDIR ARG " +
      "ONBUILD STOPSIGNAL HEALTHCHECK SHELL AS"
    ).split(" "),
    vars: true,
    ops: "",
  },
  nginx: {
    line: ["#"],
    quotes: ['"', "'"],
    // nginx 的"关键字"其实是指令名，染色后整段配置立刻有结构感
    keywords: (
      "server location upstream http events stream worker_processes worker_connections " +
      "listen server_name root index proxy_pass proxy_set_header proxy_redirect " +
      "proxy_http_version upstream sendfile keepalive_timeout types default_type " +
      "include ssl_certificate ssl_certificate_key ssl_protocols ssl_ciphers " +
      "gzip gzip_types client_max_body_size access_log error_log rewrite return " +
      "try_files expires add_header limit_req zone resolver geo map if set " +
      "auth_basic deny allow proxy_buffering proxy_cache fastcgi_pass real_ip_header " +
      "set_real_ip_from log_format access_log upstream_timeout"
    ).split(" "),
    literals: ["on", "off", "true", "false"],
    vars: true,
    ops: "",
  },
  conf: {
    line: ["#", ";"],
    quotes: ['"', "'"],
    keys: "assign",
    literals: ["true", "false", "yes", "no", "on", "off"],
    vars: true,
    ops: "",
  },
  log: {
    line: [],
    quotes: ['"', "'"],
    ops: "",
  },
  diff: {
    line: [],
    quotes: [],
  },
  text: {},
};

/** 扩展名 → 语言。认不出来的一律当纯文本，不猜。 */
export function langOf(file: string): Lang {
  const base = file.split(/[\\/]/).pop()!.toLowerCase();
  const ext = base.includes(".") ? base.slice(base.lastIndexOf(".") + 1) : "";

  // 先认没有扩展名、但文件名本身就是约定的那些
  if (base === "dockerfile" || base.startsWith("dockerfile.")) return "dockerfile";
  if (base === "makefile" || base === "gnumakefile") return "shell";
  if (base === ".bashrc" || base === ".zshrc" || base === ".profile") return "shell";
  if (base === ".env" || base.startsWith(".env.")) return "env";
  if (base === ".gitignore" || base === ".dockerignore" || base === ".npmrc") return "conf";
  if (base === "nginx.conf" || base.endsWith(".nginx")) return "nginx";
  if (/\.(log|out|err|access)$/i.test(base)) return "log";
  if (base === "go.mod" || base === "go.sum") return "conf";

  switch (ext) {
    case "sh":
    case "bash":
    case "zsh":
    case "fish":
      return "shell";
    case "js":
    case "jsx":
    case "mjs":
    case "cjs":
      return "js";
    case "ts":
    case "tsx":
      return "ts";
    case "json":
    case "jsonc":
      return "json";
    case "py":
      return "python";
    case "rs":
      return "rust";
    case "go":
      return "go";
    case "java":
    case "kt":
      return "java";
    case "c":
    case "h":
    case "cc":
    case "cpp":
    case "hpp":
      return "c";
    case "yml":
    case "yaml":
      return "yaml";
    case "toml":
      return "toml";
    case "ini":
    case "cfg":
      return "ini";
    case "env":
      return "env";
    case "conf":
      return "conf";
    case "nginx":
      return "nginx";
    case "sql":
      return "sql";
    case "xml":
    case "html":
    case "htm":
    case "svg":
    case "vue":
      return "xml";
    case "css":
    case "scss":
    case "less":
      return "css";
    case "md":
    case "markdown":
      return "markdown";
    case "diff":
    case "patch":
      return "diff";
    default:
      return "text";
  }
}

/** 给预览面板显示用的人类可读语言名。 */
export function langLabel(lang: Lang): string {
  const map: Record<Lang, string> = {
    shell: "Shell",
    js: "JavaScript",
    ts: "TypeScript",
    json: "JSON",
    python: "Python",
    rust: "Rust",
    go: "Go",
    java: "Java",
    c: "C / C++",
    yaml: "YAML",
    toml: "TOML",
    ini: "INI",
    env: "ENV",
    sql: "SQL",
    xml: "HTML / XML",
    css: "CSS",
    markdown: "Markdown",
    dockerfile: "Dockerfile",
    nginx: "nginx",
    conf: "配置",
    log: "日志",
    diff: "Diff",
    text: "纯文本",
  };
  return map[lang] ?? "纯文本";
}

/** HTML 转义。所有输出都必须过这一道，否则文件里有个 `<` 就整页崩。 */
export function esc(s: string): string {
  return s
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;");
}

function span(cls: string, text: string): string {
  return `<span class="tk-${cls}">${esc(text)}</span>`;
}

const isIdentStart = (c: string) => /[A-Za-z_$]/.test(c);
const isIdent = (c: string) => /[A-Za-z0-9_$]/.test(c);
const isDigit = (c: string) => c >= "0" && c <= "9";

/** 跳过空白看下一个非空白字符，用于判断 `key:` / `key =` 这类结构。 */
function nextNonSpace(code: string, from: number): string {
  let j = from;
  while (j < code.length && (code[j] === " " || code[j] === "\t")) j++;
  return code[j] ?? "";
}

/**
 * 通用扫描器（编程语言 / 配置 / 日志都走这里）。
 *
 * 单趟扫描的代价是要手写一点状态机，好处是不会出现「替换完注释再替换字符串，
 * 结果把注释里的引号当成字符串开头」这种经典 bug。
 */
function scan(code: string, rule: Rules): string {
  const kw = new Set(rule.keywords ?? []);
  const lit = new Set(rule.literals ?? []);
  const quotes = rule.quotes ?? [];
  const lineMarks = (rule.line ?? []).slice().sort((a, b) => b.length - a.length);
  const triple = rule.triple ?? [];
  const ops = rule.ops ?? "";
  const keys = rule.keys ?? false;

  const out: string[] = [];
  let i = 0;
  const n = code.length;

  // 上一个非空白 token 是不是 `.`：用来把 `foo.bar` 里的 bar 当属性而不是关键字
  let afterDot = false;

  while (i < n) {
    const c = code[i];

    // 块注释
    if (rule.block && code.startsWith(rule.block[0], i)) {
      const end = code.indexOf(rule.block[1], i + rule.block[0].length);
      const stop = end < 0 ? n : end + rule.block[1].length;
      out.push(span("c", code.slice(i, stop)));
      i = stop;
      afterDot = false;
      continue;
    }

    // 行注释
    let matchedLine = false;
    for (const mark of lineMarks) {
      if (code.startsWith(mark, i)) {
        // `#!/usr/bin/env bash` 也算注释，视觉上对
        const nl = code.indexOf("\n", i);
        const stop = nl < 0 ? n : nl;
        out.push(span("c", code.slice(i, stop)));
        i = stop;
        matchedLine = true;
        break;
      }
    }
    if (matchedLine) {
      afterDot = false;
      continue;
    }

    // 三引号字符串（Python docstring）
    let matchedTriple = false;
    for (const q of triple) {
      if (code.startsWith(q, i)) {
        const end = code.indexOf(q, i + q.length);
        const stop = end < 0 ? n : end + q.length;
        out.push(span("s", code.slice(i, stop)));
        i = stop;
        matchedTriple = true;
        break;
      }
    }
    if (matchedTriple) {
      afterDot = false;
      continue;
    }

    // 普通字符串
    if (quotes.includes(c)) {
      let j = i + 1;
      while (j < n) {
        if (code[j] === "\\") {
          j += 2;
          continue;
        }
        // 单行字符串遇到换行就断，避免一个没闭合的引号把后面全吃掉
        if (code[j] === "\n" && c !== "`") break;
        if (code[j] === c) {
          j++;
          break;
        }
        j++;
      }
      const stop = Math.min(j, n);
      const text = code.slice(i, stop);
      // JSON 的 `"key":` 把键名单独染色，结构一眼就出来
      if (keys === "json" && nextNonSpace(code, stop) === ":") out.push(span("a", text));
      else out.push(span("s", text));
      i = stop;
      afterDot = false;
      continue;
    }

    // 变量 $VAR / ${VAR}（shell / nginx / conf 用）
    if (rule.vars && c === "$") {
      if (code[i + 1] === "{") {
        const end = code.indexOf("}", i);
        const stop = end < 0 ? n : end + 1;
        out.push(span("v", code.slice(i, stop)));
        i = stop;
      } else {
        let j = i + 1;
        while (j < n && /[A-Za-z0-9_?$#@*!-]/.test(code[j])) j++;
        if (j === i + 1) {
          out.push(esc("$"));
          i++;
        } else {
          out.push(span("v", code.slice(i, j)));
          i = j;
        }
      }
      afterDot = false;
      continue;
    }

    // 数字（含 0x 十六进制、小数点、下划线分隔）
    if (isDigit(c) || (c === "." && isDigit(code[i + 1] ?? ""))) {
      let j = i;
      while (j < n && /[0-9a-fA-FxXoObB._]/.test(code[j])) j++;
      // 别把 `1.2.3` 里的版本号后半个点吞掉
      while (j > i && code[j - 1] === ".") j--;
      out.push(span("n", code.slice(i, j)));
      i = j;
      afterDot = false;
      continue;
    }

    // 标识符
    if (isIdentStart(c)) {
      let j = i;
      while (j < n && isIdent(code[j])) j++;
      const word = code.slice(i, j);
      const next = code[j];
      const prevNonSpace = code.slice(0, i).trimEnd().slice(-1);

      if (!afterDot && kw.has(word)) out.push(span("k", word));
      else if (!afterDot && lit.has(word)) out.push(span("l", word));
      // `foo(` 视为函数调用；`--flag` 里的 flag 不染色
      else if (next === "(" && prevNonSpace !== "-") out.push(span("f", word));
      // `key:` / `key =` 作为键名
      else if (
        !afterDot &&
        ((keys === "colon" && nextNonSpace(code, j) === ":") ||
          (keys === "assign" && nextNonSpace(code, j) === "="))
      )
        out.push(span("a", word));
      // 首字母大写当类型（Foo、HTTPServer），但排除全大写常量
      else if (rule.types && /^[A-Z][a-z0-9]/.test(word)) out.push(span("t", word));
      else out.push(esc(word));

      afterDot = next === ".";
      i = j;
      continue;
    }

    // 操作符：连续的操作符合成一个 span，`=>` / `==` 不会被拆开
    if (ops && ops.includes(c)) {
      let j = i;
      while (j < n && ops.includes(code[j])) j++;
      out.push(span("o", code.slice(i, j)));
      i = j;
      afterDot = false;
      continue;
    }

    // 标点里的括号单独淡一点，让结构更清楚
    if (c === "{" || c === "}" || c === "[" || c === "]" || c === "(" || c === ")") {
      out.push(`<span class="tk-p">${esc(c)}</span>`);
      afterDot = false;
      i++;
      continue;
    }

    out.push(esc(c));
    if (c !== " " && c !== "\t") afterDot = false;
    i++;
  }

  return out.join("");
}

/**
 * HTML / XML：标签名、属性名、属性值分开染色。
 * 不用通用扫描器是因为 `<div class="x">` 里 `div` 后面不是 `(` 也不是 `:`，
 * 通用规则会给它一个平淡的颜色，读起来没有层次。
 */
function scanMarkup(src: string): string {
  const out: string[] = [];
  let i = 0;
  const n = src.length;

  while (i < n) {
    // 注释
    if (src.startsWith("<!--", i)) {
      const end = src.indexOf("-->", i + 4);
      const stop = end < 0 ? n : end + 3;
      out.push(span("c", src.slice(i, stop)));
      i = stop;
      continue;
    }
    // CDATA / DOCTYPE
    if (src.startsWith("<![CDATA[", i)) {
      const end = src.indexOf("]]>", i);
      const stop = end < 0 ? n : end + 3;
      out.push(span("s", src.slice(i, stop)));
      i = stop;
      continue;
    }
    if (src[i] === "<") {
      // 整个标签一次吃掉，内部再细分
      let j = i + 1;
      let quote: string | null = null;
      while (j < n) {
        const ch = src[j];
        if (quote) {
          if (ch === quote) quote = null;
        } else if (ch === '"' || ch === "'") {
          quote = ch;
        } else if (ch === ">") {
          j++;
          break;
        }
        j++;
      }
      out.push(renderTag(src.slice(i, j)));
      i = j;
      continue;
    }
    // 文本节点：只处理实体与 `{{ }}` 插值
    if (src[i] === "&") {
      const m = /^&[#\w]+;/.exec(src.slice(i, i + 12));
      if (m) {
        out.push(span("l", m[0]));
        i += m[0].length;
        continue;
      }
    }
    out.push(esc(src[i]));
    i++;
  }
  return out.join("");

  /** `<tag attr="v" attr2='v2'>` → 分段染色 */
  function renderTag(raw: string): string {
    const m = /^<([/!?]?)([A-Za-z][\w:.-]*)?/.exec(raw);
    if (!m) return esc(raw);
    const [head, prefix, name] = m;
    let rest = raw.slice(head.length);
    let html = esc(`<${prefix}`);
    if (name) html += span("t", name);

    // 属性区：名字 + 等号 + 引号值
    const attrRe = /^(\s+)([A-Za-z_:@][\w:.-]*)(\s*=\s*)?("[^"]*"|'[^']*')?/;
    while (rest.length > 0) {
      if (rest === ">" || rest === "/>") {
        html += esc(rest);
        rest = "";
        break;
      }
      const am = attrRe.exec(rest);
      if (!am) {
        html += esc(rest);
        break;
      }
      html += esc(am[1]);
      html += span("a", am[2]);
      if (am[3]) html += esc(am[3]);
      if (am[4]) html += span("s", am[4]);
      rest = rest.slice(am[0].length);
    }
    return html;
  }
}

/**
 * CSS：选择器、属性名、值分三层。
 * 判断"当前在选择器区还是声明区"靠花括号深度，简单但够准。
 */
function scanCss(src: string): string {
  const out: string[] = [];
  let i = 0;
  const n = src.length;
  let depth = 0;

  while (i < n) {
    if (src.startsWith("/*", i)) {
      const end = src.indexOf("*/", i + 2);
      const stop = end < 0 ? n : end + 2;
      out.push(span("c", src.slice(i, stop)));
      i = stop;
      continue;
    }
    const c = src[i];
    if (src.startsWith("@", i)) {
      let j = i + 1;
      while (j < n && /[\w-]/.test(src[j])) j++;
      out.push(span("k", src.slice(i, j)));
      i = j;
      continue;
    }
    if (c === "{") {
      depth++;
      out.push(`<span class="tk-p">{</span>`);
      i++;
      continue;
    }
    if (c === "}") {
      depth = Math.max(0, depth - 1);
      out.push(`<span class="tk-p">}</span>`);
      i++;
      continue;
    }
    if (c === '"' || c === "'") {
      let j = i + 1;
      while (j < n && src[j] !== c && src[j] !== "\n") j++;
      out.push(span("s", src.slice(i, Math.min(j + 1, n))));
      i = Math.min(j + 1, n);
      continue;
    }
    if (c === "#" && depth === 0) {
      // #id 选择器
      let j = i + 1;
      while (j < n && /[\w-]/.test(src[j])) j++;
      out.push(span("t", src.slice(i, j)));
      i = j;
      continue;
    }
    if (c === "." && depth === 0 && /[A-Za-z_-]/.test(src[i + 1] ?? "")) {
      let j = i + 1;
      while (j < n && /[\w-]/.test(src[j])) j++;
      out.push(span("t", src.slice(i, j)));
      i = j;
      continue;
    }
    if (depth > 0 && /[A-Za-z-]/.test(c)) {
      let j = i;
      while (j < n && /[\w-]/.test(src[j])) j++;
      // 属性名：后面（跳过空白）是冒号
      if (nextNonSpace(src, j) === ":") out.push(span("a", src.slice(i, j)));
      else out.push(esc(src.slice(i, j)));
      i = j;
      continue;
    }
    if (isDigit(c) || (c === "#" && /[0-9a-fA-F]/.test(src[i + 1] ?? ""))) {
      let j = i;
      while (j < n && /[0-9a-fA-FxX%.]/.test(src[j])) j++;
      // 把单位一起吃掉：12px / 1.5rem / 100% / 50vh
      while (j < n && /[a-z%]/.test(src[j])) j++;
      out.push(span("n", src.slice(i, j)));
      i = j;
      continue;
    }
    if (isIdentStart(c)) {
      let j = i;
      while (j < n && /[\w-]/.test(src[j])) j++;
      const word = src.slice(i, j);
      if (depth === 0) out.push(span("t", word));
      else if (/^(url|rgba?|hsla?|calc|var|linear-gradient|radial-gradient|translate|scale|rotate|rgb)$/.test(word))
        out.push(span("f", word));
      else if (/^(important|inherit|initial|unset|none|auto|flex|grid|block|inline|absolute|relative|fixed|sticky|bold|center)$/.test(word))
        out.push(span("k", word));
      else out.push(esc(word));
      i = j;
      continue;
    }
    out.push(esc(c));
    i++;
  }
  return out.join("");
}

/**
 * 日志：运维盯日志的时间比盯代码多，所以单独一套。
 * 时间戳淡、级别上色、IP / 路径 / 数字各自可辨，扫一眼就能定位。
 */
function scanLog(src: string): string {
  const LEVEL: Record<string, string> = {
    TRACE: "l",
    DEBUG: "l",
    INFO: "f",
    NOTICE: "f",
    WARN: "h",
    WARNING: "h",
    ERROR: "k",
    ERR: "k",
    FATAL: "k",
    CRITICAL: "k",
    PANIC: "k",
  };
  return src
    .split("\n")
    .map((line) => {
      let html = esc(line);
      // 时间戳：2026-12-13 09:12:04 / 09:12:04.123 / [13/Dec/2026:09:12:04 +0800]
      html = html.replace(
        /^(\[?\d{2,4}[-/:]\d{2}[-/:]\d{2,4}(?:[ T]\d{2}:\d{2}:\d{2}(?:[.,]\d+)?)?(?: [+-]\d{4})?\]?)/,
        (m) => `<span class="tk-c">${m}</span>`
      );
      html = html.replace(
        /\b(\d{1,3}(?:\.\d{1,3}){3})(:\d+)?\b/g,
        (_m, ip, port) => `<span class="tk-n">${ip}</span>${port ? `<span class="tk-c">${port}</span>` : ""}`
      );
      html = html.replace(
        /\b(TRACE|DEBUG|INFO|NOTICE|WARN|WARNING|ERROR|ERR|FATAL|CRITICAL|PANIC)\b/g,
        (m) => `<span class="tk-${LEVEL[m] ?? "l"}">${m}</span>`
      );
      // 5xx / 4xx 状态码
      html = html.replace(/\b([45]\d{2})\b/g, (m) => `<span class="tk-h">${m}</span>`);
      // 绝对路径
      html = html.replace(
        /(^|[\s"'(])(\/[\w./-]{2,})/g,
        (_m, pre, p) => `${pre}<span class="tk-s">${p}</span>`
      );
      return html;
    })
    .join("\n");
}

/** diff：只看 + / - / @@ 三种行，别的都不动。 */
function scanDiff(src: string): string {
  return src
    .split("\n")
    .map((line) => {
      if (/^(\+\+\+|---)/.test(line)) return span("c", line);
      if (/^@@/.test(line)) return span("l", line);
      if (line.startsWith("+")) return span("add", line);
      if (line.startsWith("-")) return span("del", line);
      return esc(line);
    })
    .join("\n");
}

/** 围栏语言标记 → 内部语言。`bash` / `yml` / `console` 这些别名太常见了。 */
const FENCE_ALIAS: Record<string, Lang> = {
  bash: "shell",
  sh: "shell",
  zsh: "shell",
  shell: "shell",
  console: "shell",
  "shell-session": "shell",
  js: "js",
  javascript: "js",
  jsx: "js",
  mjs: "js",
  ts: "ts",
  typescript: "ts",
  tsx: "ts",
  py: "python",
  python: "python",
  rs: "rust",
  rust: "rust",
  go: "go",
  golang: "go",
  java: "java",
  kt: "java",
  c: "c",
  cpp: "c",
  "c++": "c",
  yml: "yaml",
  yaml: "yaml",
  toml: "toml",
  ini: "ini",
  env: "env",
  dotenv: "env",
  json: "json",
  jsonc: "json",
  sql: "sql",
  html: "xml",
  xml: "xml",
  vue: "xml",
  css: "css",
  scss: "css",
  md: "markdown",
  markdown: "markdown",
  nginx: "nginx",
  conf: "conf",
  docker: "dockerfile",
  dockerfile: "dockerfile",
  diff: "diff",
  patch: "diff",
  log: "log",
};

/** 围栏里写的语言名 → 我们的 Lang；认不出返回 null（按纯文本渲染）。 */
export function fenceLang(tag: string): Lang | null {
  const k = tag.trim().toLowerCase().split(/[\s{]/)[0];
  if (!k) return null;
  return FENCE_ALIAS[k] ?? (LANGS[k as Lang] ? (k as Lang) : null);
}

/** 行内标记：`code`、**bold**、[text](url)。先转义再替换，避免注入。 */
function inlineMd(raw: string): string {
  return esc(raw)
    .replace(/`([^`]+)`/g, (_m, code) => `<span class="tk-s">${code}</span>`)
    .replace(/\*\*([^*]+)\*\*/g, (_m, b) => `<span class="tk-b">${b}</span>`)
    .replace(
      /(\[[^\]]+\])\(([^)]+)\)/g,
      (_m, t, u) => `<span class="tk-f">${t}</span><span class="tk-c">(${u})</span>`
    );
}

/**
 * Markdown 单独处理：它不是编程语言，套通用状态机会把整篇正文染色。
 *
 * 只做几件真正提升可读性的事：标题、引用、列表符、行内代码、粗体、链接，
 * 以及**围栏代码块按标注的语言真的去高亮**——这是预览里最实用的一条。
 */
function highlightMarkdown(src: string): string {
  const lines = src.split("\n");
  const out: string[] = [];
  let fenceTag: string | null = null;
  let fenceBuf: string[] = [];

  const flushFence = () => {
    if (fenceBuf.length === 0) return;
    const tag = fenceTag ?? "";
    const body = fenceBuf.join("\n");
    const lang = fenceLang(tag);
    out.push(lang ? highlight(body, lang) : esc(body));
    fenceBuf = [];
  };

  for (const line of lines) {
    const fence = /^\s*```(\S*)/.exec(line);
    if (fence) {
      if (fenceTag === null) {
        fenceTag = fence[1] || "";
        out.push(`<span class="tk-c">${esc(line)}</span>`);
      } else {
        flushFence();
        fenceTag = null;
        out.push(`<span class="tk-c">${esc(line)}</span>`);
      }
      continue;
    }
    if (fenceTag !== null) {
      fenceBuf.push(line);
      continue;
    }
    if (/^#{1,6}\s/.test(line)) {
      out.push(`<span class="tk-h">${esc(line)}</span>`);
      continue;
    }
    // 引用：整行淡色，但行内的 `code` / **粗体** 仍然生效
    const quote = /^(\s*>\s?)(.*)$/.exec(line);
    if (quote) {
      out.push(
        `<span class="tk-q">${esc(quote[1])}${inlineMd(quote[2])}</span>`
      );
      continue;
    }
    if (/^\s*([-*+]|\d+\.)\s/.test(line)) {
      const lm = /^(\s*)([-*+]|\d+\.)(\s)(.*)$/.exec(line);
      out.push(
        lm
          ? `${esc(lm[1])}<span class="tk-k">${esc(lm[2])}</span>${esc(lm[3])}${inlineMd(lm[4])}`
          : inlineMd(line)
      );
      continue;
    }
    // 表格分隔行
    if (/^\s*\|?[\s:|-]+\|[\s:|-]*$/.test(line) && line.includes("-")) {
      out.push(`<span class="tk-c">${esc(line)}</span>`);
      continue;
    }
    // 表格行：竖线画淡，单元格内容照常
    if (/^\s*\|.*\|\s*$/.test(line)) {
      out.push(`<span class="tk-q">${inlineMd(line)}</span>`);
      continue;
    }
    out.push(inlineMd(line));
  }
  // 文件末尾没闭合的围栏也要把内容渲染出来
  flushFence();
  return out.join("\n");
}

/**
 * 把源码切成带 class 的 HTML。
 */
export function highlight(code: string, lang: Lang): string {
  switch (lang) {
    case "text":
      return esc(code);
    case "markdown":
      return highlightMarkdown(code);
    case "xml":
      return scanMarkup(code);
    case "css":
      return scanCss(code);
    case "log":
      return scanLog(code);
    case "diff":
      return scanDiff(code);
    default:
      return scan(code, LANGS[lang] ?? {});
  }
}

/**
 * 给超长文本做截断，但按行截断（不要把一个 UTF-8 字符切成两半）。
 */
export function capLines(code: string, maxLines = 3000): { text: string; cut: boolean } {
  const lines = code.split("\n");
  if (lines.length <= maxLines) return { text: code, cut: false };
  return { text: lines.slice(0, maxLines).join("\n"), cut: true };
}