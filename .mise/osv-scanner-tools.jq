# One `<tool>=<graph directory>` line per npm: and pipx: tool in a mise lockfile, with nothing after `=` if it has none.
.tools
| to_entries[]
| select(.key | startswith("npm:") or startswith("pipx:"))
| .key as $tool
| .value[]
| $tool + "=" + ((.aube // .uv // {}).path // "")
