// `npm run lint`'s colour check: no literal colour (hex, rgb() / hsl() and the other colour functions, a named colour) in
// app/ui/src's CSS or TS / TSX outside the theme variables, so a theme switch reaches every pixel the theme should own
// (.claude/rules/ui/design.md § Every new UI element, "Theme"). Allowed without an entry: a custom property set on a
// `:root` block (`:root { --on-pic: #fff }`, `:root.no-glow { --glow: 0 0 #0000 }`: the variables themselves). Everything
// else literal needs an entry in ./colours-allowed.mjs that says why; an entry nothing matches any more fails too, so the
// list never outlives its reasons.
//   node lint/colours.mjs            check app/ui/src (exit 1 on a finding)
//   node lint/colours.mjs <file…>    check those files only
// Before the tree it checks itself on planted samples (a planted `color: #fff` must be refused), so a check that can no
// longer fail fails the lint.
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import ts from "typescript";
import { ALLOWED } from "./colours-allowed.mjs";

const UI = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");

// CSS Color 4's named colours (transparent and currentColor aren't a theme's to own: they carry no hue)
const NAMED = new Set(("aliceblue antiquewhite aqua aquamarine azure beige bisque black blanchedalmond blue blueviolet brown burlywood " +
  "cadetblue chartreuse chocolate coral cornflowerblue cornsilk crimson cyan darkblue darkcyan darkgoldenrod darkgray darkgreen " +
  "darkgrey darkkhaki darkmagenta darkolivegreen darkorange darkorchid darkred darksalmon darkseagreen darkslateblue darkslategray " +
  "darkslategrey darkturquoise darkviolet deeppink deepskyblue dimgray dimgrey dodgerblue firebrick floralwhite forestgreen fuchsia " +
  "gainsboro ghostwhite gold goldenrod gray green greenyellow grey honeydew hotpink indianred indigo ivory khaki lavender " +
  "lavenderblush lawngreen lemonchiffon lightblue lightcoral lightcyan lightgoldenrodyellow lightgray lightgreen lightgrey lightpink " +
  "lightsalmon lightseagreen lightskyblue lightslategray lightslategrey lightsteelblue lightyellow lime limegreen linen magenta " +
  "maroon mediumaquamarine mediumblue mediumorchid mediumpurple mediumseagreen mediumslateblue mediumspringgreen mediumturquoise " +
  "mediumvioletred midnightblue mintcream mistyrose moccasin navajowhite navy oldlace olive olivedrab orange orangered orchid " +
  "palegoldenrod palegreen paleturquoise palevioletred papayawhip peachpuff peru pink plum powderblue purple rebeccapurple red " +
  "rosybrown royalblue saddlebrown salmon seagreen seashell sienna silver skyblue slateblue slategray slategrey snow springgreen " +
  "steelblue tan teal thistle tomato turquoise violet wheat white whitesmoke yellow yellowgreen").split(" "));
// values that name things (a colour word there is a name; a hex or a rgb() is still a colour): an animation's or a font's name may happen to be a colour word
const NAMING_PROPS = /^(animation(-name)?|font(-family)?|grid(-area|-template(-areas)?)?|content|transition(-property)?|will-change|counter-\w+|anchor-name|position-anchor|container(-name)?|view-transition-name|list-style(-type)?|quotes)$/;
// a CSS property a TS / TSX key or JSX attribute names when it holds a colour (named colours are only looked for there:
// "red" in any other string is a word)
const COLOUR_KEY = /^(color|background(Color|Image)?|border(Top|Right|Bottom|Left)?(Color)?|outline(Color)?|fill|stroke|(box|text)Shadow|filter|caretColor|accentColor|textDecorationColor|stopColor|floodColor|lightingColor|columnRuleColor)$/;

