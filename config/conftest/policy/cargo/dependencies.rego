# Which crates may depend on which, over the same `--combine` Cargo.toml input as the rest of `package cargo`.
# It shares that package, and so the `dep` triples and `is_member` from the policy beside it, and runs in the same
# `--namespace cargo` evaluation.
package cargo

import data.paths

# An internal crate is one whose name carries the int- marker, as a prefix or after this repo's own `et-`.
# A plain substring test would also catch third-party names such as `color-print-proc-macro`.
internal_crate_name(name) if startswith(name, "int-")

internal_crate_name(name) if startswith(name, "et-int-")

# The package a dependency entry names: its own `package` rename, else the one on the workspace entry it inherits.
# A key can name a different package -- `other = { package = "et-org" }` -- so the key alone would let a rule be
# evaded by renaming. Members must inherit through `workspace = true`, so the rename usually sits on the root entry.
dep_package(_, spec) := spec.package if dep_package_renamed(spec)

dep_package(name, spec) := workspace_package_rename[name] if {
	not dep_package_renamed(spec)
	is_object(spec)
	spec.workspace == true
}

dep_package(name, spec) := name if {
	not dep_package_renamed(spec)
	not inherits_rename(name, spec)
}

dep_package_renamed(spec) if {
	is_object(spec)
	is_string(spec.package)
}

inherits_rename(name, spec) if {
	is_object(spec)
	spec.workspace == true
	workspace_package_rename[name]
}

# Each root [workspace.dependencies] key that renames its package, mapped to the package it names.
workspace_package_rename[name] := spec.package if {
	some file in paths.files
	file.path == "Cargo.toml"
	some name, spec in file.contents.workspace.dependencies
	is_object(spec)
	is_string(spec.package)
}

# No crate may depend on an internal one.
# An internal crate is unpublished by construction, so a dependency on it either breaks the dependent's publish or
# ties an unpublished build tool into a crate's graph.
deny contains msg if {
	some [path, name, spec] in dep
	path != "Cargo.toml"
	pkg := dep_package(name, spec)
	internal_crate_name(pkg)
	msg := $"{path}: depends on internal crate \"{pkg}\"; no crate may depend on an int- crate"
}

# A test-support crate is `et-test-*`, or any other `et-` crate with `test` as a word of its name.
# `et-ws-test-server` is the one of the second kind.
is_test_support_crate(name) if regex.match(`^et-(?:[a-z0-9]+-)*test(?:-[a-z0-9]+)*$`, name)

# Every dependency a member crate takes outside a dev table, as [path, crate, name, spec].
non_dev_dep contains [file.path, file.contents.package.name, name, spec] if {
	some file in paths.files
	is_member(file)
	some table in {"dependencies", "build-dependencies"}
	some name, spec in file.contents[table]
}

non_dev_dep contains [file.path, file.contents.package.name, name, spec] if {
	some file in paths.files
	is_member(file)
	some tgt in file.contents.target
	some table in {"dependencies", "build-dependencies"}
	some name, spec in tgt[table]
}

# A test-support crate may be only a dev-dependency, except of another test-support crate.
# Those crates carry no compatibility guarantee and exist only to build this repo's tests, so one in a normal or build
# table would ship test scaffolding in the dependent's graph and tie its published API to crates that may change at
# any time.
deny contains msg if {
	some [path, crate, name, spec] in non_dev_dep
	pkg := dep_package(name, spec)
	is_test_support_crate(pkg)
	not is_test_support_crate(crate)
	msg := $"{path}: test-support crate \"{pkg}\" may only be a dev-dependency of \"{crate}\""
}

# Features of published crates that exist only for tests, by crate.
dev_only_features := {"et-rest-client": {"mock"}}

# The features a dependency spec turns on.
spec_features(spec) := {f | some f in spec.features} if is_object(spec)

# A test-only feature may be turned on only from a dev table.
deny contains msg if {
	some [path, _, name, spec] in non_dev_dep
	pkg := dep_package(name, spec)
	some feature in (spec_features(spec) & dev_only_features[pkg])
	msg := $"{path}: test-only feature \"{pkg}/{feature}\" may only be enabled from a dev table"
}

# A test-only feature must not be set on the root workspace entry.
# Every table inherits that entry, so a feature set there reaches normal dependencies too.
deny contains msg if {
	some file in paths.files
	file.path == "Cargo.toml"
	some name, spec in file.contents.workspace.dependencies
	pkg := dep_package(name, spec)
	some feature in (spec_features(spec) & dev_only_features[pkg])
	msg := $"Cargo.toml: test-only feature \"{pkg}/{feature}\" must not be set on the workspace entry"
}

# A crate's own `[features]` can also turn one on, through a `<dep>/<feature>` or `<dep>?/<feature>` entry.
# Cargo only lets those name a normal dependency, so any such entry outside the crate that owns the feature counts.
deny contains msg if {
	some file in paths.files
	is_member(file)
	some enables in file.contents.features
	some entry in enables
	parts := split(entry, "/")
	count(parts) == 2
	key := trim_suffix(parts[0], "?")
	some [path, name, spec] in dep
	path == file.path
	name == key
	pkg := dep_package(name, spec)
	pkg != file.contents.package.name
	parts[1] in dev_only_features[pkg]
	msg := $"{path}: test-only feature \"{pkg}/{parts[1]}\" may only be enabled from a dev table"
}

# Crates written to be used outside this repository, which therefore take no dependency on this repo's own `et-` ones.
# Pulling one in would drag this project's internals into every consumer's build.
standalone_crates := {"et-actix-web-config"}

# A standalone crate must not depend on any of this repo's `et-` crates.
deny contains msg if {
	some file in paths.files
	is_member(file)
	crate := file.contents.package.name
	crate in standalone_crates
	some [path, name, spec] in dep
	path == file.path
	pkg := dep_package(name, spec)
	startswith(pkg, "et-")
	msg := $"{path}: standalone crate \"{crate}\" must not depend on this repo's \"{pkg}\""
}

# No crate under services/ may depend on clap.
# A service reads all of its configuration from the environment through serde-env: that is the one interface every
# way it is deployed here -- compose, k3s, process-compose, mise -- sets the same way, where a flag has to be threaded
# through each one's command line separately, and it keeps the whole surface in one generated list in `HELP.md`.
deny contains msg if {
	some [path, name, spec] in dep
	startswith(path, "services/")
	dep_package(name, spec) == "clap"
	msg := $"{path}: services take no command-line arguments; read the setting from the environment through serde-env"
}
