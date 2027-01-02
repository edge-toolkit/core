# One `<module directory>=<tool>=<locked version>` line per tool whose postinstall rebuilds it.
# Reads `.mise/config.toml`, with the lockfile beside it bound to `$lock`. A postinstall gives its arguments either in
# place or as a var of their own.
"{{ vars.go_rebuild }} " as $rebuild
| .vars as $vars
| .tools
| to_entries[]
| select(.value | type == "object" and ((.postinstall // "") | startswith($rebuild)))
| .key as $tool
| (.value.postinstall | ltrimstr($rebuild)) as $given
| (if $given | startswith("{{ vars.") then $vars[$given | ltrimstr("{{ vars.") | rtrimstr(" }}")] else $given end)
| (split(" ")[0]) + "=" + $tool + "=" + $lock[0].tools[$tool][0].version