// the literal colours in one value: [{ text, kind }] (kind: hex | fn | named)
export function literals(value, { named = true } = {}) {
  const out = [];
  const v = value.replace(/"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'/g, '""').replace(/var\(\s*--[\w-]+/g, " ").replace(/url\((?:[^()"']|"[^"]*"|'[^']*')*\)/g, " ");
  for (const m of v.matchAll(/#(?:[0-9a-fA-F]{8}|[0-9a-fA-F]{6}|[0-9a-fA-F]{3,4})(?![\w-])/g)) out.push({ text: m[0], kind: "hex" });
  for (const m of v.matchAll(/(?<![\w-])(rgba?|hsla?|hwb|lab|lch|oklab|oklch|color)\(/gi)) {
    // a colour function's whole call, nested parens included
    let d = 0, i = m.index + m[0].length - 1;
    for (; i < v.length; i++) { if (v[i] === "(") d++; else if (v[i] === ")" && --d === 0) break; }
    const call = v.slice(m.index, i + 1);
    // relative colours made from a variable (`oklch(from var(--bg-crust) …)`) are the theme's own, and color-mix() is no literal:
    // its arguments are looked at on their own
    if (/^\w+\(\s*from\s/i.test(call)) continue;
    out.push({ text: call, kind: "fn" });
  }
  if (named) for (const m of v.matchAll(/(?<![\w-])[a-zA-Z]+(?![\w-])/g)) if (NAMED.has(m[0].toLowerCase())) out.push({ text: m[0], kind: "named" });
  return out;
}

// every declaration of a stylesheet: [{ line, sel, prop, value, media }] (sel = the innermost style rule's selector)
export function cssDecls(src) {
  // comments out, newlines kept (lines stay true)
  let s = "";
  for (let i = 0; i < src.length; i++) {
    if (src[i] === "/" && src[i + 1] === "*") { const j = src.indexOf("*/", i + 2); const end = j < 0 ? src.length : j + 2; s += src.slice(i, end).replace(/[^\n]/g, " "); i = end - 1; }
    else if (src[i] === '"' || src[i] === "'") { const q = src[i]; let j = i + 1; while (j < src.length && src[j] !== q) j += src[j] === "\\" ? 2 : 1; s += src.slice(i, j + 1); i = j; }
    else s += src[i];
  }
  const out = [], stack = [];
  let buf = "", bufLine = 1, line = 1, paren = 0, quote = "";
  const flush = () => {
    const d = buf.trim(); buf = "";
    if (!d || d.startsWith("@")) return;
    const c = d.indexOf(":");
    const rule = [...stack].reverse().find((p) => !p.startsWith("@"));
    if (c < 0 || !rule) return;
    out.push({ line: bufLine, sel: rule.replace(/\s+/g, " "), prop: d.slice(0, c).trim().toLowerCase(), value: d.slice(c + 1).trim(), media: stack.filter((p) => p.startsWith("@")) });
  };
  for (let i = 0; i < s.length; i++) {
    const ch = s[i];
    if (!buf.trim() && ch.trim()) bufLine = line;
    if (ch === "\n") line++;
    // a quoted string is one piece: its parens and braces are text
    if (quote) { buf += ch; if (ch === "\\") buf += s[++i] ?? ""; else if (ch === quote) quote = ""; continue; }
    if (ch === '"' || ch === "'") { quote = ch; buf += ch; continue; }
    if (ch === "(") paren++;
    else if (ch === ")") paren = Math.max(0, paren - 1);
    if (paren === 0 && ch === "{") { stack.push(buf.trim().replace(/\s+/g, " ")); buf = ""; }
    else if (paren === 0 && ch === "}") { flush(); stack.pop(); }
    else if (paren === 0 && ch === ";") flush();
    else buf += ch;
  }
  return out;
}

// a selector whose every part is the root element alone (`:root`, `:root.no-glow`, `:root:not(.kbd-nav)`): where the theme
// variables live
const ROOT_ONLY = /^:root(?:\.[\w-]+|:[\w-]+(?:\((?:[^()]|\([^()]*\))*\))?|\[[^\]]*\])*$/;
const splitTop = (sel) => { const parts = []; let d = 0, cur = ""; for (const ch of sel) { if ("([".includes(ch)) d++; if (")]".includes(ch)) d--; if (ch === "," && !d) { parts.push(cur.trim()); cur = ""; } else cur += ch; } parts.push(cur.trim()); return parts; };
const isRootBlock = (sel) => splitTop(sel).every((p) => ROOT_ONLY.test(p));

// TS / TSX: every string the code holds (comments never), with the property or attribute it is the value of
export function tsStrings(src, file) {
  const sf = ts.createSourceFile(file, src, ts.ScriptTarget.Latest, true, file.endsWith("x") ? ts.ScriptKind.TSX : ts.ScriptKind.TS);
  const out = [];
  const keyOf = (n) => {
    // a value picked by a condition is the property's all the same (the condition's own strings aren't)
    for (let q = n.parent; q; n = q, q = q.parent) {
      if (ts.isParenthesizedExpression(q) || ts.isAsExpression(q) || ts.isNonNullExpression(q) || ts.isSatisfiesExpression(q)) continue;
      if (ts.isConditionalExpression(q) && q.condition !== n) continue;
      if (ts.isBinaryExpression(q) && [ts.SyntaxKind.QuestionQuestionToken, ts.SyntaxKind.BarBarToken].includes(q.operatorToken.kind)) continue;
      if (ts.isBinaryExpression(q) && q.operatorToken.kind === ts.SyntaxKind.AmpersandAmpersandToken && q.right === n) continue;
      break;
    }
    const p = n.parent;
    if (p && ts.isPropertyAssignment(p) && p.initializer === n) return p.name.getText(sf).replace(/^["']|["']$/g, "");
    if (p && ts.isJsxAttribute(p)) return p.name.getText(sf);
    if (p && ts.isJsxExpression(p) && p.parent && ts.isJsxAttribute(p.parent)) return p.parent.name.getText(sf);
    return null;
  };
  // a selector's string is no colour (`#add` is an id)
  const selector = (n) => ts.isCallExpression(n.parent) && n.parent.arguments[0] === n && ts.isPropertyAccessExpression(n.parent.expression)
    && /^(querySelector(All)?|closest|matches)$/.test(n.parent.expression.name.text);
  const visit = (n) => {
    if ((ts.isStringLiteral(n) || ts.isNoSubstitutionTemplateLiteral(n)) && selector(n)) return;
    if (ts.isStringLiteral(n) || ts.isNoSubstitutionTemplateLiteral(n) || ts.isTemplateHead(n) || ts.isTemplateMiddle(n) || ts.isTemplateTail(n)) {
      const text = n.text;
      const key = ts.isTemplateMiddle(n) || ts.isTemplateTail(n) ? null : keyOf(ts.isTemplateHead(n) ? n.parent : n);
      out.push({ line: sf.getLineAndCharacterOfPosition(n.getStart(sf)).line + 1, key, text });
    }
    ts.forEachChild(n, visit);
  };
  visit(sf);
  return out;
}
// boxShadow → box-shadow: the allow-list speaks CSS
const cssProp = (k) => k.replace(/[A-Z]/g, (c) => "-" + c.toLowerCase());

// every literal colour of one file that no rule lets through: [{ file, line, where, literal, use }] where `use` records
// which allow-list entry let each allowed one through (for the stale-entry check)
export function check(file, src, allowed = ALLOWED, used = new Set()) {
  const rel = path.relative(UI, file).split(path.sep).join("/");
  const found = [];
  const judge = (line, sel, prop, lit, valueText) => {
    const e = allowed.find((a) => (!a.file || a.file.test(rel)) && (!a.prop || a.prop.test(prop)) && (!a.sel || a.sel.test(sel ?? ""))
      && (!a.literal || a.literal.test(lit.text)) && (!a.value || a.value.test(valueText)));
    if (e) { used.add(e); return; }
    found.push({ file: rel, line, where: sel ? `${sel} { ${prop}: … }` : prop ? `${prop}: …` : "a string", literal: lit.text });
  };
  if (/\.css$/.test(file)) {
    for (const d of cssDecls(src)) {
      if (d.prop.startsWith("--") && isRootBlock(d.sel)) continue;
      for (const lit of literals(d.value, { named: !NAMING_PROPS.test(d.prop) })) judge(d.line, d.sel, d.prop, lit, d.value);
    }
  } else {
    for (const s of tsStrings(src, file)) {
      const prop = s.key && COLOUR_KEY.test(s.key) ? cssProp(s.key) : null;
      for (const lit of literals(s.text, { named: !!prop })) judge(s.line, null, prop ?? "", lit, s.text);
    }
  }
  return found;
}

// what the check must refuse and let through, run before the tree: a lint that can't fail proves nothing
// (.claude/rules/testing.md § A check must be able to fail)
const SELF = [
  ["planted.css", ".x { color: #fff; }", 1],
  ["planted.css", ".x { background: rgb(10 20 30); border-color: white; }", 2],
  ["planted.css", ".x {\n  color: var(--text);\n  outline: 1px solid hsl(0 0% 50%);\n}", 1],
  ["planted.css", "@media (min-width: 9px) { .x:hover { fill: #abcdef80 } }", 1],
  ["planted.css", ".x { --mine: #fff; }", 1],
  ["planted.css", ":root { --on-pic: #fff; } :root.no-glow { --glow: 0 0 #0000; }", 0],
  ["planted.css", ".x { color: var(--text); background: color-mix(in srgb, var(--accent) 40%, transparent); white-space: nowrap; animation: red 1s; }", 0],
  ["planted.css", ".x { --c: oklch(from var(--bg-crust) round(l) 0 0); color: currentColor; } :root { --d: oklch(from var(--x) l c h) }", 0],
  ["planted.tsx", "const a = <div style={{ color: \"#fff\" }} />;", 1],
  ["planted.tsx", "const a = <div style={{ color: \"white\", borderColor: `rgba(${1},0,0,.5)` }} />;", 2],
  ["planted.css", ".x::before { content: \"(\"; color: #fff; }", 1],
  ["planted.css", ".x { content: \"a { b; c: #fff }\"; color: var(--text); }", 0],
  ["planted.css", ".x { list-style: linear-gradient(#fff, #000); }", 2],
  ["planted.tsx", "const a = <path fill={on === \"red\" ? \"red\" : (\"blue\" as string)} stroke={c ?? \"white\"} />;", 3],
  ["planted.tsx", "document.querySelector(\"#add\"); e.closest(\"#fab, .x\"); const a = <div style={{ color: \"#add\" }} />;", 1],
  ["planted.tsx", "// #fff in a comment\nconst label = \"red\"; const id = \"#root\"; const c = { color: \"var(--text)\" };", 0],
];
function selfTest() {
  const bad = [];
  for (const [f, src, want] of SELF) {
    const got = check(path.join(UI, "src", f), src, []).length;
    if (got !== want) bad.push(`${f}: ${JSON.stringify(src)} → ${got} finding(s), want ${want}`);
  }
  return bad;
}

function walk(dir) {
  const out = [];
  for (const e of fs.readdirSync(dir, { withFileTypes: true })) {
    const p = path.join(dir, e.name);
    if (e.isDirectory()) out.push(...walk(p));
    else if (/\.(css|tsx?)$/.test(e.name) && !/\.d\.ts$/.test(e.name)) out.push(p);
  }
  return out;
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const st = selfTest();
  if (st.length) { console.error("colour lint: its own check is broken:\n  " + st.join("\n  ")); process.exit(1); }
  const files = process.argv.length > 2 ? process.argv.slice(2).map((f) => path.resolve(f)) : walk(path.join(UI, "src"));
  const used = new Set();
  const found = files.flatMap((f) => check(f, fs.readFileSync(f, "utf8"), ALLOWED, used));
  for (const f of found) console.error(`${f.file}:${f.line}  ${f.literal}  in ${f.where}`);
  // only a whole-tree run knows an entry is stale
  const stale = process.argv.length > 2 ? [] : ALLOWED.filter((a) => !used.has(a));
  for (const a of stale) console.error(`lint/colours-allowed.mjs: an entry nothing matches any more — delete it: "${a.why}"`);
  if (found.length) console.error(`\ncolour lint: ${found.length} literal colour(s) outside the theme variables. Use a theme variable `
    + "(.claude/rules/ui/design.md § Every new UI element), or add an entry to app/ui/lint/colours-allowed.mjs that says why.");
  process.exit(found.length || stale.length ? 1 : 0);
}
