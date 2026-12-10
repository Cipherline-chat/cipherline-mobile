import java.util.zip.ZipFile

plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
    id("org.jetbrains.kotlin.plugin.compose")
    // Reads app/google-services.json (your own Firebase project's client config for the app id — gitignored,
    // never committed; see README). Wake-ups only: the server never sends content.
    id("com.google.gms.google-services")
}

// Release signing: your upload key, supplied through CL_UPLOAD_STORE_FILE / CL_UPLOAD_STORE_PASSWORD / CL_UPLOAD_KEY_ALIAS. Without it the release build falls back to the debug key.
val uploadStore: String? = System.getenv("CL_UPLOAD_STORE_FILE")

// Which server the build talks to, chosen by CL_ENV at build time (docs/release/branches.md):
//   (unset) / dev  the dev box (the emulator reaches it on 10.0.2.2, with the dev Caddy CA, the media redirect,
//                  cleartext to 10.0.2.2 and the QR "paste" box). Never ship this.
//   staging        https://api-staging.cipherline.chat: the STAGING API (a pre-release server).
//                  Exactly as locked down as prod; only the API/WS host, label, icon and versionName differ.
//   prod           https://api.cipherline.chat: the build for real users.
// Any other value fails the build (a typo must never fall back to the dev stack, or the reverse).
val clEnv: String = System.getenv("CL_ENV")?.takeIf { it.isNotBlank() } ?: "dev"
if (clEnv !in setOf("dev", "staging", "prod")) throw GradleException("CL_ENV must be dev, staging or prod (got '$clEnv')")
val devStack = clEnv == "dev"
val stagingBuild = clEnv == "staging"
// Same as the pre-staging flag: true for every build that talks to a real server (prod AND staging).
val prodServer = !devStack
// Like desktop (VITE_API_HOST=api-staging.cipherline.chat) ONLY the API host changes: the WebSocket URL derives from
// it; LiveKit's URL is returned by the API; media, website/invite and billing-portal hosts stay cipherline.chat.
val apiHost = when (clEnv) { "staging" -> "api-staging.cipherline.chat"; "prod" -> "api.cipherline.chat"; else -> null }
// Staging only, opt-in: install side by side with production as chat.cipherline.app.staging. Allowed ONLY when
// google-services.json already registers that package (FCM would be dead otherwise); never add a fake client.
val stagingSuffix = stagingBuild && System.getenv("CL_STAGING_SUFFIX") == "1"
if (System.getenv("CL_STAGING_SUFFIX") == "1" && !stagingBuild) throw GradleException("CL_STAGING_SUFFIX=1 only applies to CL_ENV=staging")
if (stagingSuffix && !file("google-services.json").readText().contains("\"package_name\": \"chat.cipherline.app.staging\""))
    throw GradleException("CL_STAGING_SUFFIX=1 needs a chat.cipherline.app.staging client in app/google-services.json (register it in the Firebase project first) — see docs/release/branches.md")
// ONE marketing version for every platform: /VERSION. Android's versionName and BuildConfig.APP_VERSION (what the core sends as
// X-Cipherline-Version / ?version=) both come from it; iOS's ApiEnv.appVersion must equal it (checked below, fails the build).
val marketingVersion: String = rootProject.projectDir.parentFile.resolve("VERSION").readText().trim()
if (!Regex("""\d+\.\d+\.\d+""").matches(marketingVersion)) throw GradleException("VERSION must be x.y.z (got '$marketingVersion')")
// (ApiEnv moved to its own file with ios-nse, so the extension can compile it; read whichever of the two exists.)
listOf("ios/Cipherline/Core/ApiEnv.swift", "ios/Cipherline/Core/Core.swift").map { rootProject.projectDir.parentFile.resolve(it) }.firstOrNull { it.exists() && it.readText().contains("static let appVersion") }?.readText()?.let { swift ->
    if (!swift.contains("static let appVersion = \"$marketingVersion\"")) throw GradleException("ios ApiEnv.appVersion must equal /VERSION ($marketingVersion)")
}
// versionName gets "-staging.<n>" (n = commit count on this checkout, or CL_BUILD_NUMBER from CI) so builds are distinguishable.
fun gitOut(vararg args: String): String? = runCatching { providers.exec { commandLine("git", *args) }.standardOutput.asText.get().trim() }.getOrNull()?.takeIf { it.isNotEmpty() }
val buildNumber = System.getenv("CL_BUILD_NUMBER")?.takeIf { it.isNotBlank() } ?: gitOut("rev-list", "--count", "HEAD") ?: "0"
// Dev only: `CL_DEV_PORT=3006` points an emulator build at a second dev API instance (default 3005).
val devPort = System.getenv("CL_DEV_PORT") ?: "3005"
// Dev builds only: the host the emulator reaches the dev stack on (default 10.0.2.2; "127.0.0.1" with
// `adb reverse tcp:3005 tcp:3005` + `adb reverse tcp:8443 tcp:443` (media) when a farm emulator's 10.0.2.2 proxy is down).
val devHost = System.getenv("CL_DEV_HOST") ?: "10.0.2.2"

