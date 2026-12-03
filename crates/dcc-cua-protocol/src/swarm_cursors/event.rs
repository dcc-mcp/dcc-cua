//! Event defaults, normalization, and deterministic color/text utilities for
//! `SwarmCursorEvent`.

use super::{
    MAX_AGENT_ID_CHARS, MAX_ANIM_DURATION_MS, MAX_AVATAR_CHARS, MAX_CURSOR_TTL_MS,
    MAX_DETAIL_CHARS, MAX_EVENT_CUSTOM_FX, MAX_KEY_CHARS, MAX_KEYS_COUNT, MAX_NAME_CHARS,
    MAX_PATH_POINTS, MAX_ROLE_CHARS, MAX_VERB_CHARS, SwarmCursorEffect, SwarmCursorEvent,
    SwarmCursorSpace, SwarmCursorTool, SwarmCustomElement, SwarmSignalSlot,
};

/// Sanitize user/agent display text by stripping control and bidi override chars.
#[must_use]
pub fn sanitize_display_text(input: &str, max_chars: usize) -> String {
    input
        .chars()
        .filter(|character| {
            !character.is_control()
                && !matches!(
                    *character,
                    '\u{2028}'
                        | '\u{2029}'
                        | '\u{200e}'
                        | '\u{200f}'
                        | '\u{202a}'..='\u{202e}'
                        | '\u{2066}'..='\u{2069}'
                )
        })
        .take(max_chars)
        .collect::<String>()
        .trim()
        .to_owned()
}

/// Parse `#RRGGBB` hex color into `(r, g, b)`.
#[must_use]
pub fn parse_hex_rgb(hex: &str) -> Option<(u8, u8, u8)> {
    let trimmed = hex.trim().strip_prefix('#').unwrap_or(hex.trim());
    if trimmed.len() != 6 || !trimmed.is_ascii() {
        return None;
    }
    let r = u8::from_str_radix(&trimmed[0..2], 16).ok()?;
    let g = u8::from_str_radix(&trimmed[2..4], 16).ok()?;
    let b = u8::from_str_radix(&trimmed[4..6], 16).ok()?;
    Some((r, g, b))
}

/// Deterministic vibrant accent color from an `agent_id`.
#[must_use]
pub fn default_agent_rgb(agent_id: &str) -> (u8, u8, u8) {
    const PALETTE: &[(u8, u8, u8)] = &[
        (0x7C, 0x5C, 0xFF), // Vivid Violet (Sculptor)
        (0x00, 0xC2, 0xFF), // Electric Cyan (CurveTech)
        (0xFF, 0x9F, 0x1C), // Warm Amber (Rigger)
        (0x10, 0xB9, 0x81), // Emerald (Lookdev / Browser)
        (0xF4, 0x3F, 0x5E), // Coral Rose (Animator / FACS)
        (0x3B, 0x82, 0xF6), // Cobalt Blue (Layout)
        (0xA8, 0x55, 0xF7), // Orchid Purple (GeoNodes)
        (0x14, 0xB8, 0xA6), // Teal (SkinWeight)
        (0xEC, 0x48, 0x99), // Magenta Pink (BlendShape)
        (0xEA, 0xB3, 0x08), // Solar Gold (Lighting)
        (0x22, 0xC5, 0x5E), // Neon Mint (SymmetryQA)
        (0xF9, 0x73, 0x16), // Tangerine (Cloth / Sim)
        (0x06, 0xB6, 0xD4), // Sky Aqua (Vision)
        (0x8B, 0x5C, 0xF6), // Indigo Glow (Shader)
        (0xFB, 0x71, 0x85), // Salmon Pink (Lip/Eye)
        (0x38, 0xBD, 0xF8), // Ice Blue (Camera)
    ];
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in agent_id.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    PALETTE[(hash as usize) % PALETTE.len()]
}

impl Default for SwarmCursorEvent {
    fn default() -> Self {
        Self {
            agent_id: "companion".into(),
            name: None,
            avatar: None,
            color: None,
            window_handle: None,
            space: SwarmCursorSpace::WindowNormalized,
            x: 0.5,
            y: 0.08,
            highlight_rect: None,
            zone_rect: None,
            rubber_band_from: None,
            handoff_from: None,
            role: None,
            tool: SwarmCursorTool::Pointer,
            verb: None,
            detail: None,
            progress: None,
            progress_target: None,
            progress_duration_ms: None,
            path: Vec::new(),
            path_duration_ms: None,
            effect: SwarmCursorEffect::None,
            mood: None,
            crown: None,
            latch_anchor: None,
            look_at: None,
            click_ray_target: None,
            hold_progress: None,
            dock_anchor: None,
            safe_zone_patrol: None,
            thought: None,
            portal_from: None,
            radius: None,
            parent_id: None,
            signal: None,
            custom_fx: Vec::new(),
            keys: Vec::new(),
            ttl_ms: None,
            remove: false,
        }
    }
}

