// What a person sees: open each page in Chrome and pick five sentences at random from its visible text.
import puppeteer from "puppeteer-core";
import { readFileSync, writeFileSync, existsSync } from "node:fs";
const name = process.argv[2];
const draw = JSON.parse(readFileSync(`${name}.json`));
const out = existsSync(`${name}.truth.json`) ? JSON.parse(readFileSync(`${name}.truth.json`)) : {};
const b = await puppeteer.launch({ executablePath: "/usr/bin/google-chrome", headless: true, args: ["--no-first-run", "--disable-gpu", "--mute-audio", "--lang=en-US"], env: { ...process.env, DISPLAY: "", WAYLAND_DISPLAY: "" } });
const pick = () => {
  const bad = "nav,footer,aside,header,form,button,dialog,script,style,noscript,[role=navigation],[role=banner],[role=contentinfo],[role=dialog],[role=complementary],[aria-hidden=true]";
  const label = /cookie|consent|gdpr|modal|popup|newsletter|subscribe|related|recommend|sidebar|comment|menu|breadcrumb/i;
  const got = new Set();
  let all = 0;
  const whole = document.body.innerText.length;
  for (const e of document.querySelectorAll("p,li,td,dd,blockquote,h1,h2,h3,pre,div")) {
    if (e.closest(bad)) continue;
    if (e.tagName === "DIV" && [...e.children].some((c) => !["A", "B", "I", "EM", "STRONG", "SPAN", "BR", "CODE", "SUP", "SUB"].includes(c.tagName))) continue;
    if (e.querySelector("p,li,td,div,pre")) continue;
    for (let a = e; a; a = a.parentElement) if (a !== document.body && a !== document.documentElement && label.test((typeof a.className === "string" ? a.className : "") + " " + a.id) && a.innerText.length < whole * 0.3) { a = 0; var skip = true; break; } else var skip = false;
    if (skip) continue;
    const r = e.getBoundingClientRect(), s = getComputedStyle(e);
    if (r.width < 2 || r.height < 2 || s.visibility === "hidden" || +s.opacity === 0) continue;
    const t = e.innerText.replace(/\s+/g, " ").trim();
    const linked = [...e.querySelectorAll("a")].reduce((n, a) => n + a.innerText.length, 0);
    if (!t || linked > t.length / 2) continue;
    all += t.length;
    for (const x of t.split(/(?<=[.!?。])\s+(?=[\p{Lu}\p{Lo}"“(])/u)) if (x.length >= 35 && x.length <= 400 && (x.split(" ").length >= 7 || /[぀-ヿ一-鿿가-힯]/.test(x))) got.add(x);
  }
  for (const r of document.querySelectorAll("tr")) {
    if (r.closest(bad) || r.querySelector("table") || r.cells.length < 3 || r.getBoundingClientRect().height < 2) continue;
    const t = r.innerText.replace(/\s+/g, " ").trim();
    if (t.length >= 20 && t.length <= 300) got.add(t), (all += t.length);
  }
  return { title: document.title, all, sentences: [...got] };
};
const todo = Object.entries(draw).filter(([k]) => k !== "pdf").flatMap(([k, v]) => v.map((u) => [k, u])).filter(([, u]) => !out[u]);
const work = async () => {
  for (let j; (j = todo.shift()); ) {
    const [group, url] = j, p = await b.newPage();
    try {
      await p.setUserAgent({ userAgent: (await b.userAgent()).replace("HeadlessChrome", "Chrome") });
      await p.setViewport({ width: 1280, height: 1600 });
      const r = await p.goto(url, { waitUntil: "domcontentloaded", timeout: 30000 });
      await p.waitForNetworkIdle({ idleTime: 800, timeout: 12000 }).catch(() => {});
      await p.evaluate(async () => { for (let y = 0; y < 6; y++) { scrollBy(0, 1500); await new Promise((r) => setTimeout(r, 150)); } });
      out[url] = { group, status: r?.status(), ...(await p.evaluate(pick)) };
    } catch (e) { out[url] = { group, error: String(e.message).slice(0, 200), sentences: [] }; }
    await p.close().catch(() => {});
    console.log(out[url].status ?? "ERR", out[url].sentences.length, out[url].all ?? 0, url.slice(0, 90), "|", (out[url].title ?? out[url].error ?? "").slice(0, 60));
    writeFileSync(`${name}.truth.json`, JSON.stringify(out, null, 1));
  }
};
await Promise.all([work(), work()]);
await b.close();