android {
    namespace = "chat.cipherline.nativeapp"
    compileSdk = 36
    defaultConfig {
        // The real app id: this app replaces the React Native one (owner, 2026-11-11), and it
        // reuses that app's Firebase registration and APNs topic.
        applicationId = "chat.cipherline.app" + if (stagingSuffix) ".staging" else ""
        minSdk = 26
        targetSdk = 36
        // Above every React Native build so Play treats this as an update.
        // ONE monotonic scheme for every flavour: versionCode = 1000 + commit count (or CL_BUILD_NUMBER), so staging and prod
        // builds replace each other in either direction while the history only grows. Earlier prod APKs were fixed at 1000.
        // CL_VERSION_CODE overrides.
        versionCode = (System.getenv("CL_VERSION_CODE") ?: (1000 + buildNumber.toInt()).toString()).toInt()
        versionName = (System.getenv("CL_VERSION_NAME") ?: marketingVersion) + if (stagingBuild) "-staging.$buildNumber" else ""
        // Native ABIs shipped (speed-pass): a prod/staging build is for phones only (arm64-v8a; libcl_ffi is not built for armeabi-v7a, so the
        // old 32-bit libs LiveKit brings were dead weight, and x86/x86_64 are emulators). Dev keeps x86_64 for the emulator. CL_ABIS=a,b overrides.
        ndk { abiFilters += (System.getenv("CL_ABIS")?.split(",")?.map { it.trim() }?.filter { it.isNotEmpty() } ?: if (prodServer) listOf("arm64-v8a") else listOf("x86_64", "arm64-v8a")) }
        // Proximity sign-in (docs/handoff/near-android.md). OFF by default in every flavour: the new first screen, "Add a device", passkeys and
        // recovery exist only when built with `CL_NEAR_SIGNIN=1` (env) or `-PclNearSignin=1` (gradle property). The own-device LAN history
        // transfer (Settings > Storage "Transfer from another device", the sign-in history offer; contract section 7) is NOT behind a flag any
        // more: it is the only way history moves between devices (the server-relayed sync and the CL_NEAR_TRANSFER flag are retired,
        // docs/handoff/transfer-signin.md). It needs no permission beyond INTERNET on Android.
        buildConfigField("boolean", "NEAR_SIGNIN", if ((System.getenv("CL_NEAR_SIGNIN") ?: providers.gradleProperty("clNearSignin").orNull) == "1") "true" else "false")
        // Link previews built on THIS phone (docs/handoff/embeds-send.md, embeds-parity.md): the sender's phone visits the links it sends and puts
        // the preview inside the encrypted message, like desktop. ON in every build (dev, staging, prod): the owner approved turning them on for
        // the phones on 2026-11-27 ("Turn them on"). The user's own switch is Settings > Privacy "Generate link previews" (default on, as on
        // desktop; off = nothing fetched). `CL_LINK_PREVIEWS=0` (env) or `-PclLinkPreviews=0` still builds an app without them (no Settings row,
        // nothing fetched, nothing sent).
        buildConfigField("boolean", "LINK_PREVIEWS", if ((System.getenv("CL_LINK_PREVIEWS") ?: providers.gradleProperty("clLinkPreviews").orNull) == "0") "false" else "true")
        buildConfigField("String", "APP_VERSION", "\"$marketingVersion\"")
        buildConfigField("String", "CL_ENV", "\"$clEnv\"")
        // Compile-time "this is the dev-stack build" (CL_ENV == "dev"). Every dev-only branch (test hooks, dev screens, the cl_debug.json rehearsal
        // file, dev LiveKit redirect, ...) keys off THIS constant, never off an emulator / API-address heuristic (security review L-1/L-3).
        buildConfigField("boolean", "IS_DEV", if (devStack) "true" else "false")
        // Dev-stack LiveKit (CallRoom.connect): the literal exists ONLY in dev builds, so staging/prod APKs carry no dev address.
        buildConfigField("String", "DEV_LIVEKIT", if (devStack) "\"ws://10.0.2.2:7880\"" else "\"\"")
        manifestPlaceholders["appLabel"] = if (stagingBuild) "Cipherline Staging" else "Cipherline"
        // Advanced → Source commit ("The exact code this build was compiled from").
        val sha = runCatching { providers.exec { commandLine("git", "rev-parse", "--short=8", "HEAD") }.standardOutput.asText.get().trim() }.getOrDefault("unknown")
        buildConfigField("String", "GIT_SHA", "\"$sha\"")
        // DEV builds only: a "Paste QR text" box beside the camera scanner (the emulator has no real camera).
        buildConfigField("boolean", "DEV_LINK_PASTE", if (prodServer) "false" else "true")
        buildConfigField("String", "API_BASE", if (prodServer) "\"https://$apiHost/v1\"" else "\"http://$devHost:$devPort/v1\"")
        buildConfigField("String", "DEV_HOST", if (devStack) "\"$devHost:${if (devHost == "10.0.2.2") 443 else 8443}\"" else "\"\"")
        buildConfigField("String", "WS_URL", if (prodServer) "\"wss://$apiHost/v1/ws\"" else "\"ws://$devHost:$devPort/v1/ws\"")
        // Cloudflare Turnstile site key (public): set CL_TURNSTILE_SITE_KEY for builds whose server
        // demands the human check at registration. Empty = never shown.
        // Client attestation (X-Cipherline-Attest / WS ?attest=): the HMAC secret an OFFICIAL build is signed with,
        // supplied by the release job as CL_ATTEST_SECRET (never committed). Empty = no header, the dev default and
        // exactly today's behaviour; a fork built without the secret is what the server's gate is meant to turn away.
        buildConfigField("String", "ATTEST_SECRET", "\"${System.getenv("CL_ATTEST_SECRET") ?: ""}\"")
        buildConfigField("String", "TURNSTILE_SITE_KEY", "\"${System.getenv("CL_TURNSTILE_SITE_KEY") ?: ""}\"")
    }
    signingConfigs {
        if (uploadStore != null) create("upload") {
            storeFile = file(uploadStore)
            storePassword = System.getenv("CL_UPLOAD_STORE_PASSWORD")
            keyAlias = System.getenv("CL_UPLOAD_KEY_ALIAS")
            // PKCS12 keeps the key under the store password (keytool ignores a separate key
            // password for PKCS12, so the one in signing.env never applied).
            keyPassword = System.getenv("CL_UPLOAD_STORE_PASSWORD")
        }
    }
    buildTypes {
        release {
            // R8 shrinking (rules: app/proguard-rules.pro) is OFF in every build, prod and staging included, unless CL_R8=1 is set (opt-in only).
            // It stays off until a call with media, push and video pass on a real phone under R8 (an earlier emulator smoke test is in
            // docs/handoff/speed-pass.md). While it is off, every dependency class and BuildConfig constant (ATTEST_SECRET, hosts) sits
            // readable in the dex: the attestation secret is deterrence only (the server enforces everything itself).
            val r8 = (System.getenv("CL_R8") ?: "0") == "1"
            isMinifyEnabled = r8
            isShrinkResources = r8
            if (r8) proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
            signingConfig = signingConfigs.getByName(if (uploadStore != null) "upload" else "debug")
        }
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    kotlinOptions { jvmTarget = "17" }
    buildFeatures { compose = true; buildConfig = true }
    // Staging: its own launcher icon (orange tint + ribbon) overrides main's (release source set outranks main).
    if (stagingBuild) sourceSets["release"].res.srcDir("src/staging/res")
    // Proximity sign-in's Bluetooth permissions are declared only when the flag is on (a build-type manifest merged over main).
    if ((System.getenv("CL_NEAR_SIGNIN") ?: providers.gradleProperty("clNearSignin").orNull) == "1") {
        sourceSets["release"].manifest.srcFile("src/nearsignin/AndroidManifest.xml")
        sourceSets["debug"].manifest.srcFile("src/nearsignin/AndroidManifest.xml")
    }
    // DEV ONLY: the dev box's Caddy CA (see ApiEnv.MEDIA_OVERRIDES). Never in a prod-server build.
    // The adb test hooks and dev screens (DevHooks) are real code only in src/devstack/java; staging / prod compile the empty twin from
    // src/nondev/java, so those strings are not even in the dex.
    if (devStack) {
        sourceSets["main"].assets.srcDir("src/devstack/assets")
        sourceSets["main"].res.srcDir("src/devstack/res")
        sourceSets["main"].java.srcDir("src/devstack/java")
    } else {
        sourceSets["main"].java.srcDir("src/nondev/java")
    }
    // Stray vendored libraries (JNA) carry ABIs nothing here can run (no core for them): armeabi, mips, mips64.
    packaging { jniLibs { excludes += setOf("lib/armeabi/**", "lib/mips/**", "lib/mips64/**") } }
    // Cleartext (dev LiveKit on 10.0.2.2) exists only in dev-stack builds; release gets nsc_prod.
    defaultConfig.manifestPlaceholders["nscName"] = if (prodServer) "nsc_prod" else "nsc_dev"
}

dependencies {
    val bom = platform("androidx.compose:compose-bom:2026.12.00")
    implementation(bom)
    implementation("androidx.activity:activity-compose:1.11.0")
    implementation("androidx.compose.ui:ui")
    implementation("androidx.compose.foundation:foundation")
    implementation("androidx.compose.material3:material3")
    implementation("androidx.lifecycle:lifecycle-runtime-compose:2.9.1")
    // Inline video / audio rows (desktop A9/A10). Apache-2.0.
    implementation("androidx.media3:media3-exoplayer:1.8.0")
    implementation("androidx.media3:media3-ui:1.8.0")
    // Backdrop blur for the nav pill's glass (Compose has no backdrop-filter). Apache-2.0.
    implementation("dev.chrisbanes.haze:haze:2.2.0")
    // UniFFI's Kotlin bindings call the Rust library through JNA.
    // 5.17.0+: its libjnidispatch.so is 16 KB page aligned (Google Play requirement since 2025-11-01); 5.14.0 is 4 KB aligned.
    implementation("net.java.dev.jna:jna:5.19.1@aar")
    // Calls: LiveKit native SDK (Apache-2.0). E2EE frame keys use HKDF like desktop — see calls/CallRoom.kt.
    implementation("io.livekit:livekit-android:2.31.0")
    testImplementation(kotlin("test"))
    // security-3: Guava arrives through androidx.media3 at 33.3.1-android, which GHSA-xxph-c9ww-hj94 (uncontrolled allocation while Java-deserialising
    // CompactHashMap / CompactHashSet) names. The app never deserialises Java objects from the network, so this is not exploitable here; the
    // constraint keeps the dependency tree clean for scanners and store review. Raises the version only; adds no dependency.
    constraints { implementation("com.google.guava:guava:33.8.0-android") { because("GHSA-xxph-c9ww-hj94") } }
    // QR sign-in: CameraX preview + analysis (Apache-2.0) and ZXing core for decode/encode (Apache-2.0).
    implementation("androidx.camera:camera-camera2:1.7.0")
    implementation("androidx.camera:camera-lifecycle:1.7.0")
    implementation("androidx.camera:camera-view:1.7.0")
    implementation("com.google.zxing:core:3.5.4")
    // Push wake-ups (FCM). Apache-2.0.
    implementation(platform("com.google.firebase:firebase-bom:34.4.0"))
    implementation("com.google.firebase:firebase-messaging")
    // Scheduled encrypted backups (core/BackupWorker.kt).
    implementation("androidx.work:work-runtime-ktx:2.12.0")
    // Page snapshots (docs/handoff/embeds-send.md): the isolated profile, the proxy override and the document-start script that make the hidden WebView safe.
    implementation("androidx.webkit:webkit:1.12.1")
    // Passkeys (proximity sign-in G / H): AndroidX Credential Manager, Apache-2.0. The play-services-auth bridge (Apache-2.0 itself; it pulls the
    // Google Play services auth / fido / identity-credentials clients, Android SDK licence, the same family firebase-messaging already brings)
    // gives the passkey sheet on Android 9-13; Android 14+ uses the framework's Credential Manager. Only ever called with the flag on.
    // Flag OFF: compile-only, so the shipped APK (classes, manifest entries, permissions) is exactly today's; nothing calls it then.
    if ((System.getenv("CL_NEAR_SIGNIN") ?: providers.gradleProperty("clNearSignin").orNull) == "1") {
        implementation("androidx.credentials:credentials:1.6.0")
        implementation("androidx.credentials:credentials-play-services-auth:1.6.0")
    } else compileOnly("androidx.credentials:credentials:1.6.0")
}

// ── Environment isolation guard ──────────────────────────────────────────────────────────────────
// Runs after every assembleRelease and FAILS the build if the finished APK crosses the dev / real-server line:
//  * prod / staging: no dev host (http|ws://10.0.2.2, 127.0.0.1), no dev CA asset, no nsc_dev network-security config,
//    no cleartext opt-in anywhere (source of nsc_prod + manifest), the right API host present, the OTHER real
//    environment's API host absent, and no API host baked into the native core either.
//  * dev: no production or staging API host anywhere (so a dev build can never talk to real servers).
// Mirrors docs/release/branches.md. (A dex string search is crude but exact for the BuildConfig literals.)
val verifyEnvIsolation = tasks.register("verifyEnvIsolation") {
    val apk = layout.buildDirectory.file("outputs/apk/release/app-release.apk")
    val nscProd = layout.projectDirectory.file("src/main/res/xml/nsc_prod.xml")
    val manifest = layout.projectDirectory.file("src/main/AndroidManifest.xml")
    val env = clEnv
    val ver = marketingVersion
    val host = apiHost
    doLast {
        val zip = ZipFile(apk.get().asFile)
        val names = zip.entries().asSequence().map { it.name }.toList()
        fun bytesOf(n: String) = zip.getInputStream(zip.getEntry(n)).readBytes()
        fun has(hay: ByteArray, needle: String): Boolean {
            val nd = needle.toByteArray(Charsets.ISO_8859_1)
            outer@ for (i in 0..hay.size - nd.size) { for (j in nd.indices) if (hay[i + j] != nd[j]) continue@outer; return true }
            return false
        }
        val dex = names.filter { it.matches(Regex("classes\\d*\\.dex")) }.map { it to bytesOf(it) }
        val so = names.filter { it.endsWith(".so") && it.startsWith("lib/") }.map { it to bytesOf(it) }
        fun anyDex(s: String) = dex.any { has(it.second, s) }
        val errors = mutableListOf<String>()
        val realHosts = listOf("api.cipherline.chat", "api-staging.cipherline.chat")
        if (!anyDex(ver)) errors += "the marketing version $ver (/VERSION) is not in the dex (BuildConfig.APP_VERSION)"
        if (env == "dev") {
            for (h in realHosts) { if (anyDex(h)) errors += "dev build contains real API host $h in dex"; so.filter { has(it.second, h) }.forEach { errors += "dev build contains $h in ${it.first}" } }
        } else {
            for (d in listOf("http://10.0.2.2", "ws://10.0.2.2", "http://127.0.0.1", "ws://127.0.0.1", "10.0.2.2")) if (anyDex(d)) errors += "$env build contains dev address $d"
            // Any dev-only test hook (`cl_dev_*` intent extras) or the dev rehearsal file: they exist only in dev-stack builds (security review L-1/L-3).
            for (d in listOf("cl_dev_", "cl_debug.json", "dt_force_pending")) if (anyDex(d)) errors += "$env build contains the dev-only hook string '$d'"
            for (n in names.filter { it.startsWith("lib/armeabi/") || it.startsWith("lib/mips") }) errors += "$env build ships an unusable ABI: $n"
            if ("assets/dev-roots.pem" in names) errors += "$env build contains the dev CA asset assets/dev-roots.pem"
            // AGP shortens res/ paths in release, but resource NAMES live in resources.arsc.
            val arsc = bytesOf("resources.arsc")
            if (!has(arsc, "nsc_prod")) errors += "$env build is missing the nsc_prod network-security config"
            if (has(arsc, "nsc_dev")) errors += "$env build contains the dev network-security config nsc_dev"
            if (nscProd.asFile.readText().contains("cleartextTrafficPermitted=\"true\"") || nscProd.asFile.readText().contains("<domain-config")) errors += "nsc_prod.xml permits cleartext / carries a domain-config"
            if (manifest.asFile.readText().contains("usesCleartextTraffic")) errors += "AndroidManifest.xml sets usesCleartextTraffic"
            if (!anyDex("https://$host/v1")) errors += "$env build is missing https://$host/v1"
            if (!anyDex("wss://$host/v1/ws")) errors += "$env build is missing wss://$host/v1/ws"
            for (other in realHosts - host!!) { if (anyDex(other)) errors += "$env build contains the OTHER environment's host $other"; so.filter { has(it.second, other) }.forEach { errors += "$env build contains $other in ${it.first}" } }
            for (h in realHosts) so.filter { has(it.second, h) }.forEach { errors += "native core ${it.first} hard-codes $h (the host must come only from the app)" }
        }
        zip.close()
        if (errors.isNotEmpty()) throw GradleException("verifyEnvIsolation FAILED for CL_ENV=$env:\n  - " + errors.joinToString("\n  - "))
        println("verifyEnvIsolation OK for CL_ENV=$env (${dex.size} dex, ${so.size} native libs checked)")
    }
}
afterEvaluate { tasks.named("assembleRelease") { finalizedBy(verifyEnvIsolation) } }
