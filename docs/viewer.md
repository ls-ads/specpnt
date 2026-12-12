# The viewer

`specpnt` with no command opens it. It has six views: requirements, decisions, roadmap, documents, areas and history. It follows the database live, so a change an agent makes appears as it lands. Changes made here are revisions like any other. The keys are the datapnt family's:

| Key | |
|---|---|
| `gt` `gT`, `3gt` | next and previous view; view 3 |
| `j` `k`, `gg` `G`, `0` | move; counts work: `5j`, `12gg` |
| `Ctrl-d` `Ctrl-u`, `Tab` | half a page; switch between list and detail |
| `/`, `n` `N` | find, next and previous match |
| `f`, `[` `]` | filter by status; by area |
| `a`, `e`, `E` | add or edit in your `$VISUAL` / `$EDITOR`; the project |
| `A`, `B`, `D`, `P` | accept, build (with proof), drop (with reason), back to proposed |
| `p` | next priority |
| `u` | undo the selected item's last change, or the selected revision |
| `m` | the message for the next change |
| `c` | check the spec |
| `s`, `S` | commit now; commit and push |
| `Ctrl-l` | redraw and read the spec again |
| `?` | every key |

Colours follow the siblings: Catppuccin Mocha by default, any built-in theme or slot in `colors.ini` in specpnt's config folder, and `NO_COLOR`.