impl SwarmCursorEvent {
    /// Validate and normalize fields in-place before passing to any renderer.
    pub fn normalized(mut self) -> Result<Self, String> {
        self.agent_id = sanitize_display_text(&self.agent_id, MAX_AGENT_ID_CHARS);
        if self.agent_id.is_empty() {
            return Err("agent_id must be a non-empty printable identifier".into());
        }
        if !self.remove && (!self.x.is_finite() || !self.y.is_finite()) {
            return Err("cursor x and y must be finite numbers".into());
        }
        if let Some(rect) = self.highlight_rect
            && (!rect.iter().all(|v| v.is_finite()) || rect[2] <= 0.0 || rect[3] <= 0.0)
        {
            self.highlight_rect = None;
        }
        if let Some(rect) = self.zone_rect
            && (!rect.iter().all(|v| v.is_finite()) || rect[2] <= 0.0 || rect[3] <= 0.0)
        {
            self.zone_rect = None;
        }
        if let Some(origin) = self.rubber_band_from
            && !origin.iter().all(|v| v.is_finite())
        {
            self.rubber_band_from = None;
        }
        if let Some(origin) = self.handoff_from
            && !origin.iter().all(|v| v.is_finite())
        {
            self.handoff_from = None;
        }
        if let Some(anchor) = self.latch_anchor
            && !anchor.iter().all(|v| v.is_finite())
        {
            self.latch_anchor = None;
        }
        if let Some(target) = self.look_at
            && !target.iter().all(|v| v.is_finite())
        {
            self.look_at = None;
        }
        if let Some(ray) = self.click_ray_target
            && !ray.iter().all(|v| v.is_finite())
        {
            self.click_ray_target = None;
        }
        self.hold_progress = self
            .hold_progress
            .filter(|value| value.is_finite())
            .map(|value| value.clamp(0.0, 1.0));
        if let Some(dock) = self.dock_anchor
            && !dock.iter().all(|v| v.is_finite())
        {
            self.dock_anchor = None;
        }
        self.thought = self
            .thought
            .as_deref()
            .map(|value| sanitize_display_text(value, MAX_DETAIL_CHARS))
            .filter(|value| !value.is_empty());
        if let Some(portal) = self.portal_from
            && !portal.iter().all(|v| v.is_finite())
        {
            self.portal_from = None;
        }
        self.radius = self
            .radius
            .filter(|value| value.is_finite())
            .map(|value| value.clamp(8.0, 48.0));
        self.parent_id = self
            .parent_id
            .as_deref()
            .map(|value| sanitize_display_text(value, MAX_AGENT_ID_CHARS))
            .filter(|value| !value.is_empty());
        self.signal = self.signal.map(SwarmSignalSlot::normalized);
        self.custom_fx = self
            .custom_fx
            .into_iter()
            .take(MAX_EVENT_CUSTOM_FX)
            .map(SwarmCustomElement::normalized)
            .collect();
        self.role = self
            .role
            .as_deref()
            .map(|value| sanitize_display_text(value, MAX_ROLE_CHARS))
            .filter(|value| !value.is_empty());
        self.name = self
            .name
            .as_deref()
            .map(|value| sanitize_display_text(value, MAX_NAME_CHARS))
            .filter(|value| !value.is_empty());
        self.avatar = self
            .avatar
            .as_deref()
            .map(|value| sanitize_display_text(value, MAX_AVATAR_CHARS))
            .filter(|value| !value.is_empty());
        self.verb = self
            .verb
            .as_deref()
            .map(|value| sanitize_display_text(value, MAX_VERB_CHARS))
            .filter(|value| !value.is_empty());
        self.detail = self
            .detail
            .as_deref()
            .map(|value| sanitize_display_text(value, MAX_DETAIL_CHARS))
            .filter(|value| !value.is_empty());
        self.progress = self
            .progress
            .filter(|value| value.is_finite())
            .map(|value| value.clamp(0.0, 1.0));
        self.progress_target = self
            .progress_target
            .filter(|value| value.is_finite())
            .map(|value| value.clamp(0.0, 1.0));
        self.progress_duration_ms = self
            .progress_duration_ms
            .map(|ms| ms.clamp(50, MAX_ANIM_DURATION_MS));
        self.path = self
            .path
            .into_iter()
            .filter(|pt| pt[0].is_finite() && pt[1].is_finite())
            .take(MAX_PATH_POINTS)
            .collect();
        self.path_duration_ms = self
            .path_duration_ms
            .map(|ms| ms.clamp(50, MAX_ANIM_DURATION_MS));
        self.keys = self
            .keys
            .into_iter()
            .map(|key| sanitize_display_text(&key, MAX_KEY_CHARS))
            .filter(|key| !key.is_empty())
            .take(MAX_KEYS_COUNT)
            .collect();
        self.ttl_ms = self.ttl_ms.map(|ttl| ttl.clamp(250, MAX_CURSOR_TTL_MS));
        Ok(self)
    }

    #[must_use]
    pub fn resolved_rgb(&self) -> (u8, u8, u8) {
        self.color
            .as_deref()
            .and_then(parse_hex_rgb)
            .unwrap_or_else(|| default_agent_rgb(&self.agent_id))
    }

    #[must_use]
    pub fn resolved_name(&self) -> &str {
        self.name.as_deref().unwrap_or(&self.agent_id)
    }
}
