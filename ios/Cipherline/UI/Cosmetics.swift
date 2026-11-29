import SwiftUI

// Avatar decorations + profile effects: catalog (ids, names, art copy) and option schemas (desktop
// `utils/profileCosmetics.ts`, twin of Android ui/Cosmetics.kt). The unlock RULES are not here: they live in the
// core (`cl-sync/cosmetic_unlock.rs`, FFI `cosmeticItemStates`), one function for both phones. The server enforces
// every rule; the picker only reflects it (a locked item says how it is earned, never "upgrade").

struct CosmeticItem: Identifiable { let id: String; let label: String; let blurb: String }

/// The core's per-item state as the pure rule reads it (see `CosmeticAccess.swift`).
func cosmeticAccess(_ s: CosmeticItemStateFfi?, equipped: Bool) -> CosmeticAccess {
    cosmeticAccessRule(s.map { CosmeticTileState(selectable: $0.selectable, loading: $0.loading, shortHint: $0.shortHint, reason: $0.reason) }, equipped: equipped)
}

enum OptSpec {
    case hue(String = "Colour")
    case range(String, String, [String])      // key, label, words
    case choice(String, [String], Int = 0)
    case colour(String, [(String, String)])
    case image(String)
}
private let intensity = ["Soft", "Medium", "Bold"], densityWords = ["Sparse", "Some", "Lots"], speedWords = ["Slow", "Steady", "Quick"], few = ["Few", "Some", "Lush"]
private func glow(_ l: String = "Glow") -> OptSpec { .range("i", l, intensity) }
private func density(_ l: String = "Density", _ w: [String] = densityWords) -> OptSpec { .range("n", l, w) }
private func speed(_ l: String = "Speed") -> OptSpec { .range("s", l, speedWords) }
let seaFan = [("Violet", "#9C6BFF"), ("Crimson", "#FF4F6D"), ("Gold", "#FFC94D"), ("Ivory", "#F1E6D2")]
let auroraRing = [("Lume", "#25E0C8"), ("Borealis", "#5CFF9D"), ("Dusk", "#B57BFF"), ("Ember", "#FF8A4D")]
let circlet = [("Gold", "#FFC94D"), ("Silver", "#DCE4F7"), ("Rose gold", "#F4A38C")]
let neon = [("Pink & cyan", "#FF4FB8"), ("Lime & violet", "#B6FF3C"), ("Amber & red", "#FFB23C"), ("Ice & blue", "#BDF4FF")]
let neonOuter = ["#3CE8FF", "#B07BFF", "#FF4D3C", "#4D7DFF"]
let pearl = [("Akoya", "#F4F1EA"), ("Golden", "#F2C979"), ("Tahitian", "#5B6478"), ("Rose", "#F6C6CF")]
let auroraFx = [("Borealis", "#5CFF9D"), ("Lume", "#25E0C8"), ("Dusk", "#B57BFF"), ("Ember", "#FF8A4D")]
let ghost = [("Wisp", "#9DFFCF"), ("Pumpkin", "#FF9A3C"), ("Spectral", "#9CC8FF")]
let huePresets = [172, 200, 222, 262, 300, 340, 18, 44, 140]

