#!/usr/bin/env bash
# Pure-logic self-test for RxVideoWatch / RxVideoDiag (no device, no Gradle): compiles with the Kotlin
# compiler Gradle already cached and runs on the JVM.  Usage: bash android/tools/rxwatch-selftest/run.sh
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"; SRC="$HERE/../../app/src/main/java/chat/cipherline/nativeapp/calls"
G="$HOME/.gradle/caches/modules-2/files-2.1"
j() { find "$G/$1" -name "$2" | sort | tail -1; }
CP="$(j org.jetbrains.kotlin/kotlin-compiler-embeddable '*2.1.20.jar'):$(j org.jetbrains.kotlin/kotlin-stdlib 'kotlin-stdlib-2.1.20.jar'):$(j org.jetbrains.kotlin/kotlin-script-runtime '*2.1.20.jar'):$(j org.jetbrains.kotlin/kotlin-reflect 'kotlin-reflect-1.6.10.jar'):$(j org.jetbrains.kotlin/kotlin-daemon-embeddable '*2.1.20.jar'):$(j org.jetbrains.intellij.deps/trove4j '*20200330.jar'):$(j org.jetbrains.kotlinx/kotlinx-coroutines-core-jvm '*1.8.1.jar'):$(j org.jetbrains/annotations 'annotations-13.0.jar')"
OUT="$(mktemp -d)"; trap 'rm -rf "$OUT"' EXIT
# CallStats needs LiveKit/WebRTC types, so the test compiles only a stand-in of its two data classes.
cat > "$OUT/CallStatsStub.kt" <<'KT'
package chat.cipherline.nativeapp.calls
object CallStats {
    data class Stream(val kind: String, val codec: String?, val width: Int?, val height: Int?, val fps: Double?, val bytes: Long, val packets: Long?, val packetsLost: Long?, val jitterMs: Double?, val atUs: Double, val rx: Rx? = null)
    data class Rx(val framesReceived: Long, val framesDecoded: Long, val framesDropped: Long, val keyFramesDecoded: Long, val pli: Long, val nack: Long, val fir: Long, val freezeCount: Long, val freezeMs: Long, val decoder: String?, val powerEfficient: Boolean?, val jitterBufferMs: Double?, val mime: String?, val fmtp: String?)
}
KT
java -cp "$CP" org.jetbrains.kotlin.cli.jvm.K2JVMCompiler -no-stdlib -no-reflect -cp "$(j org.jetbrains.kotlin/kotlin-stdlib 'kotlin-stdlib-2.1.20.jar')" \
  -d "$OUT/classes" "$OUT/CallStatsStub.kt" "$SRC/RxVideoWatch.kt" "$SRC/RxVideoDiag.kt" "$HERE/SelfTest.kt" 2>&1 | grep -v "^warning" || true
java -cp "$OUT/classes:$(j org.jetbrains.kotlin/kotlin-stdlib 'kotlin-stdlib-2.1.20.jar')" SelfTestKt
