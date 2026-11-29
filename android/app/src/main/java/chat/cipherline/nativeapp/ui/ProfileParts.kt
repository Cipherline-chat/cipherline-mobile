package chat.cipherline.nativeapp.ui

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.verticalScroll
import androidx.compose.ui.graphics.asAndroidBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.setValue
import androidx.compose.runtime.remember
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import chat.cipherline.nativeapp.design.rn
import androidx.compose.foundation.layout.widthIn
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.scale
import androidx.compose.ui.graphics.vector.PathParser
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClHere
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import org.json.JSONArray
import org.json.JSONObject

// Profile view v2 parts: admin-set badges (lucide icon + token colour), the level bar, the
// achievements list, tappable links, favourite games and shared interests.

private val LUCIDE: Map<String, List<String>> = mapOf(
    // achievements lane: the glyphs the achievement catalog names that were not drawn yet.
    "message-square" to listOf("M21 15a2 2 0 0 1-2 2H7l-4 4V5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2z"),
    "timer" to listOf("M10 2h4", "M12 14l3-3", "M4 14a8 8 0 1 0 16 0a8 8 0 1 0 -16 0"),
    "users" to listOf("M16 21v-2a4 4 0 0 0-4-4H6a4 4 0 0 0-4 4v2", "M5 7a4 4 0 1 0 8 0a4 4 0 1 0 -8 0", "M22 21v-2a4 4 0 0 0-3-3.87", "M16 3.13a4 4 0 0 1 0 7.75"),
    "user" to listOf("M19 21v-2a4 4 0 0 0-4-4H9a4 4 0 0 0-4 4v2", "M8 7a4 4 0 1 0 8 0a4 4 0 1 0 -8 0"),
    "server" to listOf("M4 2h16a2 2 0 0 1 2 2v4a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2z", "M4 14h16a2 2 0 0 1 2 2v4a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2v-4a2 2 0 0 1 2-2z", "M6 6h.01", "M6 18h.01"),
    "calendar" to listOf("M8 2v4", "M16 2v4", "M5 4h14a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2z", "M3 10h18"),
    "egg" to listOf("M12 2C8 2 4 8 4 14a8 8 0 0 0 16 0c0-6-4-12-8-12"),
    "laptop" to listOf("M20 16V7a2 2 0 0 0-2-2H6a2 2 0 0 0-2 2v9m16 0H4m16 0 1.28 2.55a1 1 0 0 1-.9 1.45H3.62a1 1 0 0 1-.9-1.45L4 16"),
    "anchor" to listOf("M12 6v16", "m19 13 2-1a9 9 0 0 1-18 0l2 1", "M9 11h6", "M10 4a2 2 0 1 0 4 0a2 2 0 1 0 -4 0"),
    "award" to listOf("m15.477 12.89 1.515 8.526a.5.5 0 0 1-.81.47l-3.58-2.687a1 1 0 0 0-1.197 0l-3.586 2.686a.5.5 0 0 1-.81-.469l1.514-8.526", "M6 8a6 6 0 1 0 12 0a6 6 0 1 0 -12 0"),
    "badge-check" to listOf("M3.85 8.62a4 4 0 0 1 4.78-4.77 4 4 0 0 1 6.74 0 4 4 0 0 1 4.78 4.78 4 4 0 0 1 0 6.74 4 4 0 0 1-4.77 4.78 4 4 0 0 1-6.75 0 4 4 0 0 1-4.78-4.77 4 4 0 0 1 0-6.76Z", "m9 12 2 2 4-4"),
    "bot" to listOf("M12 8V4H8", "M6 8h12a2 2 0 0 1 2 2v8a2 2 0 0 1 -2 2h-12a2 2 0 0 1 -2 -2v-8a2 2 0 0 1 2 -2z", "M2 14h2", "M20 14h2", "M15 13v2", "M9 13v2"),
    "bug" to listOf("M12 20v-9", "M14 7a4 4 0 0 1 4 4v3a6 6 0 0 1-12 0v-3a4 4 0 0 1 4-4z", "M14.12 3.88 16 2", "M21 21a4 4 0 0 0-3.81-4", "M21 5a4 4 0 0 1-3.55 3.97", "M22 13h-4", "M3 21a4 4 0 0 1 3.81-4", "M3 5a4 4 0 0 0 3.55 3.97", "M6 13H2", "m8 2 1.88 1.88", "M9 7.13V6a3 3 0 1 1 6 0v1.13"),
    "cake" to listOf("M20 21v-8a2 2 0 0 0-2-2H6a2 2 0 0 0-2 2v8", "M4 16s.5-1 2-1 2.5 2 4 2 2.5-2 4-2 2.5 2 4 2 2-1 2-1", "M2 21h20", "M7 8v3", "M12 8v3", "M17 8v3", "M7 4h.01", "M12 4h.01", "M17 4h.01"),
    "camera" to listOf("M13.997 4a2 2 0 0 1 1.76 1.05l.486.9A2 2 0 0 0 18.003 7H20a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V9a2 2 0 0 1 2-2h1.997a2 2 0 0 0 1.759-1.048l.489-.904A2 2 0 0 1 10.004 4z", "M9 13a3 3 0 1 0 6 0a3 3 0 1 0 -6 0"),
    "code" to listOf("m16 18 6-6-6-6", "m8 6-6 6 6 6"),
    "coffee" to listOf("M10 2v2", "M14 2v2", "M16 8a1 1 0 0 1 1 1v8a4 4 0 0 1-4 4H7a4 4 0 0 1-4-4V9a1 1 0 0 1 1-1h14a4 4 0 1 1 0 8h-1", "M6 2v2"),
    "compass" to listOf("M2 12a10 10 0 1 0 20 0a10 10 0 1 0 -20 0", "m16.24 7.76-1.804 5.411a2 2 0 0 1-1.265 1.265L7.76 16.24l1.804-5.411a2 2 0 0 1 1.265-1.265z"),
    "cpu" to listOf("M12 20v2", "M12 2v2", "M17 20v2", "M17 2v2", "M2 12h2", "M2 17h2", "M2 7h2", "M20 12h2", "M20 17h2", "M20 7h2", "M7 20v2", "M7 2v2", "M6 4h12a2 2 0 0 1 2 2v12a2 2 0 0 1 -2 2h-12a2 2 0 0 1 -2 -2v-12a2 2 0 0 1 2 -2z", "M9 8h6a1 1 0 0 1 1 1v6a1 1 0 0 1 -1 1h-6a1 1 0 0 1 -1 -1v-6a1 1 0 0 1 1 -1z"),
    "crown" to listOf("M11.562 3.266a.5.5 0 0 1 .876 0L15.39 8.87a1 1 0 0 0 1.516.294L21.183 5.5a.5.5 0 0 1 .798.519l-2.834 10.246a1 1 0 0 1-.956.734H5.81a1 1 0 0 1-.957-.734L2.02 6.02a.5.5 0 0 1 .798-.519l4.276 3.664a1 1 0 0 0 1.516-.294z", "M5 21h14"),
    "feather" to listOf("M12.67 19a2 2 0 0 0 1.416-.588l6.154-6.172a6 6 0 0 0-8.49-8.49L5.586 9.914A2 2 0 0 0 5 11.328V18a1 1 0 0 0 1 1z", "M16 8 2 22", "M17.5 15H9"),
    "flame" to listOf("M12 3q1 4 4 6.5t3 5.5a1 1 0 0 1-14 0 5 5 0 0 1 1-3 1 1 0 0 0 5 0c0-2-1.5-3-1.5-5q0-2 2.5-4"),
    "gamepad-2" to listOf("M6 11L10 11", "M8 9L8 13", "M15 12L15.01 12", "M18 10L18.01 10", "M17.32 5H6.68a4 4 0 0 0-3.978 3.59c-.006.052-.01.101-.017.152C2.604 9.416 2 14.456 2 16a3 3 0 0 0 3 3c1 0 1.5-.5 2-1l1.414-1.414A2 2 0 0 1 9.828 16h4.344a2 2 0 0 1 1.414.586L17 18c.5.5 1 1 2 1a3 3 0 0 0 3-3c0-1.545-.604-6.584-.685-7.258-.007-.05-.011-.1-.017-.151A4 4 0 0 0 17.32 5z"),
    "gem" to listOf("M10.5 3 8 9l4 13 4-13-2.5-6", "M17 3a2 2 0 0 1 1.6.8l3 4a2 2 0 0 1 .013 2.382l-7.99 10.986a2 2 0 0 1-3.247 0l-7.99-10.986A2 2 0 0 1 2.4 7.8l2.998-3.997A2 2 0 0 1 7 3z", "M2 9h20"),
    "ghost" to listOf("M9 10h.01", "M15 10h.01", "M12 2a8 8 0 0 0-8 8v12l3-3 2.5 2.5L12 19l2.5 2.5L17 19l3 3V10a8 8 0 0 0-8-8z"),
    "gift" to listOf("M12 7v14", "M20 11v8a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2v-8", "M7.5 7a1 1 0 0 1 0-5A4.8 8 0 0 1 12 7a4.8 8 0 0 1 4.5-5 1 1 0 0 1 0 5", "M4 7h16a1 1 0 0 1 1 1v2a1 1 0 0 1 -1 1h-16a1 1 0 0 1 -1 -1v-2a1 1 0 0 1 1 -1z"),
    "globe" to listOf("M2 12a10 10 0 1 0 20 0a10 10 0 1 0 -20 0", "M12 2a14.5 14.5 0 0 0 0 20 14.5 14.5 0 0 0 0-20", "M2 12h20"),
    "hammer" to listOf("m15 12-9.373 9.373a1 1 0 0 1-3.001-3L12 9", "m18 15 4-4", "m21.5 11.5-1.914-1.914A2 2 0 0 1 19 8.172v-.344a2 2 0 0 0-.586-1.414l-1.657-1.657A6 6 0 0 0 12.516 3H9l1.243 1.243A6 6 0 0 1 12 8.485V10l2 2h1.172a2 2 0 0 1 1.414.586L18.5 14.5"),
    "headphones" to listOf("M3 14h3a2 2 0 0 1 2 2v3a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-7a9 9 0 0 1 18 0v7a2 2 0 0 1-2 2h-1a2 2 0 0 1-2-2v-3a2 2 0 0 1 2-2h3"),
    "heart" to listOf("M2 9.5a5.5 5.5 0 0 1 9.591-3.676.56.56 0 0 0 .818 0A5.49 5.49 0 0 1 22 9.5c0 2.29-1.5 4-3 5.5l-5.492 5.313a2 2 0 0 1-3 .019L5 15c-1.5-1.5-3-3.2-3-5.5"),
    "infinity" to listOf("M6 16c5 0 7-8 12-8a4 4 0 0 1 0 8c-5 0-7-8-12-8a4 4 0 1 0 0 8"),
    "key" to listOf("m15.5 7.5 2.3 2.3a1 1 0 0 0 1.4 0l2.1-2.1a1 1 0 0 0 0-1.4L19 4", "m21 2-9.6 9.6", "M2 15.5a5.5 5.5 0 1 0 11 0a5.5 5.5 0 1 0 -11 0"),
    "leaf" to listOf("M11 20A7 7 0 0 1 9.8 6.1C15.5 5 17 4.48 19 2c1 2 2 4.18 2 8 0 5.5-4.78 10-10 10Z", "M2 21c0-3 1.85-5.36 5.08-6C9.5 14.52 12 13 13 12"),
    "lock" to listOf("M5 11h14a2 2 0 0 1 2 2v7a2 2 0 0 1 -2 2h-14a2 2 0 0 1 -2 -2v-7a2 2 0 0 1 2 -2z", "M7 11V7a5 5 0 0 1 10 0v4"),
    "medal" to listOf("M7.21 15 2.66 7.14a2 2 0 0 1 .13-2.2L4.4 2.8A2 2 0 0 1 6 2h12a2 2 0 0 1 1.6.8l1.6 2.14a2 2 0 0 1 .14 2.2L16.79 15", "M11 12 5.12 2.2", "m13 12 5.88-9.8", "M8 7h8", "M7 17a5 5 0 1 0 10 0a5 5 0 1 0 -10 0", "M12 18v-2h-.5"),
    "mic" to listOf("M12 19v3", "M19 10v2a7 7 0 0 1-14 0v-2", "M12 2h0a3 3 0 0 1 3 3v7a3 3 0 0 1 -3 3h0a3 3 0 0 1 -3 -3v-7a3 3 0 0 1 3 -3z"),
    "moon" to listOf("M20.985 12.486a9 9 0 1 1-9.473-9.472c.405-.022.617.46.402.803a6 6 0 0 0 8.268 8.268c.344-.215.825-.004.803.401"),
    "music" to listOf("M9 18V5l12-2v13", "M3 18a3 3 0 1 0 6 0a3 3 0 1 0 -6 0", "M15 16a3 3 0 1 0 6 0a3 3 0 1 0 -6 0"),
    "palette" to listOf("M12 22a1 1 0 0 1 0-20 10 9 0 0 1 10 9 5 5 0 0 1-5 5h-2.25a1.75 1.75 0 0 0-1.4 2.8l.3.4a1.75 1.75 0 0 1-1.4 2.8z", "M13 6.5a0.5 0.5 0 1 0 1 0a0.5 0.5 0 1 0 -1 0", "M17 10.5a0.5 0.5 0 1 0 1 0a0.5 0.5 0 1 0 -1 0", "M6 12.5a0.5 0.5 0 1 0 1 0a0.5 0.5 0 1 0 -1 0", "M8 7.5a0.5 0.5 0 1 0 1 0a0.5 0.5 0 1 0 -1 0"),
    "rocket" to listOf("M12 15v5s3.03-.55 4-2c1.08-1.62 0-5 0-5", "M4.5 16.5c-1.5 1.26-2 5-2 5s3.74-.5 5-2c.71-.84.7-2.13-.09-2.91a2.18 2.18 0 0 0-2.91-.09", "M9 12a22 22 0 0 1 2-3.95A12.88 12.88 0 0 1 22 2c0 2.72-.78 7.5-6 11a22.4 22.4 0 0 1-4 2z", "M9 12H4s.55-3.03 2-4c1.62-1.08 5 .05 5 .05"),
    "shield" to listOf("M20 13c0 5-3.5 7.5-7.66 8.95a1 1 0 0 1-.67-.01C7.5 20.5 4 18 4 13V6a1 1 0 0 1 1-1c2 0 4.5-1.2 6.24-2.72a1.17 1.17 0 0 1 1.52 0C14.51 3.81 17 5 19 5a1 1 0 0 1 1 1z"),
    "sparkles" to listOf("M11.017 2.814a1 1 0 0 1 1.966 0l1.051 5.558a2 2 0 0 0 1.594 1.594l5.558 1.051a1 1 0 0 1 0 1.966l-5.558 1.051a2 2 0 0 0-1.594 1.594l-1.051 5.558a1 1 0 0 1-1.966 0l-1.051-5.558a2 2 0 0 0-1.594-1.594l-5.558-1.051a1 1 0 0 1 0-1.966l5.558-1.051a2 2 0 0 0 1.594-1.594z", "M20 2v4", "M22 4h-4", "M2 20a2 2 0 1 0 4 0a2 2 0 1 0 -4 0"),
    "star" to listOf("M11.525 2.295a.53.53 0 0 1 .95 0l2.31 4.679a2.123 2.123 0 0 0 1.595 1.16l5.166.756a.53.53 0 0 1 .294.904l-3.736 3.638a2.123 2.123 0 0 0-.611 1.878l.882 5.14a.53.53 0 0 1-.771.56l-4.618-2.428a2.122 2.122 0 0 0-1.973 0L6.396 21.01a.53.53 0 0 1-.77-.56l.881-5.139a2.122 2.122 0 0 0-.611-1.879L2.16 9.795a.53.53 0 0 1 .294-.906l5.165-.755a2.122 2.122 0 0 0 1.597-1.16z"),
    "sun" to listOf("M8 12a4 4 0 1 0 8 0a4 4 0 1 0 -8 0", "M12 2v2", "M12 20v2", "m4.93 4.93 1.41 1.41", "m17.66 17.66 1.41 1.41", "M2 12h2", "M20 12h2", "m6.34 17.66-1.41 1.41", "m19.07 4.93-1.41 1.41"),
    "terminal" to listOf("M12 19h8", "m4 17 6-6-6-6"),
    "trophy" to listOf("M10 14.66v1.626a2 2 0 0 1-.976 1.696A5 5 0 0 0 7 21.978", "M14 14.66v1.626a2 2 0 0 0 .976 1.696A5 5 0 0 1 17 21.978", "M18 9h1.5a1 1 0 0 0 0-5H18", "M4 22h16", "M6 9a6 6 0 0 0 12 0V3a1 1 0 0 0-1-1H7a1 1 0 0 0-1 1z", "M6 9H4.5a1 1 0 0 1 0-5H6"),
    "wrench" to listOf("M14.7 6.3a1 1 0 0 0 0 1.4l1.6 1.6a1 1 0 0 0 1.4 0l3.106-3.105c.32-.322.863-.22.983.218a6 6 0 0 1-8.259 7.057l-7.91 7.91a1 1 0 0 1-2.999-3l7.91-7.91a6 6 0 0 1 7.057-8.259c.438.12.54.662.219.984z"),
    "zap" to listOf("M4 14a1 1 0 0 1-.78-1.63l9.9-10.2a.5.5 0 0 1 .86.46l-1.92 6.02A1 1 0 0 0 13 10h7a1 1 0 0 1 .78 1.63l-9.9 10.2a.5.5 0 0 1-.86-.46l1.92-6.02A1 1 0 0 0 11 14z"),
    // SOC-025: desktop `ProfileLinkIcon` glyphs for the profile-link platforms (lucide for github/twitch/youtube/instagram, the
    // inline SVG marks for the rest; discord = gamepad-2). Keyed "ln-<platform>" so they never shadow an admin-badge name.
    "ln-github" to listOf("M15 22v-4a4.8 4.8 0 0 0-1-3.5c3 0 6-2 6-5.5.08-1.25-.27-2.48-1-3.5.28-1.15.28-2.35 0-3.5 0 0-1 0-3 1.5-2.64-.5-5.36-.5-8 0C6 2 5 2 5 2c-.3 1.15-.3 2.35 0 3.5A5.403 5.403 0 0 0 4 9c0 3.5 3 5.5 6 5.5-.39.49-.68 1.05-.85 1.65-.17.6-.22 1.23-.15 1.85v4", "M9 18c-4.51 2-5-2-7-2"),
    "ln-twitch" to listOf("M21 2H3v16h5v4l4-4h5l4-4V2z", "M11 11V7", "M16 11V7"),
    "ln-youtube" to listOf("M2.5 17a24.12 24.12 0 0 1 0-10 2 2 0 0 1 1.4-1.4 49.56 49.56 0 0 1 16.2 0A2 2 0 0 1 21.5 7a24.12 24.12 0 0 1 0 10 2 2 0 0 1-1.4 1.4 49.55 49.55 0 0 1-16.2 0A2 2 0 0 1 2.5 17", "m10 15 5-3-5-3z"),
    "ln-instagram" to listOf("M3 7a4 4 0 0 1 4-4h10a4 4 0 0 1 4 4v10a4 4 0 0 1-4 4H7a4 4 0 0 1-4-4z", "M16 11.37A4 4 0 1 1 12.63 8 4 4 0 0 1 16 11.37", "M17.5 6.5h.01"),
    "ln-steam" to listOf("M3 12a9 9 0 1 0 18 0a9 9 0 1 0 -18 0", "M12.4 9.5a2.6 2.6 0 1 0 5.2 0a2.6 2.6 0 1 0 -5.2 0", "M4 13.5l5 2", "M7.7 15.5a1.8 1.8 0 1 0 3.6 0a1.8 1.8 0 1 0 -3.6 0"),
    "ln-x" to listOf("M5 5l14 14", "M19 5L5 19"),
    "ln-tiktok" to listOf("M14 4v10.5a3.5 3.5 0 1 1-3.5-3.5", "M14 4c.3 2.4 1.9 4 4.5 4.2"),
    "ln-reddit" to listOf("M4 14a8 5.5 0 1 0 16 0a8 5.5 0 1 0 -16 0", "M9.5 13.5h.01", "M14.5 13.5h.01", "M12 8.5L13 4l4 1", "M16.8 5.2a1.2 1.2 0 1 0 2.4 0a1.2 1.2 0 1 0 -2.4 0"),
    "ln-spotify" to listOf("M3 12a9 9 0 1 0 18 0a9 9 0 1 0 -18 0", "M7 9.5c3.5-1 7-.7 10 1", "M7.8 12.7c2.8-.7 5.6-.5 8 .8", "M8.7 15.7c2.2-.5 4.2-.3 6 .6"),
    "ln-bluesky" to listOf("M12 11.5C10.5 8.5 7 5 4.2 4.8 3.4 4.7 3 5.3 3 6.4c0 1 .5 5.2.9 6 .8 1.8 2.7 2.4 4.6 2.2-2.8.5-4 2.3-2 4.3 3.4 3.4 4.4-1.2 4.5-2.3.1 1.1 1.1 5.7 4.5 2.3 2-2 .8-3.8-2-4.3 1.9.2 3.8-.4 4.6-2.2.4-.8.9-5 .9-6 0-1.1-.4-1.7-1.2-1.6C17 5 13.5 8.5 12 11.5z"),
    "ln-medal" to listOf("M8 3l2.5 6", "M16 3l-2.5 6", "M6.5 15a5.5 5.5 0 1 0 11 0a5.5 5.5 0 1 0 -11 0", "M12 12.4l.9 1.8 2 .3-1.45 1.4.35 2-1.8-.95-1.8.95.35-2-1.45-1.4 2-.3z"),
    "badge" to listOf("M3.85 8.62a4 4 0 0 1 4.78-4.77 4 4 0 0 1 6.74 0 4 4 0 0 1 4.78 4.78 4 4 0 0 1 0 6.74 4 4 0 0 1-4.77 4.78 4 4 0 0 1-6.75 0 4 4 0 0 1-4.78-4.77 4 4 0 0 1 0-6.76Z"),
)

