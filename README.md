# Colchis

Colchis reads the web for AI agents and people at a terminal. It turns pages and PDFs into clean Markdown, searches inside the sites you name, and fetches typed records from 44 public data sources. It runs on your machine as one program, with no account, key or fee.

```console
$ colchis search "What is the default max-age of a preflight response?" --sites developer.mozilla.org
$ colchis read https://www.rfc-editor.org/rfc/rfc9110.html --find "what does 422 mean"
$ colchis get pypi.package name=numpy
```

The same program is an MCP server, so an agent gets the same tools.

**What it is good at, and what it is not.** Colchis has no index of the whole web. Reading pages and searching a site you name work well. Open questions with no site named often fail: see [the measurements](#measurements). Shopping, local businesses, forums and social media are weak. When it finds nothing that fits, it says so instead of returning a near match.

## Install

Download an archive for Linux (x86-64) or macOS (Apple silicon) from [Releases](https://github.com/draconitic-labs/colchis/releases) and put `colchis` on your `PATH`. Or build it with Rust 1.91 or later and a C compiler, which the bundled SQLite needs:

```sh
cargo install --git https://github.com/draconitic-labs/colchis --locked
colchis doctor
```

`doctor` lists what works. Two features use programs you may already have: PDFs need `pdftotext` (from poppler), and `--render` needs Chromium or Chrome.

## Use it from an agent

Claude Code:

```sh
claude mcp add colchis -- colchis mcp
```

Any other MCP client:

```json
{ "mcpServers": { "colchis": { "command": "colchis", "args": ["mcp"] } } }
```

| Tool | What it does |
| --- | --- |
| `search` | Answers a question with passages, sources and dates. Name `sites` whenever you can guess the publisher. |
| `read` | Up to 10 pages or PDFs as Markdown, or only the passages that match `find`. |
| `map` | Lists a site's pages from its sitemap and links. |
| `crawl` | Reads a section of a site and keeps it for later searches. |
| `extract` | Pulls named fields out of a page with CSS selectors. |
| `library` | Finds a data source and shows how to call it. |
| `get` | Fetches typed records from that source. |

Every tool is also a command. Run `colchis --help`, and add `--json` for structured output.

## Where answers come from

`search` picks sources by the kind of question:

- **Official data services:** papers, packages, source code, security advisories, US law and regulations, company filings, clinical trials, statistics, places, weather and more. [DATA_SOURCES.md](DATA_SOURCES.md) lists each one with its terms.
- **Publishers' own sites:** a built-in list of who publishes what, followed through each site's own search, sitemap and links.
- **Open indexes:** Wikipedia and Mwmbl, plus Marginalia if you add its free key.

It does not scrape Google, Bing or any other engine that forbids it.

Some services give higher limits for a free key. None is needed, and `colchis doctor` names the variables. Mwmbl and Marginalia allow noncommercial use only, so set `COLCHIS_COMMERCIAL=1` for commercial work to leave them out.

## How it treats websites

Colchis sends one name to every site, `Colchis/0.1.0 (automated research tool)`. It obeys `robots.txt`, spaces its requests and waits when a site asks it to. It does not pretend to be a browser, solve CAPTCHAs or change address.

If a site refuses, you get the reason and another route, which may be opening the page in your own browser:

> nodejs.org asks automated readers to stay out of this path in its robots.txt. Look for the same fact from an official API or another publisher.

## Pages are untrusted

- Requests to private, local and cloud-metadata addresses are blocked. The check applies to the address actually connected to and runs again after each redirect.
- Size, time and redirect limits apply to every request.
- PDFs are read inside a Bubblewrap sandbox where one is available. Chromium runs as a separate process whose traffic passes through the same address checks.
- Over MCP, page text sits between markers with a random tag, and the agent is told to treat it as data. This lowers the risk of a page steering an agent. It cannot remove it.

`colchis mcp` talks over standard input and output only. It opens no port, so it cannot serve as a public proxy.

## Measurements

@RESULTS@

`bench/` holds the questions, answers and scripts.

## Settings

| Variable | Meaning |
| --- | --- |
| `COLCHIS_DATA` | Cache folder. Default `~/.cache/colchis`. |
| `COLCHIS_CACHE_MB` | Largest cache size. Default 512. The oldest pages go first. |
| `COLCHIS_CONTACT` | An address to add to requests. Wikipedia then allows 200 requests a minute instead of 10. |
| `COLCHIS_COMMERCIAL` | Set to `1` to leave out noncommercial sources. |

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

`colchis get endoflife.product name=postgresql` then returns records. A built-in source also needs a `sample` and an `expect` line, which the live test uses, and `tools/notices.py` adds it to DATA_SOURCES.md.

```sh
cargo test                        # offline, with recorded replies
cargo test -- --ignored           # asks each live service once
```

## Licence

MIT. The program was written from scratch and contains no Firecrawl code. Data from each source keeps its own terms.
