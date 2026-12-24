# Unit tests for the one-Maven-server policy, run by `conftest verify`.
#
# The real task only sees builds already on the mirror, which looks the same as a rule that never matches.
package maven_repositories_test

import data.maven_repositories

mirror := "https://maven-central.storage-download.googleapis.com/maven2/"

lines(texts) := [{"Kind": "Path", "Original": text, "Value": text} | some text in texts]

file(path, texts) := {"path": path, "contents": lines(texts)}

maven(url) := $"        maven(\"{url}\")"

settings(url) := file(
	"modules/web/k/settings.gradle.kts",
	["pluginManagement {", "    repositories {", maven(url), "    }", "}"],
)

build(texts) := file("modules/web/k/build.gradle.kts", texts)

pom(repositories_id, plugin_id) := file("pom.xml", pom_texts(repositories_id, plugin_id))

pom_texts(repositories_id, plugin_id) := [
	"  <repositories>",
	"    <repository>",
	$"      <id>{repositories_id}</id>",
	$"      <url>{mirror}</url>",
	"    </repository>",
	"  </repositories>",
	"  <pluginRepositories>",
	"    <pluginRepository>",
	$"      <id>{plugin_id}</id>",
	$"      <url>{mirror}</url>",
	"    </pluginRepository>",
	"  </pluginRepositories>",
]

init_script(texts) := file("config/central-mirror.init.gradle.kts", texts)

reports(msgs, fragment) if {
	some msg in msgs
	contains(msg, fragment)
}

test_builds_on_the_one_mirror_are_accepted if {
	count(maven_repositories.deny) == 0 with input as [
		settings(mirror),
		build(["repositories {", maven(mirror), "    google()", "}"]),
		pom("central", "central"),
		init_script([$"val centralMirror = uri(\"{mirror}\")", "    maven(centralMirror)", "    gradlePluginPortal()"]),
	]
}

test_a_second_server_is_flagged if {
	msgs := maven_repositories.deny with input as [
		settings(mirror),
		build(["repositories { maven(\"https://maven.example.org/m2/\") }"]),
	]
	reports(msgs, "build.gradle.kts:1: names the repository https://maven.example.org/m2/")
	reports(msgs, "resolves from one server")
}

test_central_named_outright_is_flagged if {
	msgs := maven_repositories.deny with input as [settings("https://repo.maven.apache.org/maven2/")]
	reports(msgs, "names https://repo.maven.apache.org/maven2/; resolve from the Central mirror")
}

test_the_portal_named_outright_is_flagged if {
	msgs := maven_repositories.deny with input as [settings("https://plugins.gradle.org/m2/")]
	reports(msgs, "names https://plugins.gradle.org/m2/")
}

test_maven_central_called_is_flagged if {
	msgs := maven_repositories.deny with input as [settings(mirror), build(["repositories { mavenCentral() }"])]
	reports(msgs, "build.gradle.kts:1: calls mavenCentral()")
}

test_jcenter_called_is_flagged if {
	msgs := maven_repositories.deny with input as [settings(mirror), build(["    jcenter()"])]
	reports(msgs, "calls jcenter()")
}

test_the_portal_called_outside_the_init_script_is_flagged if {
	msgs := maven_repositories.deny with input as [settings(mirror), build(["    gradlePluginPortal()"])]
	reports(msgs, "calls gradlePluginPortal()")
}

test_maven_central_called_in_the_init_script_is_flagged if {
	msgs := maven_repositories.deny with input as [settings(mirror), init_script(["    mavenCentral()"])]
	reports(msgs, "central-mirror.init.gradle.kts:1: calls mavenCentral()")
}

test_settings_naming_no_repository_are_flagged if {
	msgs := maven_repositories.deny with input as [file("modules/web/k/settings.gradle.kts", ["rootProject.name = \"k\""])]
	reports(msgs, "settings.gradle.kts: names no plugin repository")
}

test_groovy_naming_central_is_flagged if {
	msgs := maven_repositories.deny with input as [
		settings(mirror),
		file("modules/k/build.gradle", ["repositories {", "    maven { url 'https://repo.maven.apache.org/maven2/' }", "}"]),
	]
	reports(msgs, "build.gradle:2: names https://repo.maven.apache.org/maven2/")
}