/** Lucide icon by name (the admin allowlist); an unknown name draws the generic badge glyph. */
@Composable
fun LucideIcon(name: String?, size: Dp, color: Color, stroke: Float = 2f) {
    val paths = remember(name) { (LUCIDE[name] ?: LUCIDE["badge"]!!).map { PathParser().parsePathString(it).toPath() } }
    Canvas(Modifier.size(size)) {
        scale(this.size.width / 24f, pivot = androidx.compose.ui.geometry.Offset.Zero) {
            paths.forEach { drawPath(it, color, style = Stroke(stroke, cap = StrokeCap.Round, join = StrokeJoin.Round)) }
            if (name == "ln-bluesky") paths.forEach { drawPath(it, color) }
        }
    }
}

/** Desktop `PROFILE_BADGE_COLOR_TOKENS`: the admin's colour NAME -> a design colour (unknown = accent). */
fun badgeColor(name: String?): Color = when (name) {
    "gold" -> Cl.Colors.glow; "red" -> Cl.Colors.flash; "orange" -> Color(0xFFFB923C); "green" -> Cl.Colors.ok
    "cyan" -> Color(0xFF22D3EE); "blue" -> Color(0xFF60A5FA); "purple" -> Color(0xFFC084FC); "pink" -> Color(0xFFF472B6); "slate" -> Color(0xFF94A3B8)
    else -> Cl.Colors.lume
}

