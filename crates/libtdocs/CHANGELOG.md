# Changelog

## 0.2.0 (4 December 2026)

- Lines of code blocks are marked as such (`Kind::Code`), so that they can be set apart.
- Wiki links show their label and keep their target: `Row` and `Extras` have a new `links` field.
- Footnotes become numbered notes; plain Mermaid sequence diagrams and `RL`/`BT` flowcharts are drawn.
- HTML is also read from `role="main"` or a lone `<article>`.
- A word that exactly fills a wrapped row stays on it.

## 0.1.0 (4 December 2026)

First release: Markdown and HTML conversion, packs and search, layout of pages into rows and spans.
Aligned tables, callouts, simple Mermaid flowcharts, emphasis and picture references.
Branching flowcharts, lists inside callouts, HTML read from `<main>` when present.
A damaged search index is refused instead of causing a panic.