test_groovy_and_kotlin_url_forms_naming_the_mirror_are_accepted if {
	builds := [
		settings(mirror),
		file("modules/k/build.gradle", [
			"repositories {",
			$"    maven \{ url '{mirror}' }",
			$"    maven \{ url = \"{mirror}\" }",
			"}",
		]),
		build(["repositories {", $"    maven \{ url = uri(\"{mirror}\") }", $"    setUrl(\"{mirror}\")", "}"]),
	]
	count(maven_repositories.deny) == 0 with input as builds
	count(maven_repositories.repository_urls) == 5 with input as builds
}

test_a_url_outside_a_repositories_block_is_not_a_server if {
	count(maven_repositories.deny) == 0 with input as [
		settings(mirror),
		build(["val url = \"https://example.org/docs/\"", "tasks.register(\"docs\") { url \"https://example.org/\" }"]),
	]
}

test_settings_naming_the_mirror_on_one_line_are_accepted if {
	count(maven_repositories.deny) == 0 with input as [file(
		"modules/k/settings.gradle.kts",
		[$"pluginManagement \{ repositories \{ maven(\"{mirror}\") } }"],
	)]
}

test_settings_whose_one_line_plugin_management_names_no_repository_are_flagged if {
	msgs := maven_repositories.deny with input as [file("modules/k/settings.gradle.kts", [
		"pluginManagement { }",
		$"dependencyResolutionManagement \{ repositories \{ maven(\"{mirror}\") } }",
	])]
	reports(msgs, "settings.gradle.kts: names no plugin repository")
}

test_a_commented_out_central_id_does_not_replace_central if {
	commented := [line | some text in pom_texts("mirror", "mirror"); line := replace(
		text,
		"<id>mirror</id>",
		"<id>mirror</id><!-- was <id>central</id> -->",
	)]
	msgs := maven_repositories.deny with input as [file("pom.xml", commented)]
	reports(msgs, "pom.xml: its <repositories> does not replace `central`")
	reports(msgs, "pom.xml: its <pluginRepositories> does not replace `central`")
}

# A POM whose <repositories> holds [inside], and whose <pluginRepositories> replaces Central.
pom_holding(inside) := file("pom.xml", array.flatten([
	"  <repositories>",
	inside,
	"  </repositories>",
	array.slice(pom_texts("central", "central"), 6, 12),
]))

test_a_central_id_inside_a_multi_line_comment_does_not_replace_central if {
	inside := ["    <!--", "      <id>central</id>", "    -->", $"    <url>{mirror}</url>"]
	msgs := maven_repositories.deny with input as [pom_holding(inside)]
	reports(msgs, "pom.xml: its <repositories> does not replace `central`")
	count([msg | some msg in msgs; contains(msg, "<pluginRepositories>")]) == 0
}

test_a_central_id_closing_the_comment_the_line_before_opened_does_not_replace_central if {
	inside := ["    <!--", "      <id>central</id> -->", $"    <url>{mirror}</url>"]
	msgs := maven_repositories.deny with input as [pom_holding(inside)]
	reports(msgs, "pom.xml: its <repositories> does not replace `central`")
}

test_a_url_between_two_comments_on_one_line_is_read if {
	inside := ["    <!--", "      old -->  <url>https://repo1.maven.org/maven2/</url> <!-- new -->"]
	msgs := maven_repositories.deny with input as [pom_holding(inside)]
	reports(msgs, "pom.xml:3: names https://repo1.maven.org/maven2/")
}

test_a_repositories_block_closed_with_a_trailing_comment_is_read if {
	every closing in ["} // repositories", "} /* repositories */"] {
		msgs := maven_repositories.deny with input as [
			settings(mirror),
			file("modules/k/build.gradle", [
				"repositories {",
				"    maven { url 'https://repo.maven.apache.org/maven2/' }",
				closing,
			]),
		]
		reports(msgs, "build.gradle:2: names https://repo.maven.apache.org/maven2/")
	}
}

test_a_closing_tag_inside_a_comment_does_not_end_the_block if {
	inside := ["    <!--", "  </repositories>", "    -->", "    <url>https://repo1.maven.org/maven2/</url>"]
	msgs := maven_repositories.deny with input as [pom_holding(inside)]
	reports(msgs, "pom.xml:5: names https://repo1.maven.org/maven2/")
}

