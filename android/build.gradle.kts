// Build-tool security pins (2026-12-01, OSV over `./gradlew buildEnvironment`): the Android and Kotlin Gradle plugins pull these
// in at versions with published advisories (Netty x 37, Bouncy Castle, Guava, commons-compress, jose4j, jdom2). They run only on
// the build machine and never ship in the app, but a compromised build tool can still taint a release, so each is moved to the
// newest release of the SAME line that has no advisory. Netty modules are moved together (mixed Netty versions break at runtime);
// netty-tcnative is versioned separately and left alone. Re-check with OSV when AGP / Kotlin is bumped and drop what they cover.
// The same pins for EVERY configuration of every project (2026-12-01): GitHub's dependency graph (dependency-submission resolves
// all of them) still showed Netty 4.1.93 / 4.1.110, protobuf-java 3.24.4 and Guava 32 / 33.3 -jre, pulled by the Android
// plugin's own tool classpaths (the on-device test runner's gRPC, lint) that the buildscript pin above does not reach. Guava is
// pinned only where the server ("-jre") flavour is requested: the app ships the "-android" one and must keep it. Protobuf "lite"
// (shipped, via DataStore) is left alone. The app's releaseRuntimeClasspath is unchanged by this (diffed when it went in).
fun org.gradle.api.artifacts.ResolutionStrategy.pinBuildToolLibraries() {
    eachDependency {
        val g = requested.group
        val n = requested.name
        val v = requested.version ?: ""
        when {
            g == "io.netty" && n.startsWith("netty-") && !n.startsWith("netty-tcnative") -> useVersion("4.1.141.Final")
            g == "org.bouncycastle" && n.endsWith("-jdk18on") -> useVersion("1.87")
            g == "com.google.guava" && n == "guava" && v.endsWith("-jre") -> useVersion("33.8.0-jre")
            g == "com.google.protobuf" && n in setOf("protobuf-java", "protobuf-java-util", "protobuf-kotlin") -> useVersion("3.25.9")
            g == "org.apache.commons" && n == "commons-compress" -> useVersion("1.28.0")
            g == "org.bitbucket.b_c" && n == "jose4j" -> useVersion("0.9.7")
            g == "org.jdom" && n == "jdom2" -> useVersion("2.0.6.1")
        }
    }
}

buildscript {
    configurations.classpath {
        resolutionStrategy.eachDependency {
            val g = requested.group
            val n = requested.name
            when {
                g == "io.netty" && n.startsWith("netty-") && !n.startsWith("netty-tcnative") -> useVersion("4.1.141.Final")
                g == "org.bouncycastle" && n.endsWith("-jdk18on") -> useVersion("1.87")
                g == "com.google.guava" && n == "guava" -> useVersion("33.8.0-jre")
                g == "org.apache.commons" && n == "commons-compress" -> useVersion("1.28.0")
                g == "org.bitbucket.b_c" && n == "jose4j" -> useVersion("0.9.7")
                g == "org.jdom" && n == "jdom2" -> useVersion("2.0.6.1")
            }
        }
    }
}

allprojects {
    configurations.configureEach { resolutionStrategy.pinBuildToolLibraries() }
}

plugins {
    id("com.android.application") version "8.12.0" apply false
    id("org.jetbrains.kotlin.android") version "2.1.20" apply false
    id("org.jetbrains.kotlin.plugin.compose") version "2.1.20" apply false
    id("com.google.gms.google-services") version "4.4.3" apply false
}
