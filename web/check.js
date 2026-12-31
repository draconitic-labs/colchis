// Finds the references in a text, looks each one up in the public indexes, and shows trouble first.
const load = async () => (await WebAssembly.instantiateStreaming(fetch("check.wasm"), new Proxy({}, { get: () => new Proxy({}, { get: () => () => 0 }) }))).instance.exports;
let wasm = load();
const give = (w, bytes) => {
  const at = w.give(bytes.length);
  new Uint8Array(w.memory.buffer, at, bytes.length).set(bytes);
  return [at, bytes.length];
};
const answer = (w, n) => {
  const big = BigInt.asUintN(64, n), at = Number(big >> 32n), len = Number(big & 0xffffffffn);
  const s = new TextDecoder().decode(new Uint8Array(w.memory.buffer, at, len));
  w.take(at, len);
  return s;
};
const bytes = (s) => new TextEncoder().encode(s);

// A timer keeps 32 bits of its number, so a long time below zero can come out as days.
const wait = (s) => new Promise((r) => setTimeout(r, Math.max(0, s * 1000)));
class Unsure extends Error {}
/** One question to an index: its answer, or null when it says there is no such thing. Each index
 *  gets one question at a time, and after a refusal a longer pause each time. */
const last = {}, from = {}, slow = {}, shut = { why: (host, at) => `The other indexes don’t have it, and ${host} can’t be asked for the next ${shut[at] - Date.now() > 36e5 ? `${Math.ceil((shut[at] - Date.now()) / 36e5)} hours` : `${Math.ceil((shut[at] - Date.now()) / 6e4)} minutes`}.` };
const ask = (url) => {
  const host = new URL(url).hostname;
  // Crossref allows one search a second, PubMed three requests.
  const gap = url.includes("crossref.org/works?") ? 1000 : 350;
  const mine = (last[host] ?? Promise.resolve()).catch(() => {}).then(async () => {
    await wait(((from[host] ?? 0) + gap - Date.now()) / 1000);
    from[host] = Date.now();
    return put(host, url);
  });
  last[host] = mine;
  return mine;
};
async function put(host, url) {
  // OpenAlex counts its searches, and answers everything else when they are used up.
  const at = url.includes("&search=") ? `${host} search` : host;
  const why = () => Object.assign(new Unsure(shut.why(host, at)), { counted: at !== host });
  if (shut[at] > Date.now()) throw why();
  for (let pause = 3; ; pause *= 3) {
    let r;
    try { r = await fetch(url, { signal: AbortSignal.timeout(25000) }); slow[host] = 0; }
    catch { if ((slow[host] = (slow[host] ?? 0) + 1) > 1) shut[host] = Date.now() + 6e4 * slow[host]; }
    if (!r && shut[host] > Date.now()) throw new Unsure(`The other indexes don’t have it, and ${host} does not answer.`);
    if (r?.status === 404) return null;
    if (r?.ok) return r.json();
    if (r && r.status !== 429 && r.status < 500) throw new Unsure(`${host} answered ${r.status}.`);
    const asked = +r?.headers.get("retry-after") || 0;
    if (asked > 60) { shut[at] = Date.now() + asked * 1000; throw why(); }
    if (pause > 27) throw new Unsure(r?.status === 429 ? `${host} is busy. Try again in a while.` : `${host} did not answer.`);
    await wait(Math.max(pause, asked));
  }
}
const q = encodeURIComponent;
const crossref = (w) => ({
  title: w.title?.[0] ?? "", authors: (w.author ?? []).map((a) => a.family ?? a.name ?? ""), year: w.published?.["date-parts"]?.[0]?.[0], link: `https://doi.org/${w.DOI}`,
  notices: (w["updated-by"] ?? []).map((n) => [n.type, (n.updated?.["date-time"] ?? "").slice(0, 10), n.DOI]),
});
const datacite = (d) => {
  const a = d.attributes;
  return { title: a.titles?.[0]?.title ?? "", authors: (a.creators ?? []).map((c) => c.familyName ?? c.name ?? ""), year: a.publicationYear, link: a.doi.startsWith("10.48550/arxiv.") ? `https://arxiv.org/abs/${a.doi.slice(15)}` : `https://doi.org/${a.doi}` };
};
/** The work behind an identifier, null if there is none. */
async function named([kind, id]) {
  if (kind === "doi") {
    const c = await ask(`https://api.crossref.org/works/${q(id)}`);
    if (c) return crossref(c.message);
    const d = await ask(`https://api.datacite.org/dois/${q(id)}`);
    if (d) return datacite(d.data);
    if (await ask(`https://doi.org/api/handles/${q(id)}`)) throw new Unsure("The DOI exists, at an agency that can’t be asked from here.");
    return null;
  }
  if (kind === "arxiv") {
    const d = await ask(`https://api.datacite.org/dois/${q("10.48550/arXiv." + id.replace(/v\d+$/, ""))}`);
    return d && datacite(d.data);
  }
  const p = (await ask(`https://eutils.ncbi.nlm.nih.gov/entrez/eutils/esummary.fcgi?db=pubmed&retmode=json&tool=colchis&id=${id}`))?.result?.[id];
  const doi = p?.articleids?.find((a) => a.idtype === "doi")?.value;
  // Crossref also knows about later retractions.
  const c = doi && (await ask(`https://api.crossref.org/works/${q(doi)}`).catch(() => null));
  if (c) return crossref(c.message);
  return p && !p.error ? { title: p.title, authors: p.authors.map((a) => a.name.replace(/ \S+$/, "")), year: parseInt(p.pubdate), link: `https://pubmed.ncbi.nlm.nih.gov/${id}/` } : null;
}
/** Works that a reference without an identifier may mean, one index after another. arXiv answers no
 *  other site's page, but OpenAlex has its papers too. */