let decorations: [CosmeticItem] = [
    CosmeticItem(id: "lume-ring", label: "Lume ring", blurb: "A clean ring of light with a glint that travels around it."),
    CosmeticItem(id: "deep-dash", label: "Deep dash", blurb: "A dashed ring that turns slowly. Try Morse."),
    CosmeticItem(id: "keys-peek", label: "Keys peeking", blurb: "Keys, peeking over the top of your avatar."),
    CosmeticItem(id: "dive-bezel", label: "Dive bezel", blurb: "A diver's watch bezel with a lume pip at twelve."),
    CosmeticItem(id: "seagrass", label: "Seagrass", blurb: "Long ribbons of eelgrass leaning in the current."),
    CosmeticItem(id: "kelp", label: "Kelp", blurb: "A kelp bed rising up your left side, swaying slowly."),
    CosmeticItem(id: "sea-fan", label: "Sea fan", blurb: "A gorgonian fan growing up behind you."),
    CosmeticItem(id: "neon-ring", label: "Neon", blurb: "Two tubes of neon, bent around you, humming."),
    CosmeticItem(id: "crystal-ring", label: "Crystal ring", blurb: "A faceted band of crystal with light running through the cuts."),
    CosmeticItem(id: "aurora-ring", label: "Aurora ring", blurb: "Colours flowing around the ring."),
    CosmeticItem(id: "star-chart", label: "Star chart", blurb: "Your own constellations, charted around you."),
    CosmeticItem(id: "abyss-halo", label: "Abyss halo", blurb: "A halo breathing slowly in the dark."),
    CosmeticItem(id: "manta", label: "Manta", blurb: "A manta banking over your avatar, lit from above."),
    CosmeticItem(id: "eclipse", label: "Eclipse", blurb: "You are the moon: the corona streams out around you."),
    CosmeticItem(id: "circlet", label: "Circlet", blurb: "A circlet of light floating over you, its gems turning."),
    CosmeticItem(id: "pearl-string", label: "Pearl string", blurb: "A string of pearls, one for every safety number you checked."),
    CosmeticItem(id: "orrery", label: "Orrery", blurb: "Moons on a tilted orbit, passing behind you and in front."),
    CosmeticItem(id: "jack-o-lantern", label: "Jack-o'-lantern", blurb: "A carved pumpkin with a candle that flickers."),
    CosmeticItem(id: "bat-halo", label: "Bat halo", blurb: "Bats circling you under a rising moon."),
    CosmeticItem(id: "frost-crown", label: "Frost crown", blurb: "Ice crystals growing along the top of your avatar."),
]
let effects: [CosmeticItem] = [
    CosmeticItem(id: "bubbles", label: "Bubbles", blurb: "Bubbles wobbling up through the card."),
    CosmeticItem(id: "glimmer", label: "Glimmer", blurb: "Points of light that catch and fade."),
    CosmeticItem(id: "plankton", label: "Plankton", blurb: "Tiny motes drifting up through the card."),
    CosmeticItem(id: "sonar", label: "Sonar", blurb: "A slow ping out from your avatar."),
    CosmeticItem(id: "current", label: "Current", blurb: "Threads of light carried on a deep current."),
    CosmeticItem(id: "keepsake-rain", label: "Keepsake rain", blurb: "Your avatar, or one of your own emojis, drifting down the card."),
    CosmeticItem(id: "god-rays", label: "God rays", blurb: "Shafts of sunlight reaching down, with motes caught in them."),
    CosmeticItem(id: "confetti", label: "Confetti", blurb: "A celebration that never quite ends."),
    CosmeticItem(id: "bioluminescence", label: "Bioluminescence", blurb: "Lights waking up across the card, in waves."),
    CosmeticItem(id: "abyss-snow", label: "Abyss snow", blurb: "Marine snow sinking into the deep."),
    CosmeticItem(id: "shooting-stars", label: "Shooting stars", blurb: "A starry banner, and now and then a streak across it."),
    CosmeticItem(id: "aurora", label: "Aurora", blurb: "Curtains of the northern lights folding over the card."),
    CosmeticItem(id: "shoal", label: "Shoal", blurb: "A school of fish turning together around you."),
    CosmeticItem(id: "harmonograph", label: "Harmonograph", blurb: "Two pendulums tuned to a musical interval, drawing in light."),
    CosmeticItem(id: "web-of-trust", label: "Web of trust", blurb: "A constellation that links up around you."),
    CosmeticItem(id: "ghost-lights", label: "Ghost lights", blurb: "Will-o'-the-wisps drifting through the dark."),
    CosmeticItem(id: "first-snow", label: "First snow", blurb: "Big, slow snowflakes, every one different."),
]
let decorationOptions: [String: [OptSpec]] = [
    "lume-ring": [.hue(), .choice("Style", ["Single", "Double", "Halo"]), glow()],
    "deep-dash": [.hue(), .choice("Pattern", ["Dashes", "Dots", "Morse"]), speed("Spin")],
    "keys-peek": [.hue("Keys"), .choice("Mood", ["Happy", "Sleepy", "Wink"])],
    "dive-bezel": [.hue("Lume"), .choice("Markings", ["First quarter", "All around"])],
    "kelp": [.hue(), density("Fronds", few), speed("Sway")],
    "seagrass": [.hue(), density("Blades", few), speed("Sway")],
    "sea-fan": [.colour("Colour", seaFan), density("Branches", few)],
    "neon-ring": [.colour("Tubes", neon), .choice("Hum", ["Steady", "Flicker"])],
    "crystal-ring": [.hue("Crystal"), .choice("Cut", ["Clear", "Prism"]), glow("Sparkle")],
    "aurora-ring": [.colour("Palette", auroraRing), speed("Flow")],
    "star-chart": [.hue(), density("Stars", densityWords), .choice("Lines", ["Linked", "Stars only"])],
    "abyss-halo": [.hue(), glow()],
    "manta": [.choice("Species", ["Reef manta", "Black manta"]), .hue("Rim light")],
    "eclipse": [.hue("Corona"), .choice("Moment", ["Totality", "Diamond ring"]), glow("Brightness")],
    "circlet": [.colour("Metal", circlet), .hue("Gems")],
    "pearl-string": [.colour("Pearls", pearl)],
    "orrery": [.hue("Orbit"), .choice("Moons", ["One", "Two", "Three"], 1), speed()],
    "jack-o-lantern": [.choice("Carving", ["Grin", "Spooky", "Sweet"]), glow("Candle")],
    "bat-halo": [.choice("Bats", ["Three", "Five"]), .hue("Moon")],
    "frost-crown": [.hue("Ice"), density("Crystals", densityWords)],
]
let effectOptions: [String: [OptSpec]] = [
    "bubbles": [.hue(), density()],
    "glimmer": [.hue(), density()],
    "plankton": [.hue(), density()],
    "sonar": [.hue(), speed("Ping rate")],
    "current": [.hue(), density("Streams"), speed()],
    "god-rays": [.hue("Light"), glow("Brightness"), speed("Drift")],
    "keepsake-rain": [.image("Image"), density("Amount"), speed("Fall speed")],
    "confetti": [density()],
    "bioluminescence": [.hue(), density()],
    "abyss-snow": [density(), speed()],
    "shooting-stars": [.hue("Trails"), density("Stars")],
    "aurora": [.colour("Palette", auroraFx), glow("Brightness"), speed("Flow")],
    "shoal": [.hue("Fish"), density("School", ["Small", "Medium", "Large"])],
    "harmonograph": [.hue("Ink"), .choice("Interval", ["Fifth", "Fourth", "Octave"]), speed("Drift")],
    "web-of-trust": [.hue(), density("Nodes")],
    "ghost-lights": [.colour("Colour", ghost), density()],
    "first-snow": [density(), speed()],
]
func optionSpecs(decoration: Bool, id: String?) -> [OptSpec] { guard let id else { return [] }; return (decoration ? decorationOptions : effectOptions)[id] ?? [] }