class ProfileBadge(val id: String, val icon: String, val color: String, val label: String, val sort: Int, val count: Int?)

fun readBadges(a: JSONArray?): List<ProfileBadge> = (0 until (a?.length() ?: 0)).mapNotNull { i ->
    val b = a?.optJSONObject(i) ?: return@mapNotNull null
    val id = b.optString("badge_id").takeIf { it.isNotBlank() } ?: return@mapNotNull null
    ProfileBadge(id, b.optString("icon"), b.optString("color"), b.optString("label").take(48), b.optInt("sort_order", 0),
        if (id == "egg-hunter") b.optInt("count", -1).takeIf { it in 0..1000 } else null)
}.sortedWith(compareBy({ it.sort }, { it.id }))

@Composable
fun BadgeChip(b: ProfileBadge) = BadgePill(b.label + (b.count?.let { " · $it" } ?: ""), b.icon, badgeColor(b.color), description = "Badge: ${b.label}")

/**
 * One badge on a profile / card (profile-polish #3): the SAME pill for the level, Pro, legacy text
 * badges and admin badges — a 14 dp icon + caption label in a tinted capsule with a fixed minimum
 * height — so a row of them is one height and one baseline at every font scale. (Pro used to be a
 * text-only chip with less padding and no icon, so it sat shorter than the badges beside it.)
 */
