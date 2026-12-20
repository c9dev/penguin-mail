#!/usr/bin/env node
// Cuts the approved Seasonal Touches mockup into the art the app draws.
//
//   scripts/seasonal-art.mjs <mockup.html> [out-dir]
//
// The mockup draws every scene, garland and hat in SVG with CSS
// animations. This loads it in headless Chrome, lets its own generators
// build each scene, then walks the SVG and writes, per holiday:
//
//   <key>.json          the scene tree and its confetti burst
//   <key>-garland.json  the garland at 272 and at 360 units wide
//   icon-<key>.svg      the hatted mark, for the tray and About
//
// A tree node is a group with a static matrix `m`, an animation `anim`
// (read from the mockup's own CSS rules: name, duration, delay, easing,
// the transform origin) and children. A leaf `l` is a run of static
// shapes with its bounding box, drawn once to a texture by the app.
// Colours that follow the style arrive as `var(--sky)` and are filled
// in at draw time. Needs node and Google Chrome. The output is
// committed under app/data/seasonal, so only the person changing the
// art needs either.

import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const [mockup, outArg] = process.argv.slice(2);
if (!mockup) {
  console.error("usage: seasonal-art.mjs <mockup.html> [out-dir]");
  process.exit(2);
}
const out = resolve(outArg ?? new URL("../app/data/seasonal", import.meta.url).pathname);

const extractor = `
const A = window.__art;
document.body.dataset.motion = "off";
const SKIP = new Set(["toast", "scene-wrap"]);
const rules = {};
for (const sheet of document.styleSheets)
  for (const r of sheet.cssRules)
    if (r.selectorText && /^\\.[a-z-]+$/.test(r.selectorText) && r.style.animationName && r.style.animationName !== "none")
      rules[r.selectorText.slice(1)] = r.style;
const animClasses = Object.keys(rules).filter(c => !SKIP.has(c));
const animSel = animClasses.map(c => "." + c).join(",");
const hasAnim = el => el.matches(animSel) || !!el.querySelector(animSel);
const r2 = n => Math.round(n * 100) / 100;
const NS = "http://www.w3.org/2000/svg";

function matrixOf(el) {
  const t = el.transform && el.transform.baseVal.numberOfItems ? el.transform.baseVal.consolidate() : null;
  const m = t ? t.matrix : new DOMMatrix();
  return [m.a, m.b, m.c, m.d, m.e, m.f];
}
function apply(m, x, y) { return [m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]]; }
function animOf(el) {
  const c = [...el.classList].find(c => rules[c] && !SKIP.has(c));
  if (!c) return null;
  const st = rules[c];
  const num = (v, d) => (v === "" || v == null ? d : parseFloat(v));
  const a = {
    name: st.animationName,
    dur: num(el.style.animationDuration || st.animationDuration, 0),
    delay: num(el.style.animationDelay || st.animationDelay, 0),
    ease: st.animationTimingFunction,
    iter: st.animationIterationCount,
    dir: st.animationDirection,
    fill: st.animationFillMode,
  };
  const vars = {};
  for (const k of ["--dx", "--dy", "--r"]) {
    const v = el.style.getPropertyValue(k);
    if (v) vars[k] = parseFloat(v);
  }
  if (Object.keys(vars).length) a.vars = vars;
  const bb = el.getBBox();
  const [px, py] = (st.transformOrigin || "0px 0px").split(" ");
  const at = (v, size, base) => v.endsWith("%") ? base + size * parseFloat(v) / 100 : (st.transformBox === "fill-box" ? base : 0) + parseFloat(v);
  a.origin = st.transformBox === "fill-box" ? [r2(at(px, bb.width, bb.x)), r2(at(py, bb.height, bb.y))] : [r2(parseFloat(px)), r2(parseFloat(py))];
  return a;
}
const VISUAL = new Set(["defs", "clipPath", "linearGradient", "radialGradient", "style", "title"]);
function leafOf(run) {
  let x0 = 1e9, y0 = 1e9, x1 = -1e9, y1 = -1e9, stroke = 0, svg = "";
  for (const el of run) {
    svg += el.outerHTML;
    for (const e of [el, ...el.querySelectorAll("[stroke-width]")]) stroke = Math.max(stroke, parseFloat(e.getAttribute("stroke-width") || 0));
    if (VISUAL.has(el.tagName)) continue;
    const bb = el.getBBox(), m = matrixOf(el);
    if (!bb.width && !bb.height) continue;
    for (const [cx, cy] of [[bb.x, bb.y], [bb.x + bb.width, bb.y], [bb.x, bb.y + bb.height], [bb.x + bb.width, bb.y + bb.height]]) {
      const [px, py] = apply(m, cx, cy);
      x0 = Math.min(x0, px); y0 = Math.min(y0, py); x1 = Math.max(x1, px); y1 = Math.max(y1, py);
    }
  }
  if (x0 > x1) return null;
  const pad = 3 + stroke;
  x0 = Math.floor(x0 - pad); y0 = Math.floor(y0 - pad); x1 = Math.ceil(x1 + pad); y1 = Math.ceil(y1 + pad);
  return { t: "l", x: x0, y: y0, w: x1 - x0, h: y1 - y0, svg };
}
function kidsOf(parent) {
  const kids = []; let run = [];
  const flush = () => { if (run.length) { const l = leafOf(run); if (l) kids.push(l); run = []; } };
  for (const el of parent.children) {
    if (!hasAnim(el)) { run.push(el); continue; }
    flush();
    kids.push(nodeOf(el));
  }
  flush();
  return kids;
}
function nodeOf(el) {
  const anim = animOf(el);
  const n = { t: "g" };
  const m = matrixOf(el);
  if (m.join() !== "1,0,0,1,0,0") n.m = m.map(r2);
  if (anim) {
    n.anim = anim;
    if (anim.name !== "twinkle" && anim.name !== "flicker" && n.m && el.tagName === "g") console.warn("matrix and transform animation on one group", el.outerHTML.slice(0, 80));
  }
  const clip = el.getAttribute("clip-path");
  if (clip) {
    const e = document.getElementById(clip.slice(5, -1)).firstElementChild;
    n.clip = ["cx", "cy", "rx", "ry"].map(k => parseFloat(e.getAttribute(k)));
  }
  if (el.tagName === "g") n.kids = kidsOf(el);
  else {
    // A shape that carries its own animation draws itself, with its own matrix.
    delete n.m;
    const l = leafOf([el]);
    n.kids = l ? [l] : [];
  }
  return n;
}
function mount(html, w, h, extra = "") {
  const svg = document.createElementNS(NS, "svg");
  svg.setAttribute("viewBox", "0 0 " + w + " " + h);
  svg.setAttribute("width", w); svg.setAttribute("height", h);
  svg.style.cssText = "position:absolute;left:0;top:0;overflow:visible";
  svg.innerHTML = html + extra;
  document.body.appendChild(svg);
  return svg;
}
const result = {};
const body = document.body;
for (const key of A.order) {
  const sky = {};
  for (const scheme of ["light", "dark"]) {
    body.dataset.season = key; body.dataset.scheme = scheme;
    const cs = getComputedStyle(body);
    sky[scheme] = [cs.getPropertyValue("--sky").trim(), cs.getPropertyValue("--sky-2").trim()];
  }
  const scene = mount('<g class="scene-wrap">' + A.scenes[key](A.uid("sky")) + "</g>", 520, 300);
  const burst = mount(A.confetti(key), 520, 300);
  const g272 = mount(A.garland(key, 272), 272, 64);
  const g360 = mount(A.garland(key, 360), 360, 64);
  result[key] = {
    scene: { w: 520, h: 300, sky, tree: kidsOf(scene), confetti: kidsOf(burst) },
    garland: { "272": { w: 272, h: 64, tree: kidsOf(g272) }, "360": { w: 360, h: 64, tree: kidsOf(g360) } },
    icon: A.icon(key).replace(/ class="(blink|pbody)"/g, " data-$1"),
    name: A.S[key],
  };
}
const pre = document.createElement("pre");
pre.id = "__out";
pre.textContent = JSON.stringify(result);
document.body.appendChild(pre);
`;

