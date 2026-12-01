// Build-tool security pins (2026-12-01, OSV over `./gradlew buildEnvironment`): the Android and Kotlin Gradle plugins pull these
// in at versions with published advisories (Netty x 37, Bouncy Castle, Guava, commons-compress, jose4j, jdom2). They run only on
// the build machine and never ship in the app, but a compromised build tool can still taint a release, so each is moved to the
// newest release of the SAME line that has no advisory. Netty modules are moved together (mixed Netty versions break at runtime);
// netty-tcnative is versioned separately and left alone. Re-check with OSV when AGP / Kotlin is bumped and drop what they cover.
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

plugins {
    id("com.android.application") version "8.12.0" apply false
    id("org.jetbrains.kotlin.android") version "2.1.20" apply false
    id("org.jetbrains.kotlin.plugin.compose") version "2.1.20" apply false
    id("com.google.gms.google-services") version "4.4.3" apply false
}