@Composable
fun BadgePill(label: String, icon: String, color: Color, onClick: (() -> Unit)? = null, description: String = label) {
    val shape = RoundedCornerShape(999.dp)
    Row(
        Modifier.heightIn(min = BADGE_PILL_H).clip(shape).background(color.copy(alpha = .14f), shape).border(1.dp, color.copy(alpha = .3f), shape)
            .let { m -> if (onClick != null) m.clickable(onClick = onClick) else m }
            .semantics(mergeDescendants = true) { contentDescription = description }
            .padding(horizontal = 10.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        LucideIcon(icon, 14.dp, color)
        ClText(label, Cl.Roles.caption, ClTone.Secondary, maxLines = 1, modifier = Modifier.padding(vertical = 5.dp))
    }
}

/** The one badge-pill height (a 14 dp icon + 5 dp padding each side + caption, rounded up). */
val BADGE_PILL_H = 28.dp

/** Desktop `LevelProgress`: level, points toward the next, and a bar. */
@Composable
fun LevelBar(level: Int, points: Int) {
    val next = if (level >= MAX_LEVEL) null else pointsForLevel(level + 1)
    val base = if (level <= 0) 0 else pointsForLevel(level)
    val frac = if (next == null) 1f else ((points - base).toFloat() / (next - base).coerceAtLeast(1)).coerceIn(0f, 1f)
    Column(Modifier.fillMaxWidth().background(profileCard(), RoundedCornerShape(12.dp)).padding(12.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            LucideIcon("sparkles", 16.dp, ClHere.Colors.lume)
            ClText(if (level > 0) "Level $level" else "No level yet", Cl.Roles.rowTitle, modifier = Modifier.weight(1f))
            ClText(if (next == null) "Max level" else "$points of $next points", Cl.Roles.monoSm, ClTone.Tertiary)
        }
        Box(Modifier.fillMaxWidth().height(6.dp).clip(RoundedCornerShape(3.dp)).background(profileWell())) {
            Box(Modifier.fillMaxWidth(frac).height(6.dp).background(ClHere.Colors.lume))
        }
    }
}

private fun tierColor(t: String) = when (t) { "gold" -> Cl.Colors.glow; "silver" -> Color(0xFFC0C8DC); else -> Color(0xFFD08A4E) }

@Composable
fun AchievementMedal(a: Achievement, unlocked: Boolean, month: String? = null, onClick: (() -> Unit)? = null) {
    val c = if (unlocked) tierColor(a.tier) else ClHere.Colors.faint
    Row(Modifier.fillMaxWidth().heightIn(min = 52.dp).let { if (onClick != null) it.clickable(onClick = onClick) else it }.padding(vertical = 4.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
        Box(Modifier.size(40.dp).background(c.copy(alpha = if (unlocked) .16f else .08f), androidx.compose.foundation.shape.CircleShape).border(1.5.dp, c.copy(alpha = if (unlocked) .7f else .3f), androidx.compose.foundation.shape.CircleShape), contentAlignment = Alignment.Center) {
            LucideIcon(if (unlocked) "medal" else "lock", 18.dp, c)
        }
        Column(Modifier.weight(1f)) {
            ClText(if (a.secret && !unlocked) "???" else a.name, Cl.Roles.rowTitle, if (unlocked) ClTone.Body else ClTone.Tertiary, maxLines = 1)
            ClText(if (a.secret && !unlocked) "A secret achievement." else a.description + (month?.let { " · $it" } ?: ""), Cl.Roles.caption, ClTone.Tertiary)
        }
    }
}

/** Tappable link chips (desktop `ProfileLinkIcon` row): opens in the browser; Discord is text only. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun LinkChips(links: List<Pair<String, String>>, steamId: String?) {
    val ctx = androidx.compose.ui.platform.LocalContext.current
    FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        steamId?.let { id -> LinkChip("Steam", "Verified", linkGlyph("steam")) { open(ctx, steamProfileUrl(id)) } }
        links.forEach { (p, h) ->
            val url = profileLinkUrl(p, h)
            LinkChip(LINK_RULES[p]?.label ?: p, displayHandle(p, h), linkGlyph(p), url?.let { u -> { open(ctx, u) } })
        }
    }
}
/** Desktop `ProfileLinkIcon`: the glyph for a link platform (discord = the gamepad, as desktop). */
fun linkGlyph(platform: String): String = if (platform == "discord") "gamepad-2" else "ln-$platform"
private fun open(ctx: android.content.Context, url: String) { if (url.startsWith("https://")) openExternalLink(ctx, url) }   // peer-controlled: through the look-alike check

/**
 * A link on a profile (member-card lane #2, owner: "text too low … right at the edge"): the two lines
 * are now a tight, centred block (no font padding under the handle), 10 dp above / below and 14 dp at
 * the sides inside a 48 dp minimum, the icon centred against the block, a long handle ellipsized at
 * 220 dp, and the theme's wash as background on a themed profile.
 */
@Composable
private fun LinkChip(platform: String, handle: String, icon: String, onClick: (() -> Unit)?) {
    val shape = RoundedCornerShape(12.dp)
    val tight = androidx.compose.ui.text.TextStyle(
        platformStyle = androidx.compose.ui.text.PlatformTextStyle(includeFontPadding = false),
        lineHeightStyle = androidx.compose.ui.text.style.LineHeightStyle(androidx.compose.ui.text.style.LineHeightStyle.Alignment.Center, androidx.compose.ui.text.style.LineHeightStyle.Trim.Both),
    )
    Row(Modifier.heightIn(min = 48.dp).clip(shape).background(profileCard(), shape).border(1.dp, profileBorder(), shape).let { if (onClick != null) it.clickable(onClick = onClick) else it }
        .padding(horizontal = 14.dp, vertical = 10.dp)
        .semantics(mergeDescendants = true) { contentDescription = "$platform $handle" + if (onClick != null) ", opens in your browser" else "" },
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
        LucideIcon(icon, 18.dp, ClHere.Colors.lume)
        Column(Modifier.widthIn(max = 220.dp), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            androidx.compose.material3.Text(platform, style = Cl.Roles.caption.rn().merge(tight), color = ClHere.Colors.faint, maxLines = 1, overflow = androidx.compose.ui.text.style.TextOverflow.Ellipsis)
            androidx.compose.material3.Text(handle, style = Cl.Roles.label.rn().merge(tight), color = ClHere.Colors.text, maxLines = 1, overflow = androidx.compose.ui.text.style.TextOverflow.Ellipsis)
        }
    }
}

/**
 * Desktop ProfileShareDialog: the share CARD (banner, avatar, name#tag, a QR of your invite link — `/billing/referral`) drawn on
 * this device, with Share image / Save image / Share link / Copy link. Nothing leaves the device unless you send it.
 */
@OptIn(androidx.compose.material3.ExperimentalMaterial3Api::class)
@Composable
fun ShareProfileSheet(userId: String, username: String, discriminator: UInt?, themePrimary: String?, themeAccent: String?, banner: androidx.compose.ui.graphics.ImageBitmap?, onDone: () -> Unit) {
    val ctx = androidx.compose.ui.platform.LocalContext.current
    var code by androidx.compose.runtime.remember { androidx.compose.runtime.mutableStateOf<String?>(null) }
    var loaded by androidx.compose.runtime.remember { androidx.compose.runtime.mutableStateOf(false) }
    var note by androidx.compose.runtime.remember { androidx.compose.runtime.mutableStateOf<String?>(null) }
    androidx.compose.runtime.LaunchedEffect(Unit) {
        code = runCatching { apiObj("GET", "/billing/referral").optString("referral_code") }.getOrNull()?.takeIf { Regex("^[A-Za-z0-9-]{4,32}$").matches(it) }
        loaded = true
    }
    val tag = username + (discriminator?.let { "#" + it.toString().padStart(4, '0') } ?: "")
    val (url, label) = ShareCard.linkFor(code)
    val avatar = remember(userId) { chat.cipherline.nativeapp.core.Avatars.cached(userId)?.asAndroidBitmap() }
    fun hex(h: String?) = h?.let { runCatching { android.graphics.Color.parseColor(it) }.getOrNull() }
    val card = androidx.compose.runtime.remember(loaded, url, avatar, banner) {
        if (!loaded) null else ShareCard.render(username, discriminator?.let { it.toString().padStart(4, '0') }, url, label, hex(themePrimary), hex(themeAccent), avatar, banner?.asAndroidBitmap())
    }
    fun file(): java.io.File? = card?.let { b ->
        val dir = java.io.File(ctx.cacheDir, "shared").apply { mkdirs() }
        java.io.File(dir, "cipherline-profile.png").also { f -> f.outputStream().use { b.compress(android.graphics.Bitmap.CompressFormat.PNG, 100, it) } }
    }
    val sheet = chat.cipherline.nativeapp.design.rememberClSheet(onDone)
    // usability2 #4: every close slides the sheet away (a raw ModalBottomSheet vanished in one frame).
    @Suppress("NAME_SHADOWING") val onDone: () -> Unit = { sheet.close() }
    chat.cipherline.nativeapp.design.ClSheet(sheet) {
        Column(Modifier.fillMaxWidth().navigationBarsPadding().padding(horizontal = 16.dp).padding(bottom = 16.dp).verticalScroll(androidx.compose.foundation.rememberScrollState()), verticalArrangement = Arrangement.spacedBy(10.dp), horizontalAlignment = Alignment.CenterHorizontally) {
            ClText("Share your profile", Cl.Roles.modalTitle, modifier = Modifier.align(Alignment.Start))
            ClText("Someone new scans the code and lands on your invite page; someone already here adds you by $tag. The card is drawn on this device.", Cl.Roles.body, ClTone.Secondary, modifier = Modifier.align(Alignment.Start))
            val c = card
            if (c != null) androidx.compose.foundation.Image(c.asImageBitmap(), "Your profile card with an invite QR code", Modifier.fillMaxWidth(0.72f).aspectRatio(ShareCard.W / ShareCard.H))
            else ClText("Getting your link…", Cl.Roles.body, ClTone.Tertiary)
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                chat.cipherline.nativeapp.design.ClButton("Share image", {
                    file()?.let { f ->
                        val uri = androidx.core.content.FileProvider.getUriForFile(ctx, ctx.packageName + ".files", f)
                        ctx.startActivity(android.content.Intent.createChooser(android.content.Intent(android.content.Intent.ACTION_SEND).setType("image/png").putExtra(android.content.Intent.EXTRA_STREAM, uri).putExtra(android.content.Intent.EXTRA_TEXT, "Add me on Cipherline ($tag): $url").addFlags(android.content.Intent.FLAG_GRANT_READ_URI_PERMISSION), "Share profile"))
                    }
                }, enabled = card != null)
                chat.cipherline.nativeapp.design.ClButton("Save image", {
                    val b = card ?: return@ClButton
                    val v = android.content.ContentValues().apply { put(android.provider.MediaStore.Images.Media.DISPLAY_NAME, "cipherline-profile.png"); put(android.provider.MediaStore.Images.Media.MIME_TYPE, "image/png"); put(android.provider.MediaStore.Images.Media.RELATIVE_PATH, "Pictures/Cipherline") }
                    val uri = ctx.contentResolver.insert(android.provider.MediaStore.Images.Media.EXTERNAL_CONTENT_URI, v)
                    note = if (uri != null && runCatching { ctx.contentResolver.openOutputStream(uri)?.use { b.compress(android.graphics.Bitmap.CompressFormat.PNG, 100, it) } }.isSuccess) "Saved to Pictures/Cipherline." else "Could not save the image."
                }, variant = chat.cipherline.nativeapp.design.ClButtonVariant.Ghost, enabled = card != null)
            }
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                chat.cipherline.nativeapp.design.ClButton("Share link", {
                    ctx.startActivity(android.content.Intent.createChooser(android.content.Intent(android.content.Intent.ACTION_SEND).setType("text/plain").putExtra(android.content.Intent.EXTRA_TEXT, "Add me on Cipherline ($tag): $url"), "Share profile"))
                }, variant = chat.cipherline.nativeapp.design.ClButtonVariant.Ghost, size = chat.cipherline.nativeapp.design.ClButtonSize.Sm, enabled = loaded)
                chat.cipherline.nativeapp.design.ClButton("Copy link", {
                    (ctx.getSystemService(android.content.Context.CLIPBOARD_SERVICE) as android.content.ClipboardManager).setPrimaryClip(android.content.ClipData.newPlainText("Cipherline invite link", url)); note = "Link copied."
                }, variant = chat.cipherline.nativeapp.design.ClButtonVariant.Ghost, size = chat.cipherline.nativeapp.design.ClButtonSize.Sm, enabled = loaded)
            }
            note?.let { ClText(it, Cl.Roles.caption, ClTone.Tertiary) }
        }
    }
}

/**
 * Desktop `ProfileBadgeRow size="sm"` on a Friends row: the admin / egg-hunter badges as small icon-only medallions
 * (the label is the accessibility description). At most 6 (the core already sorts and caps them).
 */
@Composable
fun FriendBadgeRow(badges: List<uniffi.cl_ffi.FriendBadgeFfi>) {
    if (badges.isEmpty()) return
    Row(horizontalArrangement = Arrangement.spacedBy(3.dp), verticalAlignment = Alignment.CenterVertically) {
        badges.forEach { b ->
            val c = badgeColor(b.color)
            Box(Modifier.size(16.dp).background(c.copy(alpha = .16f), CircleShape).border(1.dp, c.copy(alpha = .35f), CircleShape).semantics { contentDescription = "Badge: ${b.label}" }, contentAlignment = Alignment.Center) {
                LucideIcon(b.icon, 10.dp, c, 2.2f)
            }
        }
    }
}
