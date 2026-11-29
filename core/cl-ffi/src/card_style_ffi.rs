//! Message card styles across the FFI (core `cl_sync::card_style`): the resolved card a row / the composer
//! draws (concrete colours only, never sender strings), the picker's choices (desktop's templates + "My
//! styles"), the reader's mode, and send / edit carrying a style. The phone never authors a style.
use super::*;
use cl_sync::card_style as cs;
use serde_json::Value;

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct CardStopFfi {
    /// 0xAARRGGBB.
    pub color: u32,
    /// Percent along the gradient line, 0..100.
    pub at: f32,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct CardShadowFfi {
    pub x: f32,
    pub y: f32,
    pub blur: f32,
    pub spread: f32,
    pub color: u32,
    /// The pulse animation's dim end.
    pub dim_color: u32,
    pub dim_blur: f32,
}

/// What to draw for one card, already validated, clamped and readability-checked in the reader's theme
/// (desktop `resolveCardStyle`). Lengths are dp (desktop px). Colours are 0xAARRGGBB.
#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct CardFfi {
    /// `none` | `solid` | `linear` | `radial`.
    pub bg_kind: String,
    pub bg_repeating: bool,
    pub bg_color: u32,
    /// CSS angle: 0 = to top, clockwise.
    pub bg_angle: f32,
    pub bg_circle: bool,
    pub bg_stops: Vec<CardStopFfi>,
    /// `none` | `sides` | `gradient` (a gradient ring: paint the padding box with `row_base` first).
    pub border_kind: String,
    /// `solid` | `dashed` | `dotted` | `double`.
    pub border_style: String,
    /// top, right, bottom, left.
    pub border_widths: Vec<f32>,
    pub border_colors: Vec<u32>,
    pub border_angle: f32,
    pub border_stops: Vec<CardStopFfi>,
    /// top-left, top-right, bottom-right, bottom-left.
    pub radius: Vec<f32>,
    pub pad_v: f32,
    /// The stripe's width is added on the left.
    pub pad_h: f32,
    pub shadows: Vec<CardShadowFfi>,
    /// How far shadows paint outside the card: top, right, bottom, left (empty = no shadows).
    pub reach: Vec<f32>,
    /// 0 = no stripe.
    pub stripe_width: f32,
    pub stripe_color: u32,
    /// The text colour inside the card (also the base for links / code / quote bars), or None = the app's own.
    pub text_color: Option<u32>,
    pub glow_color: Option<u32>,
    pub glow_blur: f32,
    /// `left` | `center` | `right`.
    pub align: String,
    pub heading_align: Option<String>,
    pub letter_spacing: f32,
    /// Draw the app's own hairline edge (the sender's border is missing or too faint).
    pub edge: bool,
    /// `drift` | `pulse` | `shimmer` (only in the full mode).
    pub animation: Option<String>,
    pub anim_seconds: f32,
    /// The row colour the card sits on (the gradient-border technique paints it under the background).
    pub row_base: u32,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct CardChoiceFfi {
    /// A template id (`rules`, …) or a "My styles" id.
    pub id: String,
    pub label: String,
    /// A template's hint; "" for My styles.
    pub hint: String,
    /// The normalised style JSON to send.
    pub style_json: String,
    /// The preview card (static: no animation in a list).
    pub card: Option<CardFfi>,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct CardChoicesFfi {
    /// May the user style a message here (desktop cardStylePostingGate)?
    pub allowed: bool,
    /// Why not, when not.
    pub reason: Option<String>,
    pub templates: Vec<CardChoiceFfi>,
    pub library: Vec<CardChoiceFfi>,
}

fn stops(s: &[cs::Stop]) -> Vec<CardStopFfi> {
    s.iter().map(|x| CardStopFfi { color: cs::argb(&x.color), at: x.at as f32 }).collect()
}

pub(crate) fn card_ffi(r: &cs::Resolved, theme: &cs::Theme) -> CardFfi {
    let base = cs::rgba_of(theme.background).unwrap_or([11.0, 15.0, 30.0, 1.0]);
    let mut c = CardFfi {
        bg_kind: "none".into(), bg_repeating: false, bg_color: 0, bg_angle: 180.0, bg_circle: false, bg_stops: vec![],
        border_kind: "none".into(), border_style: "solid".into(), border_widths: vec![], border_colors: vec![], border_angle: 180.0, border_stops: vec![],
        radius: r.radius.iter().map(|x| *x as f32).collect(), pad_v: r.padding.0 as f32, pad_h: r.padding.1 as f32,
        shadows: r.shadows.iter().map(|s| CardShadowFfi { x: s.x as f32, y: s.y as f32, blur: s.blur as f32, spread: s.spread as f32, color: cs::argb(&s.color), dim_color: cs::argb(&s.dim_color), dim_blur: s.dim_blur as f32 }).collect(),
        reach: r.reach.map(|x| x.iter().map(|v| *v as f32).collect()).unwrap_or_default(),
        stripe_width: r.stripe.as_ref().map(|s| s.0 as f32).unwrap_or(0.0), stripe_color: r.stripe.as_ref().map(|s| cs::argb(&s.1)).unwrap_or(0),
        text_color: r.text.as_ref().map(cs::argb), glow_color: r.glow.as_ref().map(|g| cs::argb(&g.1)), glow_blur: r.glow.as_ref().map(|g| g.0 as f32).unwrap_or(0.0),
        align: r.align.clone().unwrap_or_else(|| "left".into()), heading_align: r.heading_align.clone(), letter_spacing: r.letter_spacing.unwrap_or(0.0) as f32,
        edge: r.edge, animation: r.animation.as_ref().map(|a| a.0.clone()), anim_seconds: r.animation.as_ref().map(|a| a.1 as f32).unwrap_or(8.0),
        row_base: cs::argb(&base),
    };
    match &r.background {
        Some(cs::Background::Solid(col)) => { c.bg_kind = "solid".into(); c.bg_color = cs::argb(col); }
        Some(cs::Background::Linear { repeating, angle, stops: st }) => { c.bg_kind = "linear".into(); c.bg_repeating = *repeating; c.bg_angle = *angle as f32; c.bg_stops = stops(st); }
        Some(cs::Background::Radial { repeating, circle, stops: st }) => { c.bg_kind = "radial".into(); c.bg_repeating = *repeating; c.bg_circle = *circle; c.bg_stops = stops(st); }
        None => {}
    }
    match &r.border {
        Some(cs::Border::Sides { widths, style, colors }) => {
            c.border_kind = "sides".into(); c.border_style = style.clone();
            c.border_widths = widths.iter().map(|w| *w as f32).collect(); c.border_colors = colors.iter().map(cs::argb).collect();
        }
        Some(cs::Border::Gradient { width, angle, stops: st }) => {
            c.border_kind = "gradient".into(); c.border_widths = vec![*width as f32; 4]; c.border_angle = *angle as f32; c.border_stops = stops(st);
        }
        None => {}
    }
    c
}

/// The validated style of a stored row (text rows only) and its card in `mode`.
pub(crate) fn row_card(kind: &str, content_json: &str, mode: cs::Mode) -> (Option<String>, Option<CardFfi>) {
    if kind != "text" || !content_json.contains("card_style") { return (None, None); }
    let Some(style) = serde_json::from_str::<Value>(content_json).ok().and_then(|v| cs::of_content(&v)) else { return (None, None) };
    let card = cs::resolve(&style, mode, &cs::DARK).map(|r| card_ffi(&r, &cs::DARK));
    (Some(style.to_string()), card)
}

fn choice(id: &str, label: &str, hint: &str, style: &Value) -> CardChoiceFfi {
    CardChoiceFfi {
        id: id.into(), label: label.into(), hint: hint.into(), style_json: style.to_string(),
        card: cs::resolve(style, cs::Mode::Static, &cs::DARK).map(|r| card_ffi(&r, &cs::DARK)),
    }
}

impl ClEngine {
    /// The mode a thread's rows resolve in (the reader's mode and the server's; "Show plain" and the OS
    /// reduced-motion setting are applied by the UI).
    pub(crate) fn row_card_mode(&self, conversation_id: &str) -> cs::Mode {
        let user = self.engine.setting(cs::MODE_SETTING);
        cs::effective_mode(user.as_deref(), self.engine.channel_message_styles(conversation_id).as_deref(), false, false)
    }
}

#[uniffi::export]
impl ClEngine {
    /// Appearance → Message styles: `all` | `static` | `plain` (desktop default `all`).
    pub fn message_styles_mode(&self) -> String {
        self.engine.setting(cs::MODE_SETTING).filter(|m| cs::USER_MODES.contains(&m.as_str())).unwrap_or_else(|| "all".into())
    }

    pub fn set_message_styles_mode(&self, mode: String) -> Result<(), ClError> {
        if !cs::USER_MODES.contains(&mode.as_str()) { return Ok(()); }
        Ok(self.engine.set_setting(cs::MODE_SETTING, Some(&mode))?)
    }

    /// May the user put a card style on a message here (desktop cardStylePostingGate; UX only, the API enforces it)?
    pub fn can_style_messages(&self, conversation_id: String) -> bool {
        self.engine.can_style_messages(&conversation_id)
    }

    /// The picker: may the user style here, desktop's templates and "My styles", each with its preview card.
    pub fn card_style_choices(&self, conversation_id: String) -> CardChoicesFfi {
        let allowed = self.engine.can_style_messages(&conversation_id);
        let reason = (!allowed).then(|| {
            if self.engine.channel_message_styles(&conversation_id).as_deref() == Some("off") { "Message styles are turned off in this server".to_owned() }
            else { "You need the Style Messages permission in this channel".to_owned() }
        });
        let templates = cs::TEMPLATES.iter().filter_map(|t| serde_json::from_str::<Value>(t.style).ok().map(|s| choice(t.id, t.label, t.hint, &s))).collect();
        CardChoicesFfi { allowed, reason, templates, library: self.card_library_items() }
    }

    /// "My styles", for Settings → Message styles (read-only on the phone).
    pub fn card_library_items(&self) -> Vec<CardChoiceFfi> {
        self.engine.card_library().iter().map(|i| choice(&i.id, &i.name, "", &i.style)).collect()
    }

    /// The composer's live card for the style the next message (or the edit) carries, drawn exactly like
    /// the sent row's card (desktop composerCardMode: the author's own "Plain" never hides it).
    pub fn card_style_preview(&self, style_json: String, conversation_id: String) -> Option<CardFfi> {
        let style: Value = serde_json::from_str(&style_json).ok()?;
        let user = self.engine.setting(cs::MODE_SETTING);
        let mode = cs::composer_mode(user.as_deref(), self.engine.channel_message_styles(&conversation_id).as_deref(), false);
        cs::resolve(&style, mode, &cs::DARK).map(|r| card_ffi(&r, &cs::DARK))
    }

    /// A short name for a style: its template's, its "My styles" name, or "Custom" (desktop cardStyleLabel).
    pub fn card_style_label(&self, style_json: String) -> Option<String> {
        let style: Value = serde_json::from_str(&style_json).ok()?;
        cs::label_of(&style, &self.engine.card_library())
    }

    /// `send_text_styled` with a card style for THIS message (None = plain).
    pub fn send_text_carded(&self, conversation_id: String, text: String, reply_to_id: Option<String>, font: Option<String>, size: Option<String>, card_style_json: Option<String>) -> Result<String, ClError> {
        let _g = self.rt.enter();
        let card = card_style_json.and_then(|j| serde_json::from_str::<Value>(&j).ok());
        Ok(self.engine.send_reply_carded(&conversation_id, &text, reply_to_id.as_deref(), font.as_deref(), size.as_deref(), card.as_ref())?)
    }

    /// `edit_message_styled` that may change the card style: `card_touched` false = keep the original's
    /// (no field on the wire); true with None = remove it; true with a style = replace it.
    pub fn edit_message_carded(&self, id: String, text: String, font: Option<String>, size: Option<String>, card_touched: bool, card_style_json: Option<String>) -> Result<(), ClError> {
        let _g = self.rt.enter();
        let card = card_style_json.and_then(|j| serde_json::from_str::<Value>(&j).ok());
        let arg = if card_touched { Some(card.as_ref()) } else { None };
        Ok(self.engine.edit_message_carded(&id, &text, font.as_deref(), size.as_deref(), arg)?)
    }
}
