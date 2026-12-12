# Many changes at once

`specpnt apply FILE` runs a JSON list of operations as one change. All of them land, or none do:

```json
[
  {"op": "add_area", "code": "NAV", "title": "keyboard and navigation"},
  {"op": "add_requirement", "area": "NAV", "statement": "Every function is reachable from the keyboard.", "milestone": "M0"},
  {"op": "build", "ids": ["SAFE-001", "SAFE-002"], "note": "tests/safety.rs"}
]
```

The operations are the MCP tools, and each CLI command is one of them: `requirement edit` is `edit_requirement`, `show` is `show`. `specpnt tools` lists them with their arguments.
