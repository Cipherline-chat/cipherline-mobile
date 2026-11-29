# Opt-in R8 (CL_R8=1). No obfuscation: crash reports (ui/Diagnostics.kt) keep readable stacks.
-dontobfuscate
# UniFFI bindings call the Rust core through JNA by name.
-keep class uniffi.** { *; }
-keep class com.sun.jna.** { *; }
-keepclassmembers class * extends com.sun.jna.** { *; }
-dontwarn java.awt.**
# LiveKit / WebRTC: JNI binds by name.
-keep class org.webrtc.** { *; }
-keep class livekit.org.webrtc.** { *; }
-keep class io.livekit.** { *; }
-keepclasseswithmembernames class * { native <methods>; }
-dontwarn org.slf4j.**

# Proximity sign-in passkeys: androidx.credentials is compile-only in a flag-off build (never called there).
-dontwarn androidx.credentials.**
