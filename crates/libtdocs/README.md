# libtdocs

Turn Markdown and HTML into searchable terminal pages: convert, pack, search and lay out. It is the library behind the [`tdocs`](https://github.com/tung1883/tdocs) command.

```rust
let page = libtdocs::markdown::convert("# Title\n\nSome *text*.", "title.md", "title");
assert!(page.contains("Some text."));
```

| Module | Does |
|---|---|
| `markdown`, `html` | a document to page text |
| `index` | builds a pack from pages, opens it, finds pages and sections |
| `searchidx` | the on-disk search index |
| `diagram` | simple Mermaid flowcharts to box drawings |
| `style` | bold, italic, code and pictures, kept beside the page text |
| `render` | a page and a width to screen rows, and rows to marked spans, with no terminal types |
| `format` | the page format |

## Limits

- Tables are not aligned in columns; links lose their address; images are dropped.
- Callouts, wiki links, math and diagrams stay as written.
- Widths are counted in characters, so wide characters take more room than counted.
- PDF is not part of the library.

Before 1.0 the API may change between minor versions.

Licensed under MIT or Apache-2.0, as you choose.
