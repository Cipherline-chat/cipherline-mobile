//! The five built-in themes — GENERATED from desktop `apps/desktop/src/theme/themes.ts` (origin/staging 5c9ea1fce)
//! via `test-vectors/app-themes-desktop.json` (`builtins`). Do not edit by hand: regenerate from the fixture.
//! `app_theme::tests` re-checks every value against the fixture.

use super::{Scheme, BuiltinTheme};

pub const PALETTE_TOKENS: [&str; 49] = ["abyss", "deep", "surface", "raise", "border", "sink", "lume", "lume-hi", "lume-press", "lume-deep", "on-lume", "flash", "flash-press", "flash-deep", "on-flash", "glow", "on-glow", "ok", "danger", "text", "muted", "faint", "border-strong", "bright", "shade", "dot-hole", "lume-text", "flash-text", "glow-text", "ok-text", "danger-text", "info-text", "lume-ui", "ok-dot", "idle-dot", "dnd-dot", "offline-dot", "pure-white", "pure-black", "code-text", "code-kw", "code-str", "code-num", "code-lit", "code-type", "code-add", "code-del", "keys-alert", "keys-ink"];
pub const ALPHA_TOKENS: [&str; 7] = ["lume-tint", "flash-tint", "scrim-egg", "scrim-egg-core", "overlay-hover", "overlay-press", "scrim"];
pub const EFFECT_TOKENS: [&str; 11] = ["shadow-menu", "shadow-press", "glow-lume", "glow-lume-hot", "shadow-card", "shadow-pop", "elev-1", "elev-2", "elev-3", "shadow-panel", "shadow-composer"];