const wanted = "id,doi,title,publication_year,authorships,is_retracted";
const openalex = (w) => ({ title: w.title ?? "", authors: w.authorships.map((a) => a.author.display_name), year: w.publication_year, link: w.doi ?? w.id, notices: w.is_retracted ? [["retraction", "", ""]] : [] });
const searches = {
  crossref: async (r) => (await ask(`https://api.crossref.org/works?rows=6&select=DOI,title,author,published,updated-by&query.bibliographic=${q(r.said.replace(/\S*(:\/\/|10\.)\S*/g, " ").slice(0, 300))}`)).message.items.map(crossref),
  books: async (r) => (await ask(`https://openlibrary.org/search.json?limit=6&fields=key,title,author_name,first_publish_year&q=${q(r.book)}`)).docs.map((b) => ({ title: b.title, authors: b.author_name ?? [], link: `https://openlibrary.org${b.key}` })),
  // OpenAlex's list of titles is free to ask. Its search is not: an address gets a hundred a day.
  titles: async (r, settle) => {
    for (const start of r.starts) {
      const near = settle((await ask(`https://api.openalex.org/autocomplete/works?q=${q(start)}`)).results.map((w) => ({ title: w.display_name ?? "", authors: (w.hint ?? "").split(", ").filter((a) => a && a !== "et al."), link: w.id })), false);
      if (!near) continue;
      const it = openalex(await ask(`https://api.openalex.org/works/${near.link.split("/").pop()}?select=${wanted}`));
      const doi = it.link.match(/^https:\/\/doi\.org\/(?!10\.48550\/)(.+)/)?.[1];
      // Crossref also knows about later corrections and retractions.
      const c = doi && (await ask(`https://api.crossref.org/works/${q(doi)}`).catch(() => null));
      if (c) it.notices.unshift(...crossref(c.message).notices);
      return [it];
    }
    return [];
  },
  openalex: async (r) => (await ask(`https://api.openalex.org/works?per-page=6&select=${wanted}&search=${q(r.title)}`)).results.map(openalex),
};