let html = readFileSync(mockup, "utf8");
html = html.replace(/<link [^>]*>/g, "");
const hook = '$("#replay").addEventListener("click", draw);';
if (!html.includes(hook)) throw new Error("the mockup's script changed: no place for the export hook");
html = html.replace(hook, hook + "\nwindow.__art = { scenes, garland, confetti, S, order, icon, uid };");
html = html.replace("</body>", `<script>${extractor}</script></body>`);

const work = mkdtempSync(join(tmpdir(), "seasonal-art-"));
const page = join(work, "mockup.html");
writeFileSync(page, html);
const dom = execFileSync(
  process.env.CHROME ?? "google-chrome",
  ["--headless=new", "--no-sandbox", "--disable-gpu", `--user-data-dir=${join(work, "profile")}`, "--virtual-time-budget=8000", "--dump-dom", `file://${page}`],
  { encoding: "utf8", maxBuffer: 1 << 28, stdio: ["ignore", "pipe", "inherit"] },
);
const found = dom.match(/<pre id="__out">([\s\S]*?)<\/pre>/);
if (!found) throw new Error("the extractor did not run");
const text = found[1].replace(/&lt;/g, "<").replace(/&gt;/g, ">").replace(/&quot;/g, '"').replace(/&amp;/g, "&");
const art = JSON.parse(text);

mkdirSync(out, { recursive: true });
const write = (name, data) => writeFileSync(join(out, name), typeof data === "string" ? data : JSON.stringify(data));
for (const [key, a] of Object.entries(art)) {
  write(`${key}.json`, a.scene);
  write(`${key}-garland.json`, a.garland);
  write(
    `icon-${key}.svg`,
    `<svg xmlns="http://www.w3.org/2000/svg" viewBox="-30 -70 316 326" width="256" height="256">${a.icon}</svg>\n`,
  );
  console.log(key, "ok");
}
