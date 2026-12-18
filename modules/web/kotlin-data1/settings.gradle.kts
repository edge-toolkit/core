// Every Kotlin module resolves its plugins and dependencies from Google's mirror of Maven Central, and nowhere else.
// Central throttles CI runners by address, and the Gradle Plugin Portal redirects there for what it does not hold, so
// with either of them a throttled runner fails, rerun after rerun:
//
//     > Could not GET 'https://repo.maven.apache.org/maven2/org/jetbrains/kotlin/kotlin-gradle-plugins-bom/...'.
//        > Received status code 429 from server: Too Many Requests
//
// Seen at https://github.com/edge-toolkit/core/actions/runs/49916666853/job/153844357125 and, on a rerun of the same
// commit, https://github.com/edge-toolkit/core/actions/runs/49916666853/job/154001843818. Listing Central after the
// mirror brings the failure back: Gradle asks each repository in turn for binaryen, which only the Kotlin plugin's own
// GitHub repository has, and a 429 ends that search where a 404 would continue it.
pluginManagement {
    repositories {
        maven("https://maven-central.storage-download.googleapis.com/maven2/")
    }
}

rootProject.name = "et-ws-kotlin-data1"
