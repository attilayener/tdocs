# libtdocs

A library that changes Markdown and HTML into terminal pages that you can search. It converts, packs, searches and arranges the pages. The [`tdocs`](https://github.com/tung1883/tdocs) command uses this library.

```rust
let page = libtdocs::markdown::convert("# Title\n\nSome *text*.", "title.md", "title");
assert!(page.contains("Some text."));
```

| Module | Function |
|---|---|
| `markdown`, `html` | Change a document into page text. |
| `index` | Makes a pack from pages, opens the pack, and finds pages and sections. |
| `searchidx` | The search index on the disk. |
| `diagram` | Changes simple Mermaid flowcharts into drawings made of box characters. |
| `style` | Keeps bold, italic, code and pictures apart from the page text. |
| `render` | Changes a page and a width into screen rows, then into marked spans. It does not use terminal types. |
| `format` | The page format. |

## Limits

- Tables do not have aligned columns. Links lose their addresses. The library removes images.
- Callouts, wiki links, math and diagrams stay as the author wrote them.
- The library counts the width in characters. Thus wide characters use more space than the count shows.
- The library does not include PDF functions.

Before version 1.0, a new minor version can change the API.

## License

MIT or Apache-2.0. You can select the license.
