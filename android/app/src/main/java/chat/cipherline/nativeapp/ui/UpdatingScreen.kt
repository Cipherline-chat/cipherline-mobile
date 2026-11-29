package chat.cipherline.nativeapp.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import kotlinx.coroutines.delay
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import chat.cipherline.nativeapp.design.Cl

/** Shown while the first-launch React Native import runs (docs/MIGRATION.md). */
@Composable
fun UpdatingScreen() {
    Column(
        Modifier.fillMaxSize().background(Cl.Colors.abyss).padding(32.dp),
        verticalArrangement = Arrangement.Center,
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        CircularProgressIndicator(Modifier.size(32.dp), color = Color(0xFF9AA7C7), strokeWidth = 3.dp)
        Text("Updating Cipherline…", color = Color(0xFFE6EAF5), fontSize = 17.sp, modifier = Modifier.padding(top = 20.dp))
        Text("Moving your chats and keys over. This only happens once.", color = Color(0xFF9AA7C7), fontSize = 13.sp, modifier = Modifier.padding(top = 6.dp))
        // SOC-104 (desktop LoadingTip): a plain or dry line, changing every 3 s, from desktop's list minus the keyboard-only tips.
        val start = remember { LOADING_TIPS.indices.random() }
        var step by remember { mutableIntStateOf(0) }
        LaunchedEffect(Unit) { while (true) { delay(3000); step++ } }
        Text(LOADING_TIPS[(start + step) % LOADING_TIPS.size], color = Color(0xFF6B7794), fontSize = 12.sp, modifier = Modifier.padding(top = 28.dp))
    }
}

/** Desktop `LOADING_TIPS` (utils/loadingTips.ts) without the tips that only make sense with a keyboard or mouse. Static strings. */
private val LOADING_TIPS = listOf(
    "Messages are encrypted before they leave this device.",
    "Type @ to mention someone.",
    "Safety numbers let you check you are talking to who you think you are.",
    "The Screen Lock hides everything until you enter your PIN.",
    "Encrypted backups can go to any folder you choose.",
    "You can message yourself. Search your own name.",
    "A reaction that did not go through turns red, with Retry and Remove.",
    "The padlock in a call tells you if anyone in it is not encrypted.",
    "We cannot read your messages. It saves us a lot of time.",
    "The bar below has no percentage. We would be guessing.",
    "We did consider a progress bar that lies. We did not.",
    "No ads were loaded during this wait.",
    "If this takes long enough, you can read all of these.",
    "The next line is not better.",
    "A watched app loads at exactly the same speed.",
    "Status: loading. Mood: professional.",
    "Still here. So are you.",
    "Fun fact: this is not a fun fact.",
    "Somewhere, a server is relaying something it cannot read.",
    "Nobody has ever been faster by refreshing.",
)
