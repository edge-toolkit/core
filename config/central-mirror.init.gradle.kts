// Resolves every Gradle build it is given from Google's mirror of Maven Central, the Kotlin modules' one repository.
//
// The app's Android build runs Gradle through Flutter, whose own included build, flutter_tools' Gradle plugin, lists
// Central and resolves its plugins from the Gradle Plugin Portal, which redirects to Central for what it does not
// hold. Central throttles CI runners by address, and a throttled runner fails in the first seconds of the build:
//
//     Error resolving plugin [id: 'dev.flutter.flutter-plugin-loader', version: '1.0.0']
//     > Could not GET 'https://repo.maven.apache.org/maven2/org/jetbrains/kotlin/kotlin-gradle-plugins-bom/2.2.20/
//       kotlin-gradle-plugins-bom-2.2.20.pom'. Received status code 429 from server: Too Many Requests
//
// Seen on the `build (android)` lane at
// https://github.com/edge-toolkit/core/actions/runs/51495746538/job/159142115720 on commit
// https://github.com/edge-toolkit/core/commit/eda5cbf1f01354c68f57add1a7a11f43a9de722f. Neither that build nor the
// app's generated one is edited here, so an init script, which Gradle applies to every build of a composite, turns
// each Central repository into the mirror and puts the mirror ahead of the portal. The portal stays, after it: the
// Kotlin DSL plugin flutter_tools applies is published only there, and served from Gradle's own CDN rather than by a
// redirect to Central.
val centralMirror = uri("https://maven-central.storage-download.googleapis.com/maven2/")
val central = uri(ArtifactRepositoryContainer.MAVEN_CENTRAL_URL)

/** Points every Central repository these repositories hold, or are given later, at the mirror instead. */
fun RepositoryHandler.redirectCentral() {
    withType(MavenArtifactRepository::class.java).configureEach {
        if (url == central) {
            setUrl(centralMirror)
        }
    }
}

beforeSettings {
    pluginManagement.repositories {
        maven(centralMirror)
        redirectCentral()
    }
    dependencyResolutionManagement.repositories.redirectCentral()
}

// A build that names no plugin repository would have had the portal by default, which the mirror above displaces.
// It is put back only once the settings are read, after the repositories the settings name. Earlier, it would come
// ahead of Google's repository in the app's settings, and the portal answers for every Android artifact with a
// redirect to Central. Coming this late, it serves no plugin the settings script applies itself, and the one build
// that relies on it, flutter_tools', applies its plugins only in its build script, which is read after this.
settingsEvaluated {
    pluginManagement.repositories {
        if (none { it is MavenArtifactRepository && it.url.host == "plugins.gradle.org" }) {
            gradlePluginPortal()
        }
    }
}

allprojects {
    buildscript.repositories.redirectCentral()
    repositories.redirectCentral()
}
