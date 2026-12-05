# tdocs

tdocs shows documentation in your terminal, in the style of man pages. These commands show how to use it:

    tdocs pack install all          # or pick: c js py rust go zig (check tdocs pack list for all packages)
    tdocs pack install @devops      # or a whole group (tdocs pack list shows them)
    tdocs c printf                  # a page (tdocs sprintf works too)
    tdocs ts narrowing              # jump to a section
    tdocs -k type guard             # search something
    tdocs -k proxy_pass -t nginx    # restrict to a pack/topic; -n max, --all, --by-page
    tdocs list c                    # pages of a topic
    tdocs -g 'errdefer|@panic' -t zig   # grep: every line matching the regex (-p page, -s/-i case, -w word, -F plain text)
    tdocs -f operators              # find pages by name or title

In a page, the keys operate as in vim: `5j`, `gg`/`G`, `:42`, `H`/`M`/`L`, `zt`/`zz`/`zb`, `{`/`}`, `/regex` and `?regex` (smartcase),
`:set nu` and `:set rnu` (tdocs saves these settings). Use `:grep words` (or `S`) to search all pages. Use `:open name` (or `O`) to go to a page. Push `F1` to see all the keys.

## Your own notes

```
tdocs add DIRECTORY --name notes   # a folder of .md/.html/.pdf files (Obsidian vaults work too)
tdocs add page.html --name page    # a single .md/.html/.pdf file
tdocs add https://example.com/post # a url (html or pdf); name derived from it unless --name given
tdocs add w3s.zip                  # a ready-made pack zip (man/ inside), kept as a local pack
tdocs notes                        # pick a note;  tdocs notes <note> [section]
tdocs pack update                  # re-imports local packs from their source (re-fetches urls)
tdocs pack remove notes
```

**Note:**

- tdocs copies your notes into a local pack in the data directory. It does not change the source.
- It ignores hidden folders, such as `.obsidian` and `.git`.

## Install

Download a program for Linux (x64), Windows (x64) or macOS (Apple silicon) from the [releases](https://github.com/tung1883/tdocs/releases). As an alternative, use Homebrew:

```
brew install tung1883/tap/tdocs
```

You can also build it with Rust: `cargo install --git https://github.com/tung1883/tdocs --locked`.

## Page layout

Your Markdown, HTML and PDF files keep their headings, bold text, italic text and code:

- Code blocks are on a shaded panel.
- Tables keep their columns at each window width.
- Callouts keep their bar.
- tdocs draws simple Mermaid flowcharts as boxes.
- Terminals with 24-bit color show local pictures.
- tdocs reads a PDF with two columns one column at a time.

You can use the mouse in a page:

- Turn the wheel to scroll.
- Drag to select lines. To copy them, push `y` or click the right button.
- Double-click a `[[link]]` to go to it. Double-click a word to search for it.
- Click the status bar to see the list of sections.

To give the mouse back to the terminal, use `:set nomouse`.

## Library

[`crates/libtdocs`](crates/libtdocs) contains the converters, the pack format, the search and the layout. It has no terminal code.

## Build the documentation from source

Git does not contain all the packs in `docs/`. On Linux, macOS or Windows, you need Python 3.8 or later, git and curl:

```
python -m pip install -r tools/requirements.txt   # pyyaml, only used for the docker pack
python tools/import_all.py --missing               # download and convert every pack that is not there yet
python tools/import_all.py --list                  # or pick: python tools/import_all.py lua zig
python tools/build_packs.py                        # zip the packs into dist/
```

The scripts get all the data from the original sources. They do not read data from your computer. If an import fails, the old folder stays.

## Sources and licenses

The tdocs code has the MIT license.