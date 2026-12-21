# The JUnit XML of one `flutter test` run, from the events its JSON file reporter wrote, read with `-s`.
# Each test file is a testsuite. A test the runner hides, such as the loading of a file, is left out unless it failed,
# since then it is the only record that the file could not run. `$root`, ending in a slash, is taken off each file's
# absolute path, leaving it named from the repository root.
#
# A failed expectation is a JUnit failure, and anything else thrown is an error. An error reported after its test was
# already done, which the reporter sends without another testDone, still makes that test an error.

# Text as XML 1.0 takes it: the control characters it forbids, such as the ESC of a colour code, are dropped.
def xml: gsub("[\\x00-\\x08\\x0B\\x0C\\x0E-\\x1F]"; "") | @html;

(map(select(.type == "suite") | {key: (.suite.id | tostring), value: (.suite.path | ltrimstr($root))}) | from_entries)
    as $paths |
    (map(select(.type == "testStart") | {key: (.test.id | tostring), value: .}) | from_entries) as $starts |
    (map(select(.type == "error")) | group_by(.testID) |
        map({key: (.[0].testID | tostring), value: (map(.error) | join("\n"))}) | from_entries) as $errors |
    [
        .[] | select(.type == "testDone") | ($starts[.testID | tostring]) as $start |
            ($errors[.testID | tostring]) as $error |
            select((.hidden | not) or .result != "success" or $error != null) |
            {
                suite: $paths[$start.test.suiteID | tostring],
                name: $start.test.name,
                seconds: ((.time - $start.time) / 1000),
                problem: (
                    if .result == "failure" then {kind: "failure", text: ($error // .result)}
                    elif .result != "success" or $error != null then {kind: "error", text: ($error // .result)}
                    else null end
                ),
                skipped: .skipped
            }
    ] |
    group_by(.suite) |
    (
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>",
        "<testsuites>",
        (
            .[] |
                (map(select(.problem.kind == "failure")) | length) as $failed |
                (map(select(.problem.kind == "error")) | length) as $errored |
                (map(select(.skipped)) | length) as $skips |
                (.[0].suite | xml) as $suite |
                "  <testsuite name=\"\($suite)\" tests=\"\(length)\" failures=\"\($failed)\" errors=\"\($errored)\""
                    + " skipped=\"\($skips)\">",
                (
                    .[] |
                        "    <testcase classname=\"\($suite)\" name=\"\(.name | xml)\" time=\"\(.seconds)\">",
                        (
                            .problem // empty |
                                "      <\(.kind) message=\"\(.text | split("\n")[0] | xml)\">\(.text | xml)</\(.kind)>"
                        ),
                        (if .skipped then "      <skipped/>" else empty end),
                        "    </testcase>"
                ),
                "  </testsuite>"
        ),
        "</testsuites>"
    )