pub static BUILTINS: [BuiltinTheme; 5] = [
    BuiltinTheme {
        id: "dark", name: "Dark", scheme: Scheme::Dark, high_contrast: false, name_min_contrast: 1.0,
        palette: ["#0B0F1E", "#131A30", "#1C2542", "#243056", "#2A3558", "#0A1120", "#25E0C8", "#3BEAD6", "#12B79F", "#0E8F7C", "#06251F", "#FF6B5E", "#D14A3F", "#B23A30", "#3A0E0A", "#FFC94D", "#4A3406", "#4ADE80", "#FF5C7A", "#F4F7FF", "#A7B3D4", "#8591B5", "#6B78A0", "#FFFFFF", "#000000", "#000000", "#25E0C8", "#FF6B5E", "#FFC94D", "#4ADE80", "#FF5C7A", "#5E8EE0", "#25E0C8", "#4ADE80", "#FFC94D", "#FF6B5E", "#5E6B8F", "#FFFFFF", "#000000", "#DCE3F5", "#C7A6FF", "#FFD47A", "#FF9F85", "#FF8A7E", "#7CC9FF", "#6EE79A", "#FF8A9E", "#FFC94D", "#0B0F1E"],
        alpha: ["rgba(37,224,200,.12)", "rgba(255,107,94,.12)", "rgba(5, 8, 20, .78)", "rgba(5, 8, 20, .5)", "rgba(255,255,255,.06)", "rgba(255,255,255,.1)", "rgba(5,8,20,.72)"],
        effects: ["0 14px 34px rgba(0,0,0,.5)", "inset 0 3px 7px rgba(0,0,0,.45)", "0 0 14px rgba(37,224,200,.22)", "0 0 14px rgba(37,224,200,.6)", "0 10px 30px rgba(0,0,0,.35)", "0 18px 40px rgba(0,0,0,.5)", "0 0 0 0 transparent", "0 0 0 0 transparent", "0 0 0 0 transparent", "0 14px 34px rgba(0,0,0,.35)", "0 2px 12px rgba(0,0,0,.22)"],
        boot_gradient: ["#131A30", "#0F1526", "#0B0F1E"],
    },
    BuiltinTheme {
        id: "light", name: "Light", scheme: Scheme::Light, high_contrast: false, name_min_contrast: 4.5,
        palette: ["#FFF8EE", "#FFFFFF", "#F6EEE1", "#EEE1CB", "#E6D6BD", "#FBF4E8", "#25E0C8", "#3BEAD6", "#12B79F", "#0A6B60", "#06251F", "#FF6B5E", "#D14A3F", "#B23A30", "#3A0E0A", "#FFC94D", "#4A3406", "#4ADE80", "#FF5C7A", "#1C2240", "#4E5573", "#5A6383", "#8C7D66", "#1C2240", "#3C2C14", "#FFFFFF", "#0A6B60", "#B42318", "#8A4B05", "#166534", "#B4234A", "#1D4ED8", "#0E8F7C", "#1F9D55", "#B7791F", "#D63B57", "#7C8398", "#FFFFFF", "#000000", "#1C2240", "#7B30C9", "#0A6B3D", "#A3480A", "#B42318", "#0B5CAD", "#166534", "#B4234A", "#25E0C8", "#0B0F1E"],
        alpha: ["rgba(37,224,200,.18)", "#FFEDEA", "rgba(5, 8, 20, .78)", "rgba(5, 8, 20, .5)", "rgba(28,34,64,.05)", "rgba(28,34,64,.09)", "rgba(28,34,64,.34)"],
        effects: ["0 18px 40px -12px rgba(60,44,20,.25), 0 2px 8px rgba(60,44,20,.08)", "inset 0 3px 7px rgba(60,44,20,.16)", "0 10px 30px -8px rgba(10,116,102,.25)", "0 10px 26px -6px rgba(10,116,102,.45)", "0 1px 0 rgba(255,255,255,.9) inset, 0 22px 44px -28px rgba(92,64,24,.28), 0 2px 6px -2px rgba(92,64,24,.08)", "0 18px 40px -18px rgba(60,44,20,.32), 0 3px 8px -3px rgba(60,44,20,.12)", "0 1px 2px rgba(60,44,20,.06), 0 6px 16px -10px rgba(60,44,20,.30)", "0 18px 40px -18px rgba(60,44,20,.32), 0 3px 8px -3px rgba(60,44,20,.12)", "0 24px 48px -24px rgba(60,44,20,.30), 0 3px 10px -4px rgba(60,44,20,.10)", "0 24px 48px -24px rgba(60,44,20,.30), 0 3px 10px -4px rgba(60,44,20,.10)", "0 1px 2px rgba(60,44,20,.06), 0 6px 16px -8px rgba(60,44,20,.28)"],
        boot_gradient: ["#FFFDF8", "#FFF8EE", "#FBF4E8"],
    },
    BuiltinTheme {
        id: "midnight", name: "Midnight", scheme: Scheme::Dark, high_contrast: false, name_min_contrast: 4.5,
        palette: ["#000000", "#0A0C12", "#131722", "#1C2130", "#2C3346", "#05060A", "#25E0C8", "#3BEAD6", "#12B79F", "#0E8F7C", "#06251F", "#FF6B5E", "#D14A3F", "#B23A30", "#3A0E0A", "#FFC94D", "#4A3406", "#4ADE80", "#FF5C7A", "#F2F5FC", "#A8B1C6", "#8A93A9", "#687290", "#FFFFFF", "#000000", "#000000", "#25E0C8", "#FF6B5E", "#FFC94D", "#4ADE80", "#FF5C7A", "#5E8EE0", "#25E0C8", "#4ADE80", "#FFC94D", "#FF6B5E", "#6B7591", "#FFFFFF", "#000000", "#DCE3F5", "#C7A6FF", "#FFD47A", "#FF9F85", "#FF8A7E", "#7CC9FF", "#6EE79A", "#FF8A9E", "#FFC94D", "#0B0F1E"],
        alpha: ["rgba(37,224,200,.12)", "rgba(255,107,94,.12)", "rgba(5, 8, 20, .78)", "rgba(5, 8, 20, .5)", "rgba(255,255,255,.06)", "rgba(255,255,255,.1)", "rgba(0,0,0,.8)"],
        effects: ["0 14px 34px rgba(0,0,0,.8)", "inset 0 3px 7px rgba(0,0,0,.6)", "0 0 8px rgba(37,224,200,.1)", "0 0 10px rgba(37,224,200,.3)", "0 10px 30px rgba(0,0,0,.6)", "0 18px 40px rgba(0,0,0,.75)", "0 0 0 0 transparent", "0 0 0 0 transparent", "0 0 0 0 transparent", "0 0 0 0 transparent", "0 2px 12px rgba(0,0,0,.5)"],
        boot_gradient: ["#05070C", "#020306", "#000000"],
    },
    BuiltinTheme {
        id: "hc-dark", name: "High contrast dark", scheme: Scheme::Dark, high_contrast: true, name_min_contrast: 8.0,
        palette: ["#000000", "#000000", "#0E1015", "#1E232C", "#9AA3B5", "#000000", "#25E0C8", "#5FF5E2", "#12B79F", "#0E8F7C", "#000000", "#FF7A6E", "#D14A3F", "#B23A30", "#000000", "#FFC94D", "#000000", "#4ADE80", "#FF7D95", "#FFFFFF", "#E2E7F0", "#C8CFDB", "#D2D8E3", "#FFFFFF", "#000000", "#000000", "#3DF0D9", "#FF9A90", "#FFD873", "#7CF0A6", "#FF9AAD", "#9EC1FF", "#25E0C8", "#4ADE80", "#FFC94D", "#FF6B5E", "#A0A8B8", "#FFFFFF", "#000000", "#F2F5FF", "#D9C2FF", "#FFE09A", "#FFB8A3", "#FFA79E", "#A6DBFF", "#8EF0B2", "#FFA8B8", "#FFC94D", "#0B0F1E"],
        alpha: ["rgba(37,224,200,.2)", "rgba(255,122,110,.2)", "rgba(5, 8, 20, .78)", "rgba(5, 8, 20, .5)", "rgba(255,255,255,.14)", "rgba(255,255,255,.22)", "rgba(0,0,0,.85)"],
        effects: ["0 14px 34px rgba(0,0,0,.7)", "inset 0 3px 7px rgba(0,0,0,.6)", "0 0 0 0 transparent", "0 0 0 0 transparent", "0 0 0 0 transparent", "0 18px 40px rgba(0,0,0,.7)", "0 0 0 0 transparent", "0 0 0 0 transparent", "0 0 0 0 transparent", "0 0 0 0 transparent", "0 0 0 0 transparent"],
        boot_gradient: ["#000000", "#000000", "#000000"],
    },
    BuiltinTheme {
        id: "hc-light", name: "High contrast light", scheme: Scheme::Light, high_contrast: true, name_min_contrast: 8.0,
        palette: ["#FFFFFF", "#FFFFFF", "#FFFFFF", "#E4E8EF", "#5C6478", "#F2F4F8", "#25E0C8", "#3BEAD6", "#12B79F", "#0A6B60", "#000000", "#FF6B5E", "#D14A3F", "#B23A30", "#000000", "#FFC94D", "#000000", "#4ADE80", "#FF5C7A", "#0A0E1F", "#262C40", "#373E54", "#1C2240", "#0A0E1F", "#000000", "#FFFFFF", "#005248", "#8A140D", "#5E3300", "#0B5228", "#931236", "#1036A0", "#00594F", "#13703A", "#8A5A00", "#C4261A", "#5C6478", "#FFFFFF", "#000000", "#0A0E1F", "#5B1FA6", "#0B5A2A", "#7A3300", "#8A140D", "#0A4A8C", "#0B5228", "#931236", "#25E0C8", "#0B0F1E"],
        alpha: ["rgba(0,89,79,.12)", "#FFE3E0", "rgba(5, 8, 20, .78)", "rgba(5, 8, 20, .5)", "rgba(10,14,31,.08)", "rgba(10,14,31,.14)", "rgba(10,14,31,.6)"],
        effects: ["0 8px 24px rgba(0,0,0,.22)", "inset 0 2px 5px rgba(0,0,0,.2)", "0 0 0 0 transparent", "0 0 0 0 transparent", "0 0 0 0 transparent", "0 12px 28px rgba(0,0,0,.22)", "0 0 0 0 transparent", "0 0 0 0 transparent", "0 0 0 0 transparent", "0 0 0 0 transparent", "0 0 0 0 transparent"],
        boot_gradient: ["#FFFFFF", "#FFFFFF", "#FFFFFF"],
    },
];
