# Unit tests for the dependency rules, run by `conftest verify`.
#
# The real manifests hold none of the shapes these rules exist to reject -- a dependency on an internal crate, an
# `et-` dependency of the standalone crate, a test-support crate outside a dev table, or any of them reached through a
# `package` rename -- so a run over them
# proves only that the rules stay quiet. The cases are fed in synthetically here instead.
package cargo_test

import data.cargo

depends_on_internal(msgs, name) if {
	some msg in msgs
	contains(msg, $"depends on internal crate \"{name}\"")
}

clap_flagged(msgs, path) if {
	some msg in msgs
	contains(msg, $"{path}: services take no command-line arguments")
}

test_a_service_may_not_depend_on_clap_in_any_table if {
	normal := member("services/a/Cargo.toml", {"dependencies": {"clap": {"workspace": true}}})
	dev := member("services/b/Cargo.toml", {"dev-dependencies": {"clap": {"workspace": true}}})
	normal_msgs := cargo.deny with input as normal
	clap_flagged(normal_msgs, "services/a/Cargo.toml")
	dev_msgs := cargo.deny with input as dev
	clap_flagged(dev_msgs, "services/b/Cargo.toml")
}

test_a_renamed_clap_is_still_clap if {
	contents := {"dependencies": {"args": {"package": "clap", "version": "4"}}}
	msgs := cargo.deny with input as member("services/a/Cargo.toml", contents)
	clap_flagged(msgs, "services/a/Cargo.toml")
}

# A utility is a command-line tool, so clap stays its to use, as does any non-clap crate in a service.
test_clap_is_allowed_outside_services if {
	utility := member("utilities/cli/Cargo.toml", {"dependencies": {"clap": {"workspace": true}}})
	service := member("services/a/Cargo.toml", {"dependencies": {"clap-sys": {"workspace": true}}})
	utility_msgs := cargo.deny with input as utility
	not clap_flagged(utility_msgs, "utilities/cli/Cargo.toml")
	service_msgs := cargo.deny with input as service
	not clap_flagged(service_msgs, "services/a/Cargo.toml")
}

standalone_flagged(msgs, name) if {
	some msg in msgs
	contains(msg, $"must not depend on this repo's \"{name}\"")
}

test_a_dependency_on_an_internal_crate_is_rejected_in_any_table if {
	contents := {
		"dependencies": {"int-wasm-cov-wrapper": {"workspace": true}},
		"dev-dependencies": {"et-int-gen": {"workspace": true}},
	}
	msgs := cargo.deny with input as member("services/a/Cargo.toml", contents)
	depends_on_internal(msgs, "int-wasm-cov-wrapper")
	depends_on_internal(msgs, "et-int-gen")
}

# The marker test is a prefix, so a third-party name that merely contains `int-` passes.
test_a_name_merely_containing_int_is_not_internal if {
	contents := {"dependencies": {"color-print-proc-macro": {"workspace": true}}}
	msgs := cargo.deny with input as member("services/a/Cargo.toml", contents)
	not depends_on_internal(msgs, "color-print-proc-macro")
}

test_the_standalone_crate_may_not_depend_on_an_et_crate if {
	contents := {
		"package": {"name": "et-actix-web-config"},
		"dependencies": {"et-org": {"workspace": true}, "serde": {"workspace": true}},
	}
	msgs := cargo.deny with input as member("libs/actix-web-config/Cargo.toml", contents)
	standalone_flagged(msgs, "et-org")
	not standalone_flagged(msgs, "serde")
}

test_any_other_crate_may_depend_on_an_et_crate if {
	contents := {"package": {"name": "et-ws-server"}, "dependencies": {"et-actix-web-config": {"workspace": true}}}
	msgs := cargo.deny with input as member("services/ws-server/Cargo.toml", contents)
	not standalone_flagged(msgs, "et-actix-web-config")
}

# A key that renames its package is judged by the package it names, not by the key.
test_a_rename_on_the_member_entry_is_resolved if {
	contents := {
		"package": {"name": "et-actix-web-config"},
		"dependencies": {"org": {"package": "et-org", "version": "0.2"}},
		"dev-dependencies": {"wrapper": {"package": "int-wasm-cov-wrapper", "version": "0.1"}},
	}
	msgs := cargo.deny with input as member("libs/actix-web-config/Cargo.toml", contents)
	standalone_flagged(msgs, "et-org")
	depends_on_internal(msgs, "int-wasm-cov-wrapper")
}

test_a_rename_on_the_inherited_workspace_entry_is_resolved if {
	root := {"path": "Cargo.toml", "contents": {"workspace": {"dependencies": {
		"org": {"package": "et-org", "path": "libs/org", "version": "0.2.0"},
		"gen": {"package": "et-int-gen", "path": "utilities/int-gen", "version": "0.1.0"},
	}}}}
	crate := {"path": "libs/actix-web-config/Cargo.toml", "contents": {
		"package": {"name": "et-actix-web-config"},
		"dependencies": {"org": {"workspace": true}, "gen": {"workspace": true}},
	}}
	msgs := cargo.deny with input as [root, crate]
	standalone_flagged(msgs, "et-org")
	depends_on_internal(msgs, "et-int-gen")
}