/** The work a reference describes, or the nearest to it, and what went wrong on the way. */
async function search(r, settle) {
  let near, trouble;
  if (r.title.split(/\s+/).length > 1) for (const n of r.indexes.filter((n) => searches[n])) {
    try {
      const hit = settle(await searches[n](r, settle), false);
      // OpenAlex's list holds stray records too, so with a doubt about one of them the others are asked as well.
      if (hit?.sure && (n !== "titles" || !hit.why || hit.state === "retracted")) return [hit];
      if (hit && (!near || (hit.sure && !near.sure))) near = hit;
    } catch (e) {
      if (!(e instanceof Unsure)) throw e;
      trouble ??= e;
    }
  }
  return [near, trouble];
}
async function check(w, r, i) {
  const settle = (works, known) => JSON.parse(answer(w, w.settle(i, known, ...give(w, bytes(JSON.stringify(works))))));
  let wrong = "", page = r.page ?? "";
  for (const id of r.ids.slice(0, 3)) {
    if (id[0] === "url") { page ||= id[1]; continue; }
    const found = await named(id);
    if (found) {
      const it = settle([found], true);
      if (!it.other) return it;
      // A wrong number under a real work: say which one was meant.
      const [meant] = await search(r, settle);
      return meant?.sure ? { ...meant, state: meant.state === "retracted" ? "retracted" : "differs", why: `Its identifier belongs to another work, “${it.title}”. ${meant.why}`.trim() } : it;
    }
    wrong = { doi: `The DOI ${id[1]} does not exist.`, arxiv: `There is no arXiv paper ${id[1]}.`, pmid: `There is no PubMed record ${id[1]}.` }[id[0]];
  }
  if (!r.full) return wrong ? { state: "not found", why: wrong } : { state: "not checked", why: "A web page. Open it to see for yourself.", link: page };
  const [near, trouble] = await search(r, settle);
  // A PDF may drop a hyphen from a DOI, or put more behind it.
  const plain = (d) => d.toLowerCase().replace(/^https:\/\/doi\.org\//, "").replace(/[^a-z0-9]/g, "");
  if (near && r.ids.some(([kind, d]) => kind === "doi" && (plain(d).startsWith(plain(near.link)) || (plain(d).length > 12 && plain(near.link).startsWith(plain(d)))))) wrong = "";
  if (near) return wrong ? { ...near, state: near.state === "retracted" ? "retracted" : "differs", why: `${wrong} ${near.why}`.trim() } : near;
  // Without the search of OpenAlex, that its list of titles has no such work is still an answer.
  if (trouble && !wrong && !trouble.counted) throw trouble;
  return page ? { state: "not checked", why: "Not in the indexes, but it names a page. Open it to see for yourself.", link: page } : { state: wrong ? "not found" : r.absent[0], why: `${wrong} ${r.absent[1]}${trouble?.counted ? " OpenAlex’s search for other wordings is used up for today." : ""}`.trim() };
}

const $ = (id) => document.getElementById(id);
const text = $("text"), go = $("go"), out = $("out"), sum = $("sum"), copy = $("copy");
const order = ["retracted", "not found", "differs", "not checked", "found"];
const plural = (n, s) => (s === "differs" && n > 1 ? "differ" : s);
let shown = [], links = 0;
const el = (tag, cls, ...kids) => { const e = document.createElement(tag); if (cls) e.className = cls; e.append(...kids); return e; };
const line = (r) => r.label || String(r.n);
function card(r) {
  const li = el("li", "ref " + r.state.replace(" ", "-"), el("b", "state", r.state), el("p", "said", el("span", "label", line(r)), " ", r.said));
  if (r.why) li.append(el("p", "why", r.why));
  if (r.title) {
    const a = el("a", "", r.title); a.href = r.link;
    li.append(el("p", "is", r.state === "differs" ? "Closest: " : "", a, ` ${[r.by, r.year].filter(Boolean).join(", ")}`));
  } else if (r.link) { const a = el("a", "", r.link); a.href = r.link; li.append(el("p", "is", a)); }
  return li;
}
function show(all, done) {
  shown = all.filter((r) => r.state).sort((a, b) => order.indexOf(a.state) - order.indexOf(b.state) || a.n - b.n);
  const n = (s) => shown.filter((r) => r.state === s).length;
  sum.textContent = done ? `${all.length} reference${all.length === 1 ? "" : "s"}: ${order.filter(n).map((s) => `${n(s)} ${plural(n(s), s)}`).join(", ")}${links ? `. ${links} web link${links === 1 ? "" : "s"} not opened` : ""}` : `${shown.length} of ${all.length}`;
  out.replaceChildren(...shown.map(card));
  copy.hidden = !done || !shown.length;
}
let turn = 0;
async function run() {
  const mine = ++turn;
  go.disabled = true; sum.textContent = "Finding the references"; out.replaceChildren(); copy.hidden = true;
  try {
    const w = await wasm;
    const refs = JSON.parse(answer(w, w.references(...give(w, bytes(text.value)))));
    if (!refs.length) { sum.textContent = "No references found. Paste the list, or a text with DOIs or arXiv numbers in it."; return; }
    // A page can't open other sites, so links to web pages are only counted.
    const all = refs.map((r, i) => ({ ...r, i, n: i + 1, title: "" })).filter((r) => r.full || r.ids.some(([k]) => k !== "url"));
    links = refs.length - all.length;
    if (!all.length) { sum.textContent = `Only ${links === 1 ? "a link" : "links"} to web pages here. The program below opens those too.`; return; }
    let next = 0;
    const work = async () => {
      for (let r; mine === turn && (r = all[next++]); mine === turn && show(all, false)) {
        try { Object.assign(r, await check(w, refs[r.i], r.i)); }
        catch (e) { Object.assign(r, { state: "not checked", why: e instanceof Unsure ? e.message : "Something went wrong with this one." }); }
      }
    };
    show(all, false);
    await Promise.all([work(), work(), work(), work()]);
    if (mine === turn) show(all, true);
  } finally { go.disabled = false; }
}
async function open(file) {
  sum.textContent = `Reading ${file.name}`; out.replaceChildren(); copy.hidden = true;
  await new Promise((r) => requestAnimationFrame(() => setTimeout(r)));
  try {
    const w = await wasm, b = new Uint8Array(await file.arrayBuffer());
    text.value = answer(w, w.file(...give(w, b)));
  } catch { wasm = load(); text.value = ""; }
  if (text.value.trim()) return run();
  sum.textContent = "There is no text in this file that can be read. A scan has none; copy the references from another source.";
}
go.onclick = run;
text.onkeydown = (e) => { if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) run(); };
$("file").onchange = (e) => { if (e.target.files[0]) open(e.target.files[0]); e.target.value = ""; };
addEventListener("dragover", (e) => { e.preventDefault(); document.body.classList.add("over"); });
addEventListener("dragleave", (e) => { if (!e.relatedTarget) document.body.classList.remove("over"); });
addEventListener("drop", (e) => { e.preventDefault(); document.body.classList.remove("over"); if (e.dataTransfer.files[0]) open(e.dataTransfer.files[0]); });
copy.onclick = async () => {
  await navigator.clipboard.writeText(`${sum.textContent}\n\n` + shown.map((r) => [`${r.state.toUpperCase()} [${line(r)}] ${r.said}`, r.why, r.title && `${r.title} ${[r.by, r.year].filter(Boolean).join(", ")} ${r.link}`].filter(Boolean).join("\n  ")).join("\n\n"));
  copy.textContent = "Copied"; setTimeout(() => (copy.textContent = "Copy the result"), 1500);
};
// The example comes with its result.
fetch("example.json").then((r) => r.json()).then((all) => { if (!turn && text.value === text.defaultValue) show(all, true); }).catch(() => {});