test_a_block_commented_out_whole_is_not_read if {
	msgs := maven_repositories.deny with input as [file("pom.xml", array.flatten([
		"  <!--",
		"  <repositories>",
		"    <url>https://repo1.maven.org/maven2/</url>",
		"  </repositories>",
		"  -->",
		array.slice(pom_texts("central", "central"), 6, 12),
	]))]
	count([msg | some msg in msgs; contains(msg, "repo1.maven.org")]) == 0
	count([msg | some msg in msgs; contains(msg, "no line closes")]) == 0
}

test_a_block_whose_end_cannot_be_found_is_flagged if {
	msgs := maven_repositories.deny with input as [
		settings(mirror),
		file("modules/k/build.gradle", ["repositories {", "    maven { url 'https://example.org/' }", "  }"]),
	]
	reports(msgs, "build.gradle:1: no line closes this block with }")
}

test_a_pom_replacing_central_on_one_line_is_accepted if {
	repository := $"<repository><id>central</id><url>{mirror}</url></repository>"
	plugin := $"<pluginRepository><id>central</id><url>{mirror}</url></pluginRepository>"
	count(maven_repositories.deny) == 0 with input as [file("pom.xml", [
		$"  <repositories>{repository}</repositories>",
		$"  <pluginRepositories>{plugin}</pluginRepositories>",
	])]
}

test_a_uri_that_names_no_repository_is_not_a_server if {
	count(maven_repositories.deny) == 0 with input as [
		settings(mirror),
		build(["val docs = uri(\"https://example.org/docs/\")"]),
	]
}

test_a_call_in_a_comment_is_not_a_call if {
	count(maven_repositories.deny) == 0 with input as [
		settings(mirror),
		build([
			"// Never mavenCentral(), which CI is throttled by.",
			"/* nor jcenter() */",
			"/*",
			" * gradlePluginPortal()",
			" */",
		]),
	]
}

test_groovy_settings_naming_no_repository_are_flagged if {
	msgs := maven_repositories.deny with input as [file("modules/k/settings.gradle", ["rootProject.name = 'k'"])]
	reports(msgs, "settings.gradle: names no plugin repository")
}

test_settings_naming_only_a_dependency_repository_are_flagged if {
	msgs := maven_repositories.deny with input as [file("modules/k/settings.gradle.kts", [
		"dependencyResolutionManagement {",
		"    repositories {",
		maven(mirror),
		"    }",
		"}",
	])]
	reports(msgs, "settings.gradle.kts: names no plugin repository")
}

test_a_plugin_repository_after_another_block_in_plugin_management_counts if {
	count(maven_repositories.deny) == 0 with input as [file("modules/k/settings.gradle.kts", [
		"pluginManagement {",
		"    val sdk = run {",
		"        \"x\"",
		"    }",
		"    repositories {",
		maven(mirror),
		"    }",
		"}",
	])]
}

test_a_pom_project_url_is_not_a_server if {
	project := file("pom.xml", array.concat(["  <url>https://example.org/</url>"], pom_texts("central", "central")))
	count(maven_repositories.deny) == 0 with input as [project]
}

test_the_portal_named_before_the_mirror_in_the_init_script_is_flagged if {
	msgs := maven_repositories.deny with input as [
		settings(mirror),
		init_script(["    gradlePluginPortal()", "    maven(centralMirror)"]),
	]
	reports(msgs, "central-mirror.init.gradle.kts:1: calls gradlePluginPortal()")
}

test_a_pom_left_on_central_for_plugins_is_flagged if {
	msgs := maven_repositories.deny with input as [pom("central", "mirror")]
	reports(msgs, "pom.xml: its <pluginRepositories> does not replace `central`")
	not reports(msgs, "its <repositories>")
}

test_a_pom_naming_no_repository_is_flagged if {
	msgs := maven_repositories.deny with input as [file("pom.xml", ["<project>", "</project>"])]
	reports(msgs, "pom.xml: its <repositories> does not replace `central`")
	reports(msgs, "pom.xml: its <pluginRepositories> does not replace `central`")
}