support_crate_flagged(msgs, name) if {
	some msg in msgs
	contains(msg, $"test-support crate \"{name}\" may only be a dev-dependency")
}

crate_with(name, contents) := member("services/a/Cargo.toml", object.union({"package": {"name": name}}, contents))

test_a_test_support_crate_in_a_normal_table_is_rejected if {
	contents := {"dependencies": {"et-test-helpers": {"workspace": true}, "et-ws-test-server": {"workspace": true}}}
	msgs := cargo.deny with input as crate_with("et-ws-service", contents)
	support_crate_flagged(msgs, "et-test-helpers")
	support_crate_flagged(msgs, "et-ws-test-server")
}

test_a_test_support_crate_in_a_build_or_target_table_is_rejected if {
	build := crate_with("et-ws-service", {"build-dependencies": {"et-test-otlp": {"workspace": true}}})
	build_msgs := cargo.deny with input as build
	support_crate_flagged(build_msgs, "et-test-otlp")
	target := {"target": {"cfg(unix)": {"dependencies": {"et-test-nats": {"workspace": true}}}}}
	target_msgs := cargo.deny with input as crate_with("et-ws-service", target)
	support_crate_flagged(target_msgs, "et-test-nats")
}

test_a_renamed_test_support_crate_is_still_rejected if {
	contents := {"dependencies": {"helpers": {"package": "et-test-helpers", "version": "0.2"}}}
	msgs := cargo.deny with input as crate_with("et-ws-service", contents)
	support_crate_flagged(msgs, "et-test-helpers")
}

test_a_test_support_crate_is_allowed_as_a_dev_dependency if {
	contents := {
		"dev-dependencies": {"et-test-helpers": {"workspace": true}, "et-ws-test-server": {"workspace": true}},
		"target": {"cfg(unix)": {"dev-dependencies": {"et-test-nats": {"workspace": true}}}},
	}
	msgs := cargo.deny with input as crate_with("et-ws-service", contents)
	not support_crate_flagged(msgs, "et-test-helpers")
	not support_crate_flagged(msgs, "et-ws-test-server")
	not support_crate_flagged(msgs, "et-test-nats")
}

# One test-support crate may build on another, and a name merely containing `test` is not one.
test_a_test_support_crate_may_depend_on_another if {
	contents := {"dependencies": {"et-test-helpers": {"workspace": true}, "et-testing-tool": {"workspace": true}}}
	support_msgs := cargo.deny with input as crate_with("et-ws-test-server", contents)
	not support_crate_flagged(support_msgs, "et-test-helpers")
	other_msgs := cargo.deny with input as crate_with("et-ws-service", contents)
	not support_crate_flagged(other_msgs, "et-testing-tool")
}

mock_flagged(msgs) if {
	some msg in msgs
	contains(msg, "test-only feature \"et-rest-client/mock\"")
}

test_the_mock_feature_in_a_normal_or_target_table_is_rejected if {
	normal := crate_with("et-ws-service", {"dependencies": {"et-rest-client": {"workspace": true, "features": ["mock"]}}})
	normal_msgs := cargo.deny with input as normal
	mock_flagged(normal_msgs)
	target := {"target": {"cfg(unix)": {"build-dependencies": {"et-rest-client": {"features": ["mock"]}}}}}
	target_msgs := cargo.deny with input as crate_with("et-ws-service", target)
	mock_flagged(target_msgs)
}

test_the_mock_feature_on_the_workspace_entry_is_rejected if {
	root := {"path": "Cargo.toml", "contents": {"workspace": {"dependencies": {
		"et-rest-client": {"path": "generated/rust-rest", "features": ["mock"]},
	}}}}
	msgs := cargo.deny with input as [root]
	mock_flagged(msgs)
}

test_the_mock_feature_through_a_features_entry_is_rejected if {
	contents := {
		"dependencies": {"rest": {"package": "et-rest-client", "version": "0.2", "optional": true}},
		"features": {"testing": ["rest?/mock"]},
	}
	msgs := cargo.deny with input as crate_with("et-ws-service", contents)
	mock_flagged(msgs)
}

test_the_mock_feature_is_allowed_from_a_dev_table_and_other_features_anywhere if {
	contents := {
		"dependencies": {"et-rest-client": {"workspace": true, "features": ["tracing"]}},
		"dev-dependencies": {"et-rest-client": {"workspace": true, "features": ["mock"]}},
		"features": {"otel": ["et-rest-client/tracing"]},
	}
	msgs := cargo.deny with input as crate_with("et-ws-service", contents)
	not mock_flagged(msgs)
}
