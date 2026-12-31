<!-- mcp-name: io.github.draconitic-labs/colchis -->
# Colchis

Colchis reads web pages and PDFs into Markdown, searches inside the sites you name, and fetches typed records from 44 public data sources. It is one program on your own machine, a command and an MCP server, with no account, key or fee.

```console
$ colchis https://www.rfc-editor.org/rfc/rfc9110.html --find "what does 422 mean"
$ colchis "What is the default max-age of a preflight response?" --sites developer.mozilla.org
$ colchis get pypi.package numpy
$ colchis verify draft.md
```

Every answer links to its source, and the link opens at the passage.

**What it is good at, and what it is not.** Reading a page you already have works well. Searching a site you name found the answer to half of our unseen test questions. Colchis has no index of the whole web, so a question with no site named usually returns Wikipedia or a loosely related page: see [the measurements](#measurements). Shopping, local businesses, forums and social media are weak. Check that a passage answers your question before you use it.

## Install

| | |
| --- | --- |
| Linux, macOS | `curl -fsSL https://draconitic.com/colchis/install.sh \| sh` |
| Windows | `irm https://draconitic.com/colchis/install.ps1 \| iex` |
| Homebrew | `brew install draconitic-labs/tap/colchis` |
| Scoop | `scoop install https://github.com/draconitic-labs/colchis/releases/latest/download/colchis.json` |
| npm | `npx --allow-remote=all https://github.com/draconitic-labs/colchis/releases/download/v0.3.1/colchis-npm.tgz` |
| uv | `uvx --default-index https://draconitic.com/simple/ colchis` |
| Container | `docker run -i --rm ghcr.io/draconitic-labs/colchis` |
| Cargo | `cargo install --git https://github.com/draconitic-labs/colchis --tag v0.3.1 --locked` |

The [releases](https://github.com/draconitic-labs/colchis/releases) hold the same builds as archives, for Linux (x86-64 and arm64, any distribution), macOS (Apple silicon and Intel) and Windows (x86-64).

Two things get better with a program you may already have. Pages that are empty without JavaScript are read when Chromium, Chrome or Edge is installed, and PDFs keep more of their layout with `pdftotext`. `colchis doctor` shows what was found.

## Use it from an agent

Claude Code, as a plugin that brings its own copy of the program:

```
/plugin marketplace add draconitic-labs/colchis
/plugin install colchis@colchis
```

Codex and Gemini CLI:

```sh
codex plugin marketplace add draconitic-labs/colchis
gemini extensions install https://github.com/draconitic-labs/colchis
```

Claude Desktop: open [colchis.mcpb](https://github.com/draconitic-labs/colchis/releases/latest/download/colchis.mcpb).

Any other MCP client, with `colchis` installed:

```json
{ "mcpServers": { "colchis": { "command": "colchis", "args": ["mcp"] } } }
```

The [Glama listing](https://glama.ai/mcp/servers/draconitic-labs/colchis) shows every tool and its inputs.

| Tool | What it does |
| --- | --- |
| `search` | Answers a question with passages, sources and dates. Name `sites` whenever you can guess the publisher. |
| `read` | Up to 10 pages or PDFs as Markdown, or only the passages that match `find`. |
| `map` | Lists a site's pages from its sitemap and links. |
| `crawl` | Reads a section of a site and keeps it for later searches. |
| `extract` | Pulls named fields out of a page with CSS selectors. |
| `verify` | Checks the sources of a text: whether each exists, is the work the text says it is, was retracted, and holds the words quoted from it. |
| `library` | Finds a data source and shows how to call it. |
| `get` | Fetches typed records from that source. |

Every tool is also a command. Run `colchis --help`, and add `--json` for structured output. `colchis get … --csv` writes records as a table for a spreadsheet.

## Check the sources of a text

```console
$ colchis verify references.txt
6 sources: 2 found, 2 differ, 1 not found, 1 retracted.

RETRACTED: [2] Schön, J. H., Kloc, C., & Batlogg, B. (2000). Superconductivity at 52 K in hole-doped C60. Nature, 408, 549-552.
  Retracted 2003-03-06, see https://doi.org/10.1038/nature01466
  is: Superconductivity at 52 K in hole-doped C60 (Schön and 2 others, 2000) https://doi.org/10.1038/35046008
NOT FOUND: [3] Marchetti, L., & Okafor, D. (2022). Adaptive retrieval gating for grounded citation in long-form generation. Transactions of the ACL, 10, 1187-1203.
  No index has a work with this title and these authors.
DIFFERS: [4] Smith, R., & Lee, K. (2016). Deep residual learning for image recognition. CVPR.
  The authors are He and 3 others.
  is: Deep Residual Learning for Image Recognition (He and 3 others, 2016) https://doi.org/10.1109/cvpr.2016.90
…
```

It reads Markdown, text, BibTeX, Word files, PDFs and web pages. Works are looked up in Crossref, DataCite, PubMed, arXiv, Open Library and OpenAlex, one request at a time, so a paper with forty references takes a minute or two. For a web page it opens the link and looks for the words quoted from it. "Not found" means that none of the indexes has the work: theses, reports, standards and old chapters are often missing from them, so look for the work itself before striking it out.

The reference check also runs [in a browser](https://draconitic.com/check-references/).

In a GitHub repository, this fails a push that cites a retracted work or one that no index has. It runs on Linux and macOS machines, and marks each finding on the file:

```yaml
- uses: actions/checkout@v7
- uses: draconitic-labs/colchis@v0.3.1
  with:
    files: paper.bib docs/*.md
```

## Where answers come from

`search` picks sources by the kind of question:

- **Official data services:** papers, packages, source code, security advisories, US law and regulations, company filings, clinical trials, statistics, places, weather and more. [DATA_SOURCES.md](DATA_SOURCES.md) lists each one with its terms.
- **Publishers' own sites:** the sites you name, or a built-in list of who publishes what. Colchis looks at the start page, then the search index that Sphinx, MkDocs and mdBook manuals publish, the site's search form where `robots.txt` allows it, its index and A-to-Z pages, and its sitemap.
- **Open indexes:** Wikipedia and Mwmbl, plus Marginalia if you add its free key.

It does not scrape Google, Bing or any other engine that forbids it.

Some services give higher limits for a free key. None is needed, and `colchis doctor` names the variables. Mwmbl and Marginalia allow noncommercial use only, so set `COLCHIS_COMMERCIAL=1` for commercial work to leave them out.

## How it treats websites

Colchis sends one name to every site, `Colchis/0.3.1 (automated research tool)`. It obeys `robots.txt`, spaces its requests and waits when a site asks it to. It does not pretend to be a browser, solve CAPTCHAs or change address.

An empty result says why: a refusal, a page that needs JavaScript, a timeout, or no page that fits. A site that asks for a long pause between requests gets it, so searching that site can take up to 45 seconds.

If a site refuses, you get the reason and another route, which may be opening the page in your own browser:

> nodejs.org asks automated readers to stay out of this path in its robots.txt. Look for the same fact from an official API or another publisher.

## Pages are untrusted

- Requests to private, local and cloud-metadata addresses are blocked. The check applies to the address actually connected to and runs again after each redirect.
- Size, time and redirect limits apply to every request.
- PDFs are read in a separate process, inside a Bubblewrap sandbox where one is available. Chromium runs as a separate process whose traffic passes through the same address checks.
- Over MCP, page text sits between markers with a random tag, and the agent is told to treat it as data. This lowers the risk of a page steering an agent. It cannot remove it.

`colchis mcp` talks over standard input and output only. It opens no port, so it cannot serve as a public proxy.

## Measurements

Forty questions that Colchis had never been run on, asked once on 25 December 2026. They cover software, science, health, law, government figures, news, products and history.

| Search | Answer in the returned text | Publisher's own page among the results | Middle time |
| --- | --- | --- | --- |
| Question only | 19 of 40 | 8 of 40 | 3.1 s |
| Question and the publisher's site | 20 of 40 | 29 of 40 | 6.6 s |

- An answer counts when a pattern written beforehand matches the returned text. One of the 19 matched a passage about an older version of the test it was asked about.
- With the site named, 10 of the 20 misses returned nothing and said why. The other 10 returned pages without the answer.
- The two ways fail on different questions: 27 of 40 were answered by at least one.

Given the page that holds each answer, Colchis and [Trafilatura](https://github.com/adbar/trafilatura) 2.4.0 both returned the answer on 35 of 40, and Trafilatura's text was a quarter shorter. On the 60 questions used while building it, Colchis answers 48 with no site named, which shows how much tuning flatters a score.

Reading pages, next to other readers, on 30 December 2026. The 40 addresses were drawn at random: 21 linked from Hacker News, 11 cited by Wikipedia articles, and 8 PDFs of up to 40 pages. Five sentences were picked at random from what Chrome showed on each page, or from the PDF. The table counts how many came back. With `pdftotext` installed Colchis returned all 40 PDF sentences, but `pdftotext` also picked them, so the table has the figure without it.

| Reader | Web pages, of 160 | PDFs, of 40 | Pages with nothing back | Middle time |
| --- | --- | --- | --- | --- |
| [Firecrawl](https://www.firecrawl.dev) | 149 | 38 | 1 | 1.9 s |
| Colchis, with Chrome installed | 135 | 39 | 2 | 1.6 s |
| Colchis | 131 | 39 | 3 | 1.6 s |
| [Jina Reader](https://jina.ai/reader/), without a key | 130 | 39 | 5 | 2.9 s |
| Trafilatura | 127 | 0, it reads web pages only | 11 | 0.5 s |

Eight more pages turned Chrome itself away, so they are not in the table. Firecrawl returned six of them, Colchis and Jina two each, Trafilatura one. Colchis obeys `robots.txt` and does not get around a refusal. Jina gave nothing for three pages, one of these eight among them, because it was blocking those sites for everyone without a key; later tries that afternoon met the same block.

Checking references. ChatGPT wrote these 341 in 2023, and [Walters and Wilder](https://doi.org/10.1038/s41598-023-41032-5) looked up each one by hand. [HALLMARK](https://github.com/rpatrik96/hallmark) publishes them with the answers of other checkers. Colchis ran on 30 December 2026.

| Checker | Invented works caught, of 139 | Real works misquoted, of 30 | Sound references flagged, of 172 |
| --- | --- | --- | --- |
| GPT-5.1 with bibtex-updater | 139 | 20 | 7 |
| [bibtex-updater](https://github.com/rpatrik96/bibtexupdater) 1.4.0 | 139 | 18 | 13 |
| Colchis | 133 | 5 | 1, retracted in 2020 |

- A real work with a wrong journal, volume or co-author mostly counts as found. For 15 of the other 25, Colchis adds a note on what differs.
- The first run flagged 131 wrong references and 3 sound ones, and left 36 unanswered. It tripped over "and others" in BibTeX and stopped after 15 minutes. The table shows a run after those and smaller faults were mended.
- Of 97 made-up references that [GPTZero](https://gptzero.me/news/neurips) found in papers accepted at NeurIPS 2025, Colchis flags 87. Six more reached the list in pieces, with no title to look up.
- Thirteen published papers hold 663 references. Colchis finds 622, leaves 15 unchecked and flags 26: mostly software, reports, local journals, books and dead pages that no index has.

`bench/` holds the questions, pages, scripts and raw scores.

## Settings

| Variable | Meaning |
| --- | --- |
| `COLCHIS_DATA` | Cache folder. Default `~/.cache/colchis`. |
| `COLCHIS_CACHE_MB` | Largest cache size. Default 512. The oldest pages go first. |
| `COLCHIS_CONTACT` | An address to add to requests. Wikipedia then allows 200 requests a minute instead of 10. |
| `COLCHIS_COMMERCIAL` | Set to `1` to leave out noncommercial sources. |
| `HTTPS_PROXY`, `NO_PROXY` | A proxy to go through, and hosts to reach without it. |
| `SSL_CERT_FILE` | Certificates to trust instead of the built-in list. |

## Add a data source

A source is one TOML file. Put it in `~/.config/colchis/connectors/` to use it at once, or in `connectors/` to build it in:

```toml
title = "endoflife.date"
about = "Release dates and support ends of products."
home = "https://endoflife.date"
licence = "MIT"
terms = "https://endoflife.date/docs/api/v1/"

[[op]]
id = "product"
about = "Releases of one product."
params.name = { about = "Product name, e.g. postgresql." }
url = "https://endoflife.date/api/v1/products/{name}/"
items = "result.releases"
title = "{name}"
text = "Latest {latest.name}, released {latest.date}. Support ends {eolFrom}."
```

`colchis get endoflife.product name=postgresql` then returns records. A built-in source also needs a `sample` and an `expect` line, which `colchis check` uses, and `tools/notices.py` adds it to DATA_SOURCES.md.

```sh
cargo test                        # offline, with recorded replies
colchis check                     # asks each live service once
```

## Licence

MIT. The program was written from scratch and contains no Firecrawl code. Data from each source keeps its own terms.
