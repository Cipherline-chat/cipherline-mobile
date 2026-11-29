package chat.cipherline.nativeapp.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClText

/** Dev-only contact sheet (`--es page cosmetics` / `cosmetics-fx`): every decoration (and effect) in one grid, for visual review against desktop. */
@Composable
fun CosmeticsContactSheet(effects: Boolean, ids: Set<String>? = null, size: Int = 56) {
    Column(Modifier.fillMaxSize().background(Cl.Colors.abyss).statusBarsPadding().verticalScroll(rememberScrollState()).padding(12.dp)) {
        if (!effects) {
            DECORATIONS.filter { ids == null || ids == setOf("") || it.id in ids }.chunked(4).forEach { row ->
                Row(Modifier.fillMaxWidth().padding(vertical = 10.dp), horizontalArrangement = Arrangement.SpaceEvenly) {
                    row.forEach { d -> Column(horizontalAlignment = Alignment.CenterHorizontally, modifier = Modifier.width(80.dp)) {
                        Box(Modifier.padding(10.dp)) { DecoratedAvatar("sheet-${d.id}", "Tatakai", size.dp, CosmeticLook(decoration = d.id), animate = false) }
                        ClText(d.label, Cl.Roles.caption, maxLines = 1)
                    } }
                }
            }
        } else {
            EFFECTS.filter { ids == null || it.id in ids }.chunked(2).forEach { row ->
                Row(Modifier.fillMaxWidth().padding(vertical = 6.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    row.forEach { e -> Column(Modifier.weight(1f)) {
                        Box(Modifier.fillMaxWidth().height(110.dp).background(Cl.Colors.deep).clipToBounds()) { ProfileEffectLayer(e.id, emptyMap(), null, Modifier.fillMaxSize()) }
                        ClText(e.label, Cl.Roles.caption, maxLines = 1)
                    } }
                }
            }
        }
    }
}
