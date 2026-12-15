/**
 * Non-blocking 60fps Shadow DOM Swarm Cursor overlay for the DCC-CUA browser
 * extension. Speaks the exact same `dcc-cua.swarm-cursor.v1` & `dcc-cua.skin.v1`
 * contracts as `dcc-cua-protocol::swarm_cursors` and the native desktop overlay.
 *
 * Default visual identity: **Voxy (SubD Voxel-Puff)** — DCC-MCP's exclusive
 * living Subdivision Default Cube with drifting pixel-voxels, live SubD/modifier
 * signal slots, multi-agent `parent_id` split, and browser-native impressions
 * (DOM click voxel-burst, typing caret, scanline extract, scroll surf, wait orbit).
 */

export type SwarmCursorTool =
  | "pointer"
  | "click"
  | "drag"
  | "brush"
  | "pen"
  | "node_wire"
  | "rig_axis"
  | "type"
  | "inspect";

export type SwarmCursorEffect = "none" | "pulse" | "trail" | "rubber_band" | "key_combo";
export type SwarmCursorSpace = "window_normalized" | "window_px" | "screen_px";
export type SwarmCursorLod = "auto" | "full" | "compact" | "hive";
export type SwarmDockMode = "off" | "frame" | "hud" | "feed" | "island";
export type SwarmCursorStyle = "voxy" | "dango" | "hexie" | "nody" | "goop" | "classic" | "minimal";
export type SwarmBodyShape =
  | "voxy_subd"
  | "fold_dango"
  | "minimal_reticle"
  | "hexie_protocol"
  | "nody_bezier"
  | "orb_bot"
  | "diamond_prism"
  | "custom_sprite"
  | "sprite_atlas"
  | "goop_cat"
  | "classic_pointer";
export type SwarmAtlasFormat = "codex_v1" | "codex_v2" | "custom_grid";
export type SwarmEyeStyle = "voxel_square" | "pill" | "visor";
export type SwarmParticleKind = "voxels" | "vertex_node" | "bezier_handles" | "none";
export type SwarmIdleAnimation =
  | "orbital_hover"
  | "figure8_float"
  | "bouncy_hop"
  | "gentle_bob"
  | "still";
export type SwarmCelebrateAnimation =
  | "confetti_hop"
  | "ring_burst"
  | "halo_spin"
  | "sparkle_rise"
  | "none";
export type SwarmBurstKind = "voxels" | "rings" | "sparks" | "stars" | "none";
export type SwarmDoneBadge = "check_orb" | "star_orb" | "halo_ring" | "none";
export type SwarmAuraStyle = "adaptive" | "ring" | "corners" | "none";
export type SwarmGoopMood = "idle" | "look" | "work" | "happy" | "shy" | "blink" | "warn";
export type SwarmSignalDomain = "dcc" | "browser" | "desktop" | "generic";
export type SwarmCursorImpression =
  | "idle"
  | "pointer"
  | "select"
  | "grab"
  | "drag"
  | "hold"
  | "patrol"
  | "web"
  | "switch_window"
  | "think"
  | "sleep"
  | "click"
  | "type"
  | "wait"
  | "scroll"
  | "extract"
  | "smooth"
  | "sculpt"
  | "extrude"
  | "bevel"
  | "mirror"
  | "array"
  | "boolean"
  | "rig"
  | "uv"
  | "shader"
  | "keyframe"
  | "light"
  | "render"
  | "sim"
  | "liquify"
  | "explode"
  | "permission"
  | "glitch"
  | "done"
  | "warn";

export interface SwarmSignalSlot {
  domain?: SwarmSignalDomain;
  impression?: SwarmCursorImpression;
  subd_level?: number;
  modifier?: string;
  intensity?: number;
  symmetry?: boolean;
  wireframe?: boolean;
  badge?: string;
}

export interface SwarmImpressionOverride {
  color?: string;
  badge?: string;
  radius_scale?: number;
}

export interface SwarmSkinMotion {
  idle_animation?: SwarmIdleAnimation;
  celebrate_animation?: SwarmCelebrateAnimation;
  hover_amp?: number;
  hop_height?: number;
  gaze_strength?: number;
  gaze_ticks?: boolean;
  eye_catchlight?: boolean;
  focused_brows?: boolean;
  blink_interval_secs?: number;
  spring_omega?: number;
  pulse_pop_scale?: number;
}

export interface SwarmSkinEffects {
  click_burst?: SwarmBurstKind;
  celebrate_colors?: string[];
  celebrate_count?: number;
  done_badge?: SwarmDoneBadge;
  aura_style?: SwarmAuraStyle;
  show_label_pill?: boolean;
  pill_bg?: string;
  pill_text?: string;
  impression_overrides?: Record<string, SwarmImpressionOverride>;
}

export type SwarmEnterStyle =
  | "ballistic_bounce"
  | "portal_warp"
  | "pop_in"
  | "liquify_rise"
  | "none";
export type SwarmExitStyle =
  | "supernova_pop"
  | "shrink_fade"
  | "explode_out"
  | "melt_away"
  | "none";
export type SwarmElementShape =
  | "ring"
  | "star"
  | "orbiter"
  | "spark_burst"
  | "halo"
  | "scanline"
  | "badge_dot"
  | "diamond";
export type SwarmElementMotion = "static" | "pulse" | "orbit" | "rise" | "sweep" | "flash";
export type SwarmElementLayer = "foreground" | "background";

export interface SwarmDynamicsConfig {
  enter_style?: SwarmEnterStyle;
  exit_style?: SwarmExitStyle;
  squash_intensity?: number;
  squash_stiffness?: number;
  squash_damping?: number;
  recoil_intensity?: number;
  vfx_scale?: number;
  braking_wobble?: boolean;
}

export interface SwarmCustomElement {
  shape?: SwarmElementShape;
  motion?: SwarmElementMotion;
  layer?: SwarmElementLayer;
  color?: string;
  radius_ratio?: number;
  speed?: number;
  count?: number;
  opacity?: number;
  offset?: [number, number];
}

export interface SwarmFxLayerSpec {
  when_impressions?: SwarmCursorImpression[];
  when_moods?: SwarmGoopMood[];
  element?: SwarmCustomElement;
}

export interface SwarmSkinSprites {
  idle?: string;
  work?: string;
  look?: string;
  happy?: string;
  warn?: string;
  flip_with_gaze?: boolean;
  accent_ring?: boolean;
  scale?: number;
}

export interface SwarmAtlasRow {
  row: number;
  frames: number;
}

export interface SwarmSpriteAtlas {
  format?: SwarmAtlasFormat;
  image: string;
  cols?: number;
  rows?: number;
  fps?: number;
  scale?: number;
  accent_ring?: boolean;
  states?: Record<string, SwarmAtlasRow>;
}

export interface SwarmSkinSpec {
  schema: "dcc-cua.skin.v1";
  id: string;
  name: string;
  author?: string;
  version?: string;
  body_shape: SwarmBodyShape;
  palette: {
    primary: string;
    secondary: string;
    accent?: string;
    navy?: string;
    eye: string;
    pupil?: string;
    blush?: string;
    tab?: string;
    success?: string;
    warn?: string;
    swarm_palette?: string[];
    role_colors?: Record<string, string>;
  };
  geometry?: {
    subd_idle?: number;
    subd_work?: number;
    bevel_depth?: number;
    eye_style?: SwarmEyeStyle;
    zero_halo?: boolean;
  };
  particles?: {
    kind?: SwarmParticleKind;
    count?: number;
    orbit_speed?: number;
  };
  motion?: SwarmSkinMotion;
  effects?: SwarmSkinEffects;
  dynamics?: SwarmDynamicsConfig;
  fx_layers?: SwarmFxLayerSpec[];
  sprites?: SwarmSkinSprites;
  sprite_atlas?: SwarmSpriteAtlas;
}

export interface SwarmOverlaySettings {
  cursor_style?: SwarmCursorStyle;
  skin_name?: string;
  skin?: SwarmSkinSpec;
  lod?: SwarmCursorLod;
  dock?: SwarmDockMode;
  hud_title?: string;
  metrics_text?: string;
  cursor_scale?: number;
  font_scale?: number;
  adaptive_resolution?: boolean;
  reference_height?: number;
  show_frame_border?: boolean;
  island_mode?: "auto" | "always" | "off";
  performance_tier?: SwarmPerformanceTier;
  max_fps?: number;
  container?: HTMLElement | null;
  useLightDom?: boolean;
}

export type SwarmPerformanceTier = "auto" | "full" | "balanced" | "lite" | "reduced";
export type ResolvedPerformanceTier = "full" | "balanced" | "lite" | "reduced";

export interface SpringStepResult {
  pos: number;
  vel: number;
  settled: boolean;
}

export interface AdaptiveTierState {
  configured: SwarmPerformanceTier;
  resolved: ResolvedPerformanceTier;
  targetFps: number;
  emaMs: number;
  prefersReducedMotion: boolean;
}

const VALID_PERF_TIERS = new Set<SwarmPerformanceTier>(["auto", "full", "balanced", "lite", "reduced"]);
const TIER_BASE_FPS: Record<ResolvedPerformanceTier, number> = {
  full: 60,
  balanced: 45,
  lite: 30,
  reduced: 15,
};

export function normalizePerformanceTier(raw: unknown): SwarmPerformanceTier {
  return typeof raw === "string" && VALID_PERF_TIERS.has(raw as SwarmPerformanceTier)
    ? (raw as SwarmPerformanceTier)
    : "auto";
}

export function resolveEffectiveFpsCap(tier: ResolvedPerformanceTier, maxFps?: number): number {
  const base = TIER_BASE_FPS[tier];
  if (typeof maxFps === "number" && Number.isFinite(maxFps)) {
    const clamped = Math.max(10, Math.min(120, Math.round(maxFps)));
    return Math.min(base, clamped);
  }
  return base;
}

/**
 * Time-true critically damped spring step. Uses real elapsed `dtSec` up to 0.5s
 * (instead of clamping to 0.05s) so cursors stay synchronized at 5–20fps under
 * remote desktop / heavy loads without slow-motion lag.
 */
export function stepCriticallyDampedSpring(
  pos: number,
  target: number,
  vel: number,
  omega: number,
  dtSec: number,
): SpringStepResult {
  const dt = Math.min(Math.max(dtSec, 0.001), 0.5);
  if (dt >= 0.25) {
    return { pos: target, vel: 0, settled: true };
  }
  const d = pos - target;
  const exp = Math.exp(-omega * dt);
  const nextPos = target + (d + (vel + omega * d) * dt) * exp;
  const nextVel = (vel - omega * (vel + omega * d) * dt) * exp;
  if (Math.abs(nextPos - target) < 0.35 && Math.abs(nextVel) < 1.5) {
    return { pos: target, vel: 0, settled: true };
  }
  return { pos: nextPos, vel: nextVel, settled: false };
}

export function createFrameTierController(initial?: {
  configured?: SwarmPerformanceTier;
  prefersReducedMotion?: boolean;
  maxFps?: number;
}) {
  let configured: SwarmPerformanceTier = normalizePerformanceTier(initial?.configured ?? "auto");
  let prefersReducedMotion = Boolean(initial?.prefersReducedMotion);
  let maxFps: number | undefined =
    typeof initial?.maxFps === "number" && Number.isFinite(initial.maxFps)
      ? Math.max(10, Math.min(120, Math.round(initial.maxFps)))
      : undefined;
  let resolved: ResolvedPerformanceTier =
    configured !== "auto" ? configured : prefersReducedMotion ? "reduced" : "full";
  let lastAutoResolved: ResolvedPerformanceTier = "full";
  let emaMs = 16.67;
  let overBudgetMs = 0;
  let underBudgetMs = 0;

  const syncFixedTier = () => {
    if (configured !== "auto") {
      resolved = configured;
      overBudgetMs = 0;
      underBudgetMs = 0;
    } else if (prefersReducedMotion) {
      if (resolved !== "reduced") {
        lastAutoResolved = resolved;
      }
      resolved = "reduced";
      overBudgetMs = 0;
      underBudgetMs = 0;
    } else if (resolved === "reduced" && lastAutoResolved !== "reduced") {
      resolved = lastAutoResolved;
      overBudgetMs = 0;
      underBudgetMs = 0;
    }
  };

  return {
    configure(next: {
      configured?: SwarmPerformanceTier;
      prefersReducedMotion?: boolean;
      maxFps?: number | null;
    }): AdaptiveTierState {
      if (next.configured !== undefined) {
        configured = normalizePerformanceTier(next.configured);
      }
      if (next.prefersReducedMotion !== undefined) {
        prefersReducedMotion = Boolean(next.prefersReducedMotion);
      }
      if (next.maxFps === null) {
        maxFps = undefined;
      } else if (typeof next.maxFps === "number" && Number.isFinite(next.maxFps)) {
        maxFps = Math.max(10, Math.min(120, Math.round(next.maxFps)));
      }
      syncFixedTier();
      return this.getState();
    },

    recordFrame(frameMs: number): { changed: boolean; state: AdaptiveTierState } {
      const prev = resolved;
      if (configured !== "auto" || prefersReducedMotion) {
        syncFixedTier();
        return { changed: resolved !== prev, state: this.getState() };
      }
      const sample = Math.min(Math.max(frameMs, 1), 250);
      const alpha = 2 / 13;
      emaMs += alpha * (sample - emaMs);
      const credit = Math.min(sample, 100);

      const downgradeThreshold = resolved === "full" ? 26 : resolved === "balanced" ? 42 : resolved === "lite" ? 72 : Infinity;
      const upgradeThreshold = resolved === "reduced" ? 22 : resolved === "lite" ? 19 : resolved === "balanced" ? 17.5 : -1;

      if (emaMs > downgradeThreshold) {
        overBudgetMs += credit;
        underBudgetMs = 0;
        if (overBudgetMs >= 360) {
          resolved = resolved === "full" ? "balanced" : resolved === "balanced" ? "lite" : "reduced";
          lastAutoResolved = resolved;
          overBudgetMs = 0;
        }
      } else if (emaMs < upgradeThreshold) {
        underBudgetMs += credit;
        overBudgetMs = 0;
        if (underBudgetMs >= 3000) {
          resolved = resolved === "reduced" ? "lite" : resolved === "lite" ? "balanced" : "full";
          lastAutoResolved = resolved;
          underBudgetMs = 0;
        }
      } else {
        overBudgetMs = Math.max(0, overBudgetMs - credit * 0.5);
        underBudgetMs = Math.max(0, underBudgetMs - credit * 0.5);
      }

      return { changed: resolved !== prev, state: this.getState() };
    },

    getState(): AdaptiveTierState {
      return {
        configured,
        resolved,
        targetFps: resolveEffectiveFpsCap(resolved, maxFps),
        emaMs,
        prefersReducedMotion,
      };
    },
  };
}

export type SwarmIslandTone = "idle" | "active" | "done" | "paused" | "warn";

export interface SwarmIslandState {
  paired?: boolean;
  origin?: string;
  paused?: boolean;
  statusText?: string;
  progress?: number | null;
  tone?: SwarmIslandTone;
  expanded?: boolean;
}

export interface SwarmOverlayCallbacks {
  onPauseToggle?: (nextPaused: boolean) => void;
  onUnpairRequest?: () => void;
  onOpenPanel?: () => void;
}

export interface SwarmCursorEvent {
  agent_id: string;
  parent_id?: string;
  name?: string;
  role?: string;
  avatar?: string;
  color?: string;
  space?: SwarmCursorSpace;
  x: number;
  y: number;
  highlight_rect?: [number, number, number, number];
  zone_rect?: [number, number, number, number];
  rubber_band_from?: [number, number];
  handoff_from?: [number, number];
  tool?: SwarmCursorTool;
  verb?: string;
  detail?: string;
  progress?: number;
  progress_target?: number;
  progress_duration_ms?: number;
  path?: Array<[number, number]>;
  path_duration_ms?: number;
  effect?: SwarmCursorEffect;
  mood?: SwarmGoopMood;
  look_at?: [number, number];
  click_ray_target?: [number, number];
  hold_progress?: number;
  safe_zone_patrol?: boolean;
  thought?: string;
  portal_from?: [number, number];
  radius?: number;
  signal?: SwarmSignalSlot;
  custom_fx?: SwarmCustomElement[];
  ttl_ms?: number;
  remove?: boolean;
}

export const VOXY_DEFAULT_SKIN: SwarmSkinSpec = {
  schema: "dcc-cua.skin.v1",
  id: "dcc-mcp.voxy",
  name: "Voxy (SubD Default Cube)",
  author: "DCC-MCP",
  version: "1.0.0",
  body_shape: "voxy_subd",
  palette: {
    primary: "#16B9E6",
    secondary: "#0A74DA",
    accent: "#149C9C",
    navy: "#0B1F45",
    eye: "#E9F6FB",
    pupil: "#0B1F45",
    blush: "#5EEAD4",
    tab: "#3A3D42",
    success: "#34D399",
    warn: "#F59E0B",
    swarm_palette: [
      "#16B9E6", "#0A74DA", "#149C9C", "#38BDF8",
      "#10B981", "#6366F1", "#F43F5E", "#F59E0B",
    ],
    role_colors: {
      sculpt: "#16B9E6",
      smooth: "#38BDF8",
      modifier: "#0A74DA",
      rig: "#149C9C",
      light: "#F59E0B",
      uv: "#8B5CF6",
      browser: "#16B9E6",
      cua: "#F43F5E",
    },
  },
  geometry: {
    subd_idle: 0.64,
    subd_work: 0.34,
    bevel_depth: 0.16,
    eye_style: "voxel_square",
    zero_halo: true,
  },
  particles: { kind: "voxels", count: 2, orbit_speed: 3.4 },
};

/**
 * Desktop-unified Fold Dango (Milk Seed) visual identity from
 * `dcc-buddy/assets/design/voxy-family.v1.json`: warm milk silhouette, dark
 * ink contour, cyan temple fold with tilted amber tack, detached white paws,
 * 4-corner studio viewfinder, and restrained top-center Dynamic Island.
 */
export const FOLD_DANGO_SKIN: SwarmSkinSpec = {
  schema: "dcc-cua.skin.v1",
  id: "dcc-mcp.fold-dango",
  name: "Fold Dango (折角团)",
  author: "DCC-MCP",
  version: "1.0.0",
  body_shape: "fold_dango",
  palette: {
    primary: "#62C6D2",
    secondary: "#465785",
    accent: "#E9AD55",
    navy: "#392735",
    eye: "#392735",
    pupil: "#392735",
    blush: "#EFAEAA",
    tab: "#62C6D2",
    success: "#10B981",
    warn: "#F59E0B",
    swarm_palette: ["#62C6D2", "#16B9E6", "#3B82F6", "#8B5CF6", "#10B981", "#F59E0B"],
    role_colors: {
      browser: "#62C6D2",
      cua: "#16B9E6",
      done: "#10B981",
      warn: "#F59E0B",
    },
  },
  geometry: {
    subd_idle: 0.72,
    subd_work: 0.56,
    bevel_depth: 0.08,
    eye_style: "pill",
    zero_halo: true,
  },
  particles: { kind: "none", count: 0, orbit_speed: 0 },
  motion: {
    idle_animation: "gentle_bob",
    celebrate_animation: "ring_burst",
    hover_amp: 0.75,
    hop_height: 0.8,
    gaze_strength: 1.0,
    eye_catchlight: true,
    focused_brows: false,
    spring_omega: 26,
  },
  effects: {
    click_burst: "rings",
    done_badge: "check_orb",
    aura_style: "none",
    show_label_pill: false,
    pill_bg: "#1C1F26",
    pill_text: "#FFF6E5",
  },
  dynamics: {
    enter_style: "pop_in",
    exit_style: "shrink_fade",
    squash_intensity: 0.65,
    recoil_intensity: 0.6,
    vfx_scale: 0.85,
  },
};

export const MINIMAL_RETICLE_SKIN: SwarmSkinSpec = {
  ...FOLD_DANGO_SKIN,
  id: "dcc-mcp.minimal-reticle",
  name: "Studio Viewfinder Minimal",
  body_shape: "minimal_reticle",
};

export function resolvePresetSkin(name: string): SwarmSkinSpec | null {
  switch (name.trim().toLowerCase()) {
    case "dango":
    case "fold":
    case "fold_dango":
    case "fold-dango":
    case "dcc-mcp.fold-dango":
      return FOLD_DANGO_SKIN;
    case "minimal":
    case "minimal_reticle":
    case "dcc-mcp.minimal-reticle":
      return MINIMAL_RETICLE_SKIN;
    case "voxy":
    case "dcc-mcp.voxy":
    case "default":
    case "b":
      return VOXY_DEFAULT_SKIN;
    case "mint":
    case "voxy-studio-mint":
    case "dcc-mcp.voxy.studio-mint":
      return {
        ...VOXY_DEFAULT_SKIN,
        id: "dcc-mcp.voxy.studio-mint",
        name: "Voxy Studio Mint",
        palette: {
          ...VOXY_DEFAULT_SKIN.palette,
          primary: "#10B981",
          secondary: "#047857",
          accent: "#34D399",
          navy: "#064E3B",
          eye: "#ECFDF5",
          pupil: "#064E3B",
          blush: "#6EE7B7",
          swarm_palette: ["#10B981", "#34D399", "#14B8A6", "#059669", "#38BDF8"],
        },
        particles: { kind: "voxels", count: 3, orbit_speed: 3.8 },
      };
    case "ember":
    case "voxy-ember-forge":
    case "dcc-mcp.voxy.ember-forge":
      return {
        ...VOXY_DEFAULT_SKIN,
        id: "dcc-mcp.voxy.ember-forge",
        name: "Voxy Ember Forge",
        palette: {
          ...VOXY_DEFAULT_SKIN.palette,
          primary: "#F97316",
          secondary: "#C2410C",
          accent: "#FACC15",
          navy: "#2A1208",
          eye: "#FFF7ED",
          pupil: "#2A1208",
          blush: "#FB7185",
          swarm_palette: ["#F97316", "#FB923C", "#F59E0B", "#EA580C", "#F43F5E"],
        },
        particles: { kind: "voxels", count: 4, orbit_speed: 4.8 },
        dynamics: {
          enter_style: "ballistic_bounce",
          exit_style: "explode_out",
          squash_intensity: 1.25,
          recoil_intensity: 1.3,
        },
        fx_layers: [
          {
            when_moods: ["work"],
            element: {
              shape: "spark_burst",
              motion: "rise",
              layer: "foreground",
              color: "#FACC15",
              radius_ratio: 1.44,
              speed: 2.1,
              count: 2,
              opacity: 0.72,
            },
          },
        ],
      };
    case "violet":
    case "voxy-hyper-violet":
    case "dcc-mcp.voxy.hyper-violet":
      return {
        ...VOXY_DEFAULT_SKIN,
        id: "dcc-mcp.voxy.hyper-violet",
        name: "Voxy Hyper Violet",
        palette: {
          ...VOXY_DEFAULT_SKIN.palette,
          primary: "#8B5CF6",
          secondary: "#5B21B6",
          accent: "#22D3EE",
          navy: "#1E103C",
          eye: "#F5F3FF",
          pupil: "#1E103C",
          blush: "#F472B6",
        },
        geometry: { ...VOXY_DEFAULT_SKIN.geometry, eye_style: "visor" },
        particles: { kind: "voxels", count: 3, orbit_speed: 4.4 },
      };
    case "blueprint":
    case "voxy-blueprint-wire":
    case "dcc-mcp.voxy.blueprint-wire":
      return {
        ...VOXY_DEFAULT_SKIN,
        id: "dcc-mcp.voxy.blueprint-wire",
        name: "Voxy Blueprint CAD",
        palette: {
          ...VOXY_DEFAULT_SKIN.palette,
          primary: "#38BDF8",
          secondary: "#0369A1",
          accent: "#E0F2FE",
          navy: "#082F49",
          eye: "#F0F9FF",
          pupil: "#082F49",
        },
        geometry: { ...VOXY_DEFAULT_SKIN.geometry, subd_idle: 0.30, subd_work: 0.16 },
        particles: { kind: "voxels", count: 3, orbit_speed: 3.6 },
        dynamics: {
          enter_style: "pop_in",
          exit_style: "shrink_fade",
          squash_intensity: 0.45,
          recoil_intensity: 0.5,
          braking_wobble: false,
        },
      };
    case "hexie":
    case "dcc-mcp.hexie":
    case "a":
      return {
        ...VOXY_DEFAULT_SKIN,
        id: "dcc-mcp.hexie",
        name: "Hexie (Protocol Hex-Sprite)",
        body_shape: "hexie_protocol",
        palette: { ...VOXY_DEFAULT_SKIN.palette, primary: "#0A74DA", secondary: "#16B9E6" },
        geometry: { ...VOXY_DEFAULT_SKIN.geometry, eye_style: "pill" },
        particles: { kind: "vertex_node", count: 1, orbit_speed: 3.8 },
      };
    case "nody":
    case "dcc-mcp.nody":
    case "c":
      return {
        ...VOXY_DEFAULT_SKIN,
        id: "dcc-mcp.nody",
        name: "Nody (Bezier Node-Drop)",
        body_shape: "nody_bezier",
        palette: { ...VOXY_DEFAULT_SKIN.palette, primary: "#0A74DA", secondary: "#0B1F45" },
        geometry: { ...VOXY_DEFAULT_SKIN.geometry, eye_style: "visor" },
        particles: { kind: "bezier_handles", count: 2, orbit_speed: 3.2 },
      };
    case "orb":
    case "orb-companion":
    case "dcc-mcp.orb":
      return {
        ...VOXY_DEFAULT_SKIN,
        id: "dcc-mcp.orb",
        name: "Orb Companion (Luminous Core)",
        body_shape: "orb_bot",
        palette: {
          ...VOXY_DEFAULT_SKIN.palette,
          primary: "#38BDF8",
          secondary: "#6366F1",
          accent: "#A5F3FC",
          navy: "#0F172A",
          eye: "#F0F9FF",
          pupil: "#0F172A",
          swarm_palette: ["#38BDF8", "#0EA5E9", "#6366F1", "#22D3EE", "#818CF8"],
        },
        geometry: { ...VOXY_DEFAULT_SKIN.geometry, eye_style: "visor" },
        particles: { kind: "vertex_node", count: 2, orbit_speed: 4.0 },
        motion: { idle_animation: "figure8_float", celebrate_animation: "ring_burst", hover_amp: 1.2 },
        effects: { click_burst: "rings", done_badge: "halo_ring" },
        dynamics: {
          enter_style: "portal_warp",
          exit_style: "supernova_pop",
        },
      };
    case "prism":
    case "diamond-prism":
    case "dcc-mcp.prism":
      return {
        ...VOXY_DEFAULT_SKIN,
        id: "dcc-mcp.prism",
        name: "Prism (Faceted FX Crystal)",
        body_shape: "diamond_prism",
        palette: {
          ...VOXY_DEFAULT_SKIN.palette,
          primary: "#A855F7",
          secondary: "#6D28D9",
          accent: "#38BDF8",
          navy: "#1E103C",
          eye: "#FAF5FF",
          pupil: "#1E103C",
          swarm_palette: ["#A855F7", "#8B5CF6", "#38BDF8", "#C084FC", "#EC4899"],
        },
        geometry: { ...VOXY_DEFAULT_SKIN.geometry, eye_style: "voxel_square" },
        particles: { kind: "voxels", count: 3, orbit_speed: 3.6 },
        motion: { idle_animation: "gentle_bob", celebrate_animation: "sparkle_rise" },
        effects: { click_burst: "stars", done_badge: "star_orb" },
        fx_layers: [
          {
            element: {
              shape: "diamond",
              motion: "orbit",
              layer: "foreground",
              color: "#38BDF8",
              radius_ratio: 1.56,
              speed: 1.4,
              count: 2,
              opacity: 0.72,
            },
          },
        ],
      };
    default:
      return null;
  }
}

const MAX_SPRITE_DATA_BYTES = 262_144;
const MAX_ATLAS_DATA_BYTES = 4_194_304;
const MAX_SKIN_FX_LAYERS = 8;
const MAX_EVENT_CUSTOM_FX = 6;
const MAX_ELEMENT_INSTANCES = 16;
const SAFE_SPRITE_DATA_URI_RE = /^data:image\/(?:png|webp);base64,[A-Za-z0-9+/]+=*$/;
const SAFE_HEX_COLOR_RE = /^#[0-9a-fA-F]{6}$/;

const VALID_ENTER_STYLES = new Set<SwarmEnterStyle>([
  "ballistic_bounce",
  "portal_warp",
  "pop_in",
  "liquify_rise",
  "none",
]);
const VALID_EXIT_STYLES = new Set<SwarmExitStyle>([
  "supernova_pop",
  "shrink_fade",
  "explode_out",
  "melt_away",
  "none",
]);
const VALID_ELEMENT_SHAPES = new Set<SwarmElementShape>([
  "ring",
  "star",
  "orbiter",
  "spark_burst",
  "halo",
  "scanline",
  "badge_dot",
  "diamond",
]);
const VALID_ELEMENT_MOTIONS = new Set<SwarmElementMotion>([
  "static",
  "pulse",
  "orbit",
  "rise",
  "sweep",
  "flash",
]);
const VALID_ELEMENT_LAYERS = new Set<SwarmElementLayer>(["foreground", "background"]);

function clampFinite(value: unknown, min: number, max: number, fallback: number): number {
  return typeof value === "number" && Number.isFinite(value)
    ? Math.max(min, Math.min(max, value))
    : fallback;
}

function safeHexColor(value: unknown, fallback: string): string {
  return typeof value === "string" && SAFE_HEX_COLOR_RE.test(value.trim()) ? value.trim() : fallback;
}

export function normalizeDynamicsConfig(raw?: SwarmDynamicsConfig): Required<SwarmDynamicsConfig> {
  return {
    enter_style:
      raw?.enter_style && VALID_ENTER_STYLES.has(raw.enter_style)
        ? raw.enter_style
        : "ballistic_bounce",
    exit_style:
      raw?.exit_style && VALID_EXIT_STYLES.has(raw.exit_style)
        ? raw.exit_style
        : "supernova_pop",
    squash_intensity: clampFinite(raw?.squash_intensity, 0.0, 2.0, 1.0),
    squash_stiffness: clampFinite(raw?.squash_stiffness, 60.0, 420.0, 210.0),
    squash_damping: clampFinite(raw?.squash_damping, 6.0, 36.0, 13.5),
    recoil_intensity: clampFinite(raw?.recoil_intensity, 0.0, 2.0, 1.0),
    vfx_scale: clampFinite(raw?.vfx_scale, 0.0, 2.0, 1.0),
    braking_wobble: typeof raw?.braking_wobble === "boolean" ? raw.braking_wobble : true,
  };
}

export function normalizeCustomElement(raw?: SwarmCustomElement): Required<Omit<SwarmCustomElement, "color">> & { color?: string } {
  const color =
    typeof raw?.color === "string" && SAFE_HEX_COLOR_RE.test(raw.color.trim())
      ? raw.color.trim()
      : undefined;
  const rawOffset = Array.isArray(raw?.offset) ? raw.offset : [0, 0];
  return {
    shape: raw?.shape && VALID_ELEMENT_SHAPES.has(raw.shape) ? raw.shape : "ring",
    motion: raw?.motion && VALID_ELEMENT_MOTIONS.has(raw.motion) ? raw.motion : "pulse",
    layer: raw?.layer && VALID_ELEMENT_LAYERS.has(raw.layer) ? raw.layer : "foreground",
    ...(color ? { color } : {}),
    radius_ratio: clampFinite(raw?.radius_ratio, 0.15, 3.2, 1.35),
    speed: clampFinite(raw?.speed, 0.1, 8.0, 1.8),
    count: Math.round(clampFinite(raw?.count, 1, MAX_ELEMENT_INSTANCES, 4)),
    opacity: clampFinite(raw?.opacity, 0.05, 1.0, 0.85),
    offset: [
      clampFinite(rawOffset[0], -4.0, 4.0, 0.0),
      clampFinite(rawOffset[1], -4.0, 4.0, 0.0),
    ],
  };
}

function normalizeFxLayerSpec(raw: SwarmFxLayerSpec): SwarmFxLayerSpec {
  return {
    when_impressions: Array.isArray(raw.when_impressions)
      ? raw.when_impressions.filter((v): v is SwarmCursorImpression => typeof v === "string").slice(0, 8)
      : [],
    when_moods: Array.isArray(raw.when_moods)
      ? raw.when_moods.filter((v): v is SwarmGoopMood => typeof v === "string").slice(0, 4)
      : [],
    element: normalizeCustomElement(raw.element),
  };
}

function fxLayerMatches(
  spec: SwarmFxLayerSpec,
  impression: SwarmCursorImpression | undefined,
  mood: SwarmGoopMood,
): boolean {
  const impOk =
    !spec.when_impressions?.length ||
    (impression !== undefined && spec.when_impressions.includes(impression));
  const moodOk = !spec.when_moods?.length || spec.when_moods.includes(mood);
  return impOk && moodOk;
}

function normalizeSkinSpec(raw: Partial<SwarmSkinSpec>): SwarmSkinSpec {
  const base = VOXY_DEFAULT_SKIN;
  const rawPal: Partial<SwarmSkinSpec["palette"]> = raw.palette ?? {};
  const rawEff = raw.effects;
  return {
    ...base,
    ...raw,
    schema: "dcc-cua.skin.v1",
    id: typeof raw.id === "string" && raw.id.trim() ? raw.id.trim().slice(0, 64) : base.id,
    name: typeof raw.name === "string" && raw.name.trim() ? raw.name.trim().slice(0, 64) : base.name,
    palette: {
      primary: safeHexColor(rawPal.primary, base.palette.primary),
      secondary: safeHexColor(rawPal.secondary, base.palette.secondary),
      accent: safeHexColor(rawPal.accent, base.palette.accent ?? "#149C9C"),
      navy: safeHexColor(rawPal.navy, base.palette.navy ?? "#0B1F45"),
      eye: safeHexColor(rawPal.eye, base.palette.eye),
      pupil: safeHexColor(rawPal.pupil, base.palette.pupil ?? "#0B1F45"),
      blush: safeHexColor(rawPal.blush, base.palette.blush ?? "#FF7CA8"),
      tab: rawPal.tab ? safeHexColor(rawPal.tab, base.palette.tab ?? "#16B9E6") : base.palette.tab,
      success: safeHexColor(rawPal.success, base.palette.success ?? "#10B981"),
      warn: safeHexColor(rawPal.warn, base.palette.warn ?? "#F59E0B"),
      swarm_palette: Array.isArray(rawPal.swarm_palette)
        ? rawPal.swarm_palette.filter((c): c is string => typeof c === "string" && SAFE_HEX_COLOR_RE.test(c.trim()))
        : base.palette.swarm_palette,
      role_colors: rawPal.role_colors
        ? Object.fromEntries(
            Object.entries(rawPal.role_colors).filter(
              ([, v]) => typeof v === "string" && SAFE_HEX_COLOR_RE.test(v.trim()),
            ),
          )
        : base.palette.role_colors,
    },
    geometry: { ...base.geometry, ...(raw.geometry ?? {}) },
    particles: { ...base.particles, ...(raw.particles ?? {}) },
    motion: { ...(base.motion ?? {}), ...(raw.motion ?? {}) },
    effects: rawEff
      ? {
          ...(base.effects ?? {}),
          ...rawEff,
          pill_bg: rawEff.pill_bg ? safeHexColor(rawEff.pill_bg, "#0B162A") : undefined,
          pill_text: rawEff.pill_text ? safeHexColor(rawEff.pill_text, "#E9F6FB") : undefined,
          celebrate_colors: Array.isArray(rawEff.celebrate_colors)
            ? rawEff.celebrate_colors.filter((c): c is string => typeof c === "string" && SAFE_HEX_COLOR_RE.test(c.trim()))
            : undefined,
        }
      : base.effects,
    dynamics: normalizeDynamicsConfig(raw.dynamics),
    fx_layers: Array.isArray(raw.fx_layers)
      ? raw.fx_layers.slice(0, MAX_SKIN_FX_LAYERS).map(normalizeFxLayerSpec)
      : base.fx_layers,
  };
}

export function isSafeSpriteDataUri(src: string | undefined, maxBytes = MAX_SPRITE_DATA_BYTES): src is string {
  if (typeof src !== "string" || src.length > maxBytes) return false;
  return SAFE_SPRITE_DATA_URI_RE.test(src.trim());
}

const CODEX_DEFAULT_ROWS: Record<string, [number, number]> = {
  idle: [0, 6],
  move_right: [1, 8],
  move_left: [2, 8],
  wave: [3, 4],
  happy: [4, 5],
  warn: [5, 8],
  wait: [6, 6],
  work: [7, 6],
  review: [8, 6],
  look_a: [9, 8],
  look_b: [10, 8],
};

function atlasRowForState(atlas: SwarmSpriteAtlas, state: string): [number, number] {
  const cols = Math.max(1, Math.min(32, atlas.cols ?? 8));
  const rows = Math.max(1, Math.min(32, atlas.rows ?? (atlas.format === "codex_v2" ? 11 : 9)));
  const custom = atlas.states?.[state];
  if (custom) {
    return [Math.min(rows - 1, Math.max(0, custom.row)), Math.max(1, Math.min(cols, custom.frames))];
  }
  const [dr, df] = CODEX_DEFAULT_ROWS[state] ?? [0, 6];
  return [Math.min(rows - 1, dr), Math.max(1, Math.min(cols, df))];
}

function spriteForMood(skin: SwarmSkinSpec, mood: SwarmGoopMood): string | null {
  const sp = skin.sprites;
  if (!sp) return null;
  const pick =
    mood === "work"
      ? sp.work
      : mood === "look"
        ? sp.look
        : mood === "happy"
          ? sp.happy
          : mood === "warn"
            ? sp.warn
            : sp.idle;
  for (const candidate of [pick, sp.idle, sp.work, sp.look, sp.happy, sp.warn]) {
    if (isSafeSpriteDataUri(candidate)) return candidate.trim();
  }
  return null;
}

function resolveImpressionOverride(
  skin: SwarmSkinSpec,
  signal: SwarmSignalSlot | null,
): SwarmImpressionOverride | null {
  const map = skin.effects?.impression_overrides;
  if (!map || !signal) return null;
  const modKey = signal.modifier?.trim().toLowerCase();
  if (modKey && map[modKey]) return map[modKey];
  const impKey = signal.impression?.trim().toLowerCase();
  if (impKey && map[impKey]) return map[impKey];
  return null;
}

const SPRING_OMEGA = 24;
const ENTER_DURATION_MS = 380;
const EXIT_DURATION_MS = 360;
const AUTO_WAIT_IDLE_MS = 1800;

export type SwarmCursorLifecycle = "entering" | "active" | "waiting" | "completing" | "exiting";

interface CursorState {
  id: string;
  name: string;
  color: string;
  tool: SwarmCursorTool;
  mood: SwarmGoopMood;
  lifecycle: SwarmCursorLifecycle;
  enterStartedAt: number;
  exitStartedAt: number | null;
  celebrateStartedAt: number | null;
  signal: SwarmSignalSlot | null;
  customFx: Array<ReturnType<typeof normalizeCustomElement>>;
  subdRx: number;
  radius: number;
  targetRadius: number;
  lookAt: [number, number] | null;
  lookDx: number;
  lookDy: number;
  x: number;
  y: number;
  vx: number;
  vy: number;
  tx: number;
  ty: number;
  rawSpace?: SwarmCursorSpace;
  rawX?: number;
  rawY?: number;
  rawLookAt?: [number, number] | null;
  gazeSpace?: SwarmCursorSpace;
  rawHighlightRect?: [number, number, number, number] | null;
  rawRubberBandFrom?: [number, number] | null;
  progress: number | null;
  displayProgress: number;
  verb: string;
  detail: string;
  lastEventAt: number;
  detailAt: number;
  ttlMs: number;
  root: HTMLDivElement;
  wrapEl: HTMLDivElement;
  spriteImg: HTMLImageElement | null;
  atlasEl: HTMLDivElement | null;
  bodyRect: SVGRectElement | null;
  sideRect: SVGRectElement | null;
  eyesGroup: SVGGElement | null;
  pupilsGroup: SVGGElement | null;
  focusLidsGroup: SVGGElement | null;
  happyEyesGroup: SVGGElement | null;
  warnEyesGroup: SVGGElement | null;
  sleepEyesGroup: SVGGElement | null;
  antennaOrb: SVGCircleElement | null;
  doneBadgeEl: HTMLDivElement;
  auraEl: HTMLDivElement;
  fxBgSvg: SVGSVGElement;
  fxFgSvg: SVGSVGElement;
  pawLeftEl: SVGCircleElement | null;
  pawRightEl: SVGCircleElement | null;
  tapAt: number;
  waitDotsEl: HTMLDivElement;
  pillEl: HTMLDivElement;
  pillText: HTMLSpanElement;
  progressBar: HTMLDivElement;
  progressFill: HTMLDivElement;
  detailEl: HTMLDivElement;
  highlightEl: HTMLDivElement;
  lineEl: SVGLineElement;
  fxBgKey: string;
  fxBgNodes: SVGElement[];
  fxFgKey: string;
  fxFgNodes: SVGElement[];
  lastRootTransform: string;
  lastRootOpacity: string;
  lastWrapTransform: string;
  lastSubdRx: string;
  lastEyeTransform: string;
  lastPupilTransform: string;
  lastPawRx: string;
  lastPawRy: string;
  lastPawLx: string;
  lastPawLy: string;
  lastPillText: string;
  lastProgressDisplay: string;
  lastProgressTransform: string;
  lastDetailDisplay: string;
  lastDetailText: string;
  lastDetailOpacity: string;
  lastLineX2: string;
  lastLineY2: string;
  lastAtlasBgPos: string;
  lastAtlasTransform: string;
  lastSpriteTransform: string;
  lastWaitDotsActive: string;
}

function colorForAgent(
  agentId: string,
  skin: SwarmSkinSpec,
  explicit?: string,
  role?: string,
): string {
  if (explicit && /^#[0-9a-fA-F]{6}$/.test(explicit.trim())) return explicit.trim();
  const roleKey = role?.trim().toLowerCase();
  if (roleKey && skin.palette.role_colors?.[roleKey]) {
    return skin.palette.role_colors[roleKey];
  }
  const palette = skin.palette.swarm_palette?.length
    ? skin.palette.swarm_palette
    : [skin.palette.primary, skin.palette.secondary];
  let hash = 2166136261;
  for (let i = 0; i < agentId.length; i += 1) {
    hash ^= agentId.charCodeAt(i);
    hash = Math.imul(hash, 16777619);
  }
  return palette[Math.abs(hash) % palette.length] ?? skin.palette.primary;
}

interface StageBounds {
  width: number;
  height: number;
  left: number;
  top: number;
}

function resolveCoords(
  space: SwarmCursorSpace | undefined,
  x: number,
  y: number,
  bounds?: Partial<StageBounds>,
): [number, number] {
  if (space === "window_px") {
    const ox = typeof bounds?.left === "number" && Number.isFinite(bounds.left) ? bounds.left : 0;
    const oy = typeof bounds?.top === "number" && Number.isFinite(bounds.top) ? bounds.top : 0;
    return [x - ox, y - oy];
  }
  if (space === "screen_px") {
    return [x, y];
  }
  const w =
    bounds && typeof bounds.width === "number" && bounds.width > 0
      ? bounds.width
      : typeof window !== "undefined" && window.innerWidth > 0
        ? window.innerWidth
        : 1280;
  const h =
    bounds && typeof bounds.height === "number" && bounds.height > 0
      ? bounds.height
      : typeof window !== "undefined" && window.innerHeight > 0
        ? window.innerHeight
        : 720;
  return [x * w, y * h];
}

function targetSubdRx(signal: SwarmSignalSlot | null, mood: SwarmGoopMood): number {
  if (signal?.subd_level !== undefined) {
    const lvl = Math.max(0, Math.min(3, Math.round(signal.subd_level)));
    return [3, 6.5, 9.5, 13][lvl] ?? 6.5;
  }
  switch (signal?.impression) {
    case "smooth":
      return 13;
    case "click":
    case "type":
    case "bevel":
    case "extrude":
    case "boolean":
      return 5.5;
    case "done":
      return 11.5;
    default:
      return mood === "work" ? 6.5 : 10.5;
  }
}

function formatSignalBadge(signal: SwarmSignalSlot | null, skin?: SwarmSkinSpec): string {
  if (!signal) return "";
  if (signal.badge) return signal.badge.slice(0, 20);
  const ovBadge = skin ? resolveImpressionOverride(skin, signal)?.badge : undefined;
  if (ovBadge) return ovBadge.slice(0, 20);
  if (signal.modifier) {
    return signal.subd_level !== undefined
      ? `${signal.modifier} L${signal.subd_level}`
      : signal.modifier;
  }
  if (signal.subd_level !== undefined) return `SubD ${signal.subd_level}`;
  if (signal.impression && signal.impression !== "idle" && signal.impression !== "pointer") {
    return signal.impression;
  }
  return "";
}

export interface BrowserSwarmOverlayOptions {
  /**
   * Optional parent element for container-scoped viewport overlays (instead of full-window fixed).
   * Scoped containers (elements other than `documentElement` / `body`) should establish a CSS
   * containing block (for example `position: relative` or `absolute`). `window_px` viewport
   * coordinates are translated relative to the container's `getBoundingClientRect()` origin.
   */
  container?: HTMLElement | null;
  /**
   * Mount directly in a scoped light-DOM host (`.dcc-swarm-light-host`) backed by an external
   * bundled stylesheet instead of injecting a dynamic `<style>` element inside Shadow DOM.
   * Consumers enabling this mode must provide stylesheet rules positioning `.stage`, `.svg-layer`,
   * `.cursor`, `.highlight`, `.hud`, `.frame-border`, and `.island` under `.dcc-swarm-light-host`.
   * Required for Tauri/Electron release builds where SHA-256 CSP hashes block inline `<style>` tags.
   */
  useLightDom?: boolean;
}

export class BrowserSwarmOverlay {
  private mountContainer: HTMLElement | null = null;
  private useLightDom = false;
  private resizeObserver: ResizeObserver | null = null;
  private windowResizeHandler: (() => void) | null = null;
  private visibilityChangeHandler: (() => void) | null = null;
  private reducedMotionMql: MediaQueryList | null = null;
  private reducedMotionHandler: ((ev: MediaQueryListEvent) => void) | null = null;
  private host: HTMLDivElement | null = null;
  private shadow: ShadowRoot | null = null;
  private stage: HTMLDivElement | null = null;
  private svgLayer: SVGSVGElement | null = null;
  private frameBorder: HTMLDivElement | null = null;
  private hudBadge: HTMLDivElement | null = null;
  private islandEl: HTMLDivElement | null = null;
  private islandDotEl: HTMLSpanElement | null = null;
  private islandTextEl: HTMLSpanElement | null = null;
  private islandProgWrap: HTMLDivElement | null = null;
  private islandProgFill: HTMLDivElement | null = null;
  private islandPauseBtn: HTMLButtonElement | null = null;
  private islandState: Required<SwarmIslandState> = {
    paired: false,
    origin: "",
    paused: false,
    statusText: "",
    progress: null,
    tone: "idle",
    expanded: false,
  };
  private callbacks: SwarmOverlayCallbacks = {};
  private islandMode: "auto" | "always" | "off" = "auto";
  private showFrameBorder = false;
  private humanYieldActive = false;
  private cursors = new Map<string, CursorState>();
  private cursorStyle: SwarmCursorStyle = "voxy";
  private skin: SwarmSkinSpec = VOXY_DEFAULT_SKIN;
  private lodMode: SwarmCursorLod = "auto";
  private dockMode: SwarmDockMode = "frame";
  private hudTitle = "DCC-CUA VOXY SWARM";
  private metricsText = "";
  private userCursorScale = 1.0;
  private userFontScale = 1.0;
  private adaptiveResolution = true;
  private referenceHeight = 1080;
  private activeBorderColor: string | null = null;
  private rafId: number | null = null;
  private wakeTimer: ReturnType<typeof setTimeout> | null = null;
  private lastTick = 0;
  private lastRafAt = 0;
  private lastRenderAt = 0;
  private needsImmediatePaint = true;
  private activeBurstCount = 0;
  private burstTimers = new Set<ReturnType<typeof setTimeout>>();
  private transientTimers = new Set<ReturnType<typeof setTimeout>>();
  private lastFontScaleStr = "";
  private lastSkinPrimary = "";
  private lastSkinSecondary = "";
  private lastIslandText = "";
  private lastIslandProgActive = "";
  private lastIslandProgTransform = "";
  private lastIslandPausedAttr = "";
  private lifecycleHooksBound = false;
  private tierController = createFrameTierController({
    prefersReducedMotion:
      typeof window !== "undefined" && typeof window.matchMedia === "function"
        ? window.matchMedia("(prefers-reduced-motion: reduce)").matches
        : false,
  });

  constructor(options?: BrowserSwarmOverlayOptions) {
    this.mountContainer = options?.container ?? null;
    this.useLightDom = Boolean(options?.useLightDom);
  }

  private isScopedContainer(): boolean {
    if (!this.mountContainer) return false;
    if (typeof document === "undefined") return true;
    return this.mountContainer !== document.documentElement && this.mountContainer !== document.body;
  }

  private getStageBounds(): StageBounds {
    if (this.mountContainer) {
      const rect =
        typeof this.mountContainer.getBoundingClientRect === "function"
          ? this.mountContainer.getBoundingClientRect()
          : null;
      const w = this.mountContainer.clientWidth || rect?.width || 0;
      const h = this.mountContainer.clientHeight || rect?.height || 0;
      const scoped = this.isScopedContainer();
      const clientLeft = typeof this.mountContainer.clientLeft === "number" ? this.mountContainer.clientLeft : 0;
      const clientTop = typeof this.mountContainer.clientTop === "number" ? this.mountContainer.clientTop : 0;
      const left = scoped && rect && Number.isFinite(rect.left) ? rect.left + clientLeft : 0;
      const top = scoped && rect && Number.isFinite(rect.top) ? rect.top + clientTop : 0;
      if (w > 0 && h > 0) return { width: w, height: h, left, top };
    }
    if (typeof window !== "undefined" && window.innerWidth > 0 && window.innerHeight > 0) {
      return { width: window.innerWidth, height: window.innerHeight, left: 0, top: 0 };
    }
    return { width: 1280, height: 720, left: 0, top: 0 };
  }

  private handleStageResized(): void {
    const bounds = this.getStageBounds();
    this.syncThemeVars();
    for (const c of this.cursors.values()) {
      if (typeof c.rawX === "number" && typeof c.rawY === "number") {
        const [tx, ty] = resolveCoords(c.rawSpace, c.rawX, c.rawY, bounds);
        c.tx = tx;
        c.ty = ty;
        c.x = tx;
        c.y = ty;
        const tilt = Math.max(-14, Math.min(14, c.vx * 0.015));
        const nextRootT = `translate3d(${c.x.toFixed(1)}px, ${c.y.toFixed(1)}px, 0) rotate(${tilt.toFixed(1)}deg)`;
        if (c.lastRootTransform !== nextRootT) {
          c.lastRootTransform = nextRootT;
          c.root.style.transform = nextRootT;
        }
      }
      if (c.rawLookAt) {
        c.lookAt = resolveCoords(c.gazeSpace, c.rawLookAt[0], c.rawLookAt[1], bounds);
      }
      if (c.rawHighlightRect && c.highlightEl.style.display !== "none") {
        const [rx, ry, rw, rh] = c.rawHighlightRect;
        const [hx, hy] = resolveCoords(c.rawSpace, rx, ry, bounds);
        const [hw, hh] =
          c.rawSpace === "window_px" || c.rawSpace === "screen_px"
            ? [rw, rh]
            : [rw * bounds.width, rh * bounds.height];
        const pad = 4;
        c.highlightEl.style.transform = `translate3d(${(hx - pad).toFixed(1)}px, ${(hy - pad).toFixed(1)}px, 0)`;
        c.highlightEl.style.width = `${Math.max(12, hw + pad * 2)}px`;
        c.highlightEl.style.height = `${Math.max(12, hh + pad * 2)}px`;
      }
      if (c.rawRubberBandFrom && c.lineEl.style.display !== "none") {
        const [ax, ay] = resolveCoords(c.rawSpace, c.rawRubberBandFrom[0], c.rawRubberBandFrom[1], bounds);
        c.lineEl.setAttribute("x1", String(ax));
        c.lineEl.setAttribute("y1", String(ay));
        const sx = c.x.toFixed(1);
        const sy = c.y.toFixed(1);
        c.lastLineX2 = sx;
        c.lastLineY2 = sy;
        c.lineEl.setAttribute("x2", sx);
        c.lineEl.setAttribute("y2", sy);
      }
    }
    if (this.cursors.size > 0) {
      this.needsImmediatePaint = true;
      this.ensureLoop();
    }
  }

  private clearTransientTimers(): void {
    for (const timer of this.burstTimers) {
      clearTimeout(timer);
    }
    this.burstTimers.clear();
    for (const timer of this.transientTimers) {
      clearTimeout(timer);
    }
    this.transientTimers.clear();
    this.activeBurstCount = 0;
  }

  public destroy(): void {
    this.stopLoopTimers();
    this.clearTransientTimers();
    if (this.resizeObserver) {
      this.resizeObserver.disconnect();
      this.resizeObserver = null;
    }
    if (
      this.windowResizeHandler &&
      typeof window !== "undefined" &&
      typeof window.removeEventListener === "function"
    ) {
      window.removeEventListener("resize", this.windowResizeHandler);
      this.windowResizeHandler = null;
    }
    if (
      this.visibilityChangeHandler &&
      typeof document !== "undefined" &&
      typeof document.removeEventListener === "function"
    ) {
      document.removeEventListener("visibilitychange", this.visibilityChangeHandler);
      this.visibilityChangeHandler = null;
    }
    if (
      this.reducedMotionMql &&
      this.reducedMotionHandler &&
      typeof this.reducedMotionMql.removeEventListener === "function"
    ) {
      this.reducedMotionMql.removeEventListener("change", this.reducedMotionHandler);
      this.reducedMotionMql = null;
      this.reducedMotionHandler = null;
    }
    this.lifecycleHooksBound = false;
    this.clear();
    if (typeof this.host?.remove === "function") {
      this.host.remove();
    }
    this.host = null;
    this.shadow = null;
    this.stage = null;
    this.svgLayer = null;
    this.frameBorder = null;
    this.hudBadge = null;
    this.islandEl = null;
    this.islandDotEl = null;
    this.islandTextEl = null;
    this.islandProgWrap = null;
    this.islandProgFill = null;
    this.islandPauseBtn = null;
  }

  public getPerformanceState(): AdaptiveTierState {
    return this.tierController.getState();
  }

  public getActiveSkin(): SwarmSkinSpec {
    return this.skin;
  }

  public getCursorStyle(): SwarmCursorStyle {
    return this.cursorStyle;
  }

  public setCallbacks(callbacks: SwarmOverlayCallbacks): void {
    this.callbacks = { ...callbacks };
  }

  public setIslandState(patch: SwarmIslandState): void {
    this.islandState = {
      ...this.islandState,
      ...patch,
    };
    if (this.islandState.paired && this.dockMode === "island" && this.islandMode !== "off") {
      this.ensureMounted();
    }
    this.updateIsland();
    this.updateHud();
  }

  public setHumanYield(active: boolean): void {
    if (this.humanYieldActive === active) return;
    this.humanYieldActive = active;
    if (this.stage) {
      this.stage.dataset.humanYield = active ? "true" : "false";
    }
  }

  public setShowFrameBorder(show: boolean): void {
    this.showFrameBorder = show;
    this.updateHud();
  }

  public computeAdaptiveScales(): { cursorScale: number; fontScale: number } {
    const refH = Math.max(480, Math.min(2160, this.referenceHeight));
    let resC = 1.0;
    let resF = 1.0;
    const { width, height } = this.getStageBounds();
    if (this.adaptiveResolution && height > 0 && width > 0) {
      const minDim = Math.min(width, height);
      const effH = Math.min(height, width * 0.72);
      const ratio = Math.max(0.18, Math.min(2.2, effH / refH));
      // Multi-resolution & multi-DPI ergonomics:
      // - Compact multi-screen tiles (4/8/16/24-up): shrink smoothly down to 0.36x so the mascot never blocks small feeds
      // - 1080p / 2K / 4K high-DPI panes: normalize with gentle DPR damping and cap cleanly at 1.12x
      const dpr =
        typeof window !== "undefined" && typeof window.devicePixelRatio === "number" && window.devicePixelRatio > 0
          ? window.devicePixelRatio
          : 1;
      const dprDamp = dpr >= 1.5 ? 1 / Math.pow(Math.min(dpr, 2.5), 0.16) : 1.0;
      const tinyTileCap = minDim < 320 ? Math.max(0.36, minDim / 360) : 1.12;
      resC = Math.max(0.36, Math.min(tinyTileCap, Math.pow(ratio, 0.42) * dprDamp));
      resF = Math.max(0.68, Math.min(1.12, Math.pow(ratio, 0.34) * dprDamp));
    }
    const maxCursorScale = this.mountContainer ? 1.35 : 2.5;
    const maxFontScale = this.mountContainer ? 1.25 : 2.2;
    return {
      cursorScale: Math.max(0.34, Math.min(maxCursorScale, resC * this.userCursorScale)),
      fontScale: Math.max(0.66, Math.min(maxFontScale, resF * this.userFontScale)),
    };
  }

  public configure(settings: SwarmOverlaySettings): void {
    const prevSkin = this.skin;
    const prevCursorStyle = this.cursorStyle;
    const nextContainer =
      settings.container === undefined
        ? this.mountContainer
        : settings.container && typeof settings.container.appendChild === "function"
          ? settings.container
          : null;
    const nextUseLightDom =
      typeof settings.useLightDom === "boolean" ? settings.useLightDom : this.useLightDom;
    const mountChanged =
      nextContainer !== this.mountContainer || nextUseLightDom !== this.useLightDom;

    if (mountChanged) {
      const wasMounted = Boolean(this.host);
      this.mountContainer = nextContainer;
      this.useLightDom = nextUseLightDom;
      if (wasMounted) {
        this.destroy();
      }
    }

    if (settings.cursor_style) {
      this.cursorStyle = settings.cursor_style;
      if (!settings.skin && !settings.skin_name) {
        const preset = resolvePresetSkin(settings.cursor_style);
        if (preset) this.skin = preset;
      }
    }
    if (settings.skin_name) {
      const preset = resolvePresetSkin(settings.skin_name);
      if (preset) {
        this.skin = preset;
        if (!settings.cursor_style) {
          this.cursorStyle =
            preset.body_shape === "fold_dango"
              ? "dango"
              : preset.body_shape === "minimal_reticle"
                ? "minimal"
                : preset.body_shape === "classic_pointer"
                  ? "classic"
                  : preset.body_shape === "hexie_protocol"
                    ? "hexie"
                    : preset.body_shape === "nody_bezier"
                      ? "nody"
                      : preset.body_shape === "goop_cat"
                        ? "goop"
                        : "voxy";
        }
      }
    }
    if (settings.skin && settings.skin.schema === "dcc-cua.skin.v1") {
      this.skin = normalizeSkinSpec(settings.skin);
      if (!settings.cursor_style) {
        this.cursorStyle =
          settings.skin.body_shape === "fold_dango"
            ? "dango"
            : settings.skin.body_shape === "minimal_reticle"
              ? "minimal"
              : settings.skin.body_shape === "classic_pointer"
                ? "classic"
                : settings.skin.body_shape === "hexie_protocol"
                  ? "hexie"
                  : settings.skin.body_shape === "nody_bezier"
                    ? "nody"
                    : settings.skin.body_shape === "goop_cat"
                      ? "goop"
                      : "voxy";
      }
    }
    if (settings.lod) this.lodMode = settings.lod;
    if (settings.dock) this.dockMode = settings.dock;
    if (settings.island_mode) this.islandMode = settings.island_mode;
    if (typeof settings.show_frame_border === "boolean") {
      this.showFrameBorder = settings.show_frame_border;
    }
    if (settings.hud_title) this.hudTitle = settings.hud_title.slice(0, 96);
    if (settings.metrics_text !== undefined) this.metricsText = settings.metrics_text.slice(0, 96);
    if (typeof settings.cursor_scale === "number" && Number.isFinite(settings.cursor_scale)) {
      this.userCursorScale = Math.max(0.5, Math.min(2.5, settings.cursor_scale));
    }
    if (typeof settings.font_scale === "number" && Number.isFinite(settings.font_scale)) {
      this.userFontScale = Math.max(0.6, Math.min(2.2, settings.font_scale));
    }
    if (typeof settings.adaptive_resolution === "boolean") {
      this.adaptiveResolution = settings.adaptive_resolution;
    }
    if (typeof settings.reference_height === "number" && Number.isFinite(settings.reference_height)) {
      this.referenceHeight = Math.max(480, Math.min(2160, Math.round(settings.reference_height)));
    }
    if (settings.performance_tier !== undefined || settings.max_fps !== undefined) {
      this.tierController.configure({
        ...(settings.performance_tier !== undefined ? { configured: settings.performance_tier } : {}),
        ...(settings.max_fps !== undefined ? { maxFps: settings.max_fps } : {}),
      });
    }
    const skinChanged =
      prevCursorStyle !== this.cursorStyle ||
      (prevSkin !== this.skin &&
        (prevSkin.id !== this.skin.id ||
          prevSkin.body_shape !== this.skin.body_shape ||
          JSON.stringify(normalizeSkinSpec(prevSkin)) !== JSON.stringify(normalizeSkinSpec(this.skin))));

    if (mountChanged && this.islandState.paired && this.dockMode === "island" && this.islandMode !== "off") {
      this.ensureMounted();
    }
    this.syncPerfTierAttr();
    if (this.host) {
      this.host.setAttribute("data-dcc-cua-skin", this.skin.id);
    }
    if (skinChanged) {
      this.activeBorderColor = null;
      if (this.cursors.size > 0) {
        for (const id of [...this.cursors.keys()]) {
          this.removeCursor(id);
        }
      }
    }
    this.updateIsland();
    this.updateHud();
    if (this.cursors.size > 0) {
      this.needsImmediatePaint = true;
      this.ensureLoop();
    }
  }

  private syncPerfTierAttr(): void {
    const resolved = this.tierController.getState().resolved;
    if (this.stage && this.stage.dataset.perfTier !== resolved) {
      this.stage.dataset.perfTier = resolved;
    }
    if (this.host && this.host.dataset.perfTier !== resolved) {
      this.host.dataset.perfTier = resolved;
    }
  }

  private ensureMounted(): boolean {
    const hostStillMounted = this.mountContainer
      ? this.host?.parentNode === this.mountContainer
      : Boolean(this.host?.isConnected);
    if (
      hostStillMounted &&
      (this.useLightDom || this.shadow) &&
      this.stage &&
      this.svgLayer &&
      this.hudBadge
    ) {
      return true;
    }
    if (
      typeof document === "undefined" ||
      typeof document.createElement !== "function" ||
      (!this.mountContainer && !document.documentElement && !document.body)
    ) {
      return false;
    }
    const host = document.createElement("div");
    if (!this.useLightDom && typeof host.attachShadow !== "function") {
      return false;
    }
    if (this.host) {
      this.clearTransientTimers();
      for (const id of [...this.cursors.keys()]) {
        this.removeCursor(id);
      }
      if (typeof this.host.remove === "function") {
        this.host.remove();
      }
    }
    const scoped = this.isScopedContainer();
    const posMode = scoped ? "absolute" : "fixed";
    const svgW = scoped ? "100%" : "100vw";
    const svgH = scoped ? "100%" : "100vh";
    const islandMaxW = scoped ? "min(420px,calc(100% - 32px))" : "min(420px,calc(100vw - 32px))";
    host.id = scoped ? "dcc-cua-viewport-swarm-overlay" : "dcc-cua-swarm-overlay";
    if (this.useLightDom) {
      host.className = "dcc-swarm-light-host";
    }
    host.setAttribute("data-dcc-cua-overlay", "true");
    host.setAttribute("data-dcc-cua-skin", this.skin.id);
    host.style.cssText = scoped
      ? "position:absolute;inset:0;pointer-events:none;z-index:20;overflow:hidden;"
      : "position:fixed;inset:0;pointer-events:none;z-index:2147483647;overflow:hidden;";
    const svgLayer = document.createElementNS("http://www.w3.org/2000/svg", "svg");
    svgLayer.setAttribute("class", "svg-layer");
    svgLayer.setAttribute("width", "100%");
    svgLayer.setAttribute("height", "100%");
    const stage = document.createElement("div");
    stage.className = "stage";
    if (this.humanYieldActive) {
      stage.dataset.humanYield = "true";
    }
    const frameBorder = document.createElement("div");
    frameBorder.className = "frame-border";
    const hud = document.createElement("div");
    hud.className = "hud";
    hud.innerHTML = `<span class="hud-dot"></span><span class="hud-text"></span>`;
    const island = document.createElement("div");
    island.className = "island";
    island.setAttribute("role", "status");
    island.setAttribute("aria-live", "polite");
    island.innerHTML = `
      <span class="island-avatar" aria-hidden="true">
        <svg viewBox="0 0 32 32" width="22" height="22" fill="none">
          <g transform="translate(16,16.5) scale(11.5)">
            <path d="M -0.90 -0.07 C -0.85 -0.61 -0.50 -0.92 -0.04 -0.94 C 0.48 -0.98 0.82 -0.62 0.90 -0.12 C 1.02 0.06 1.06 0.32 0.94 0.54 C 0.75 0.85 0.39 0.96 -0.02 0.95 C -0.45 0.97 -0.84 0.84 -0.97 0.55 C -1.09 0.33 -1.03 0.06 -0.90 -0.07 Z" fill="#FFF6E5" stroke="#392735" stroke-width="0.11"/>
            <ellipse cx="-0.29" cy="0.12" rx="0.12" ry="0.16" fill="#392735"/>
            <ellipse cx="0.29" cy="0.12" rx="0.12" ry="0.16" fill="#392735"/>
            <circle cx="-0.25" cy="0.06" r="0.04" fill="#FFFFFF"/>
            <circle cx="0.33" cy="0.06" r="0.04" fill="#FFFFFF"/>
            <g transform="translate(0.56,-0.67)">
              <path d="M -0.22 0.025 L 0.08 -0.25 Q 0.12 -0.28 0.15 -0.24 L 0.25 -0.115 Q 0.27 -0.085 0.23 -0.055 L -0.065 0.195 Z" fill="#62C6D2" stroke="#392735" stroke-width="0.07"/>
              <rect x="-0.11" y="-0.03" width="0.13" height="0.13" transform="rotate(-39 -0.05 0.03)" fill="#E9AD55" stroke="#392735" stroke-width="0.04"/>
            </g>
          </g>
        </svg>
        <span class="island-dot"></span>
      </span>
      <div class="island-body">
        <span class="island-text"></span>
        <div class="island-prog"><div class="island-prog-fill"></div></div>
      </div>
      <div class="island-actions">
        <button type="button" class="island-btn island-pause" title="暂停 / 接管 (Pause)" aria-label="Pause or resume automation">
          <svg viewBox="0 0 16 16" width="12" height="12" fill="currentColor"><rect x="3.5" y="3" width="3" height="10" rx="1"/><rect x="9.5" y="3" width="3" height="10" rx="1"/></svg>
        </button>
        <button type="button" class="island-btn island-panel" title="控制面板与站点授权 (Settings)" aria-label="Open DCC-CUA control panel">
          <svg viewBox="0 0 16 16" width="12" height="12" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"><circle cx="8" cy="8" r="2.2"/><path d="M8 2.2v1.6M8 12.2v1.6M2.2 8h1.6M12.2 8h1.6M3.9 3.9l1.1 1.1M11 11l1.1 1.1M12.1 3.9L11 5M5 11l-1.1 1.1"/></svg>
        </button>
        <button type="button" class="island-btn island-stop danger" title="断开配对 (Disconnect)" aria-label="Disconnect tab pairing">
          <svg viewBox="0 0 16 16" width="12" height="12" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><path d="M4.2 4.2l7.6 7.6M11.8 4.2l-7.6 7.6"/></svg>
        </button>
      </div>
    `;
    const pauseBtn = island.querySelector<HTMLButtonElement>(".island-pause");
    const panelBtn = island.querySelector<HTMLButtonElement>(".island-panel");
    const stopBtn = island.querySelector<HTMLButtonElement>(".island-stop");
    pauseBtn?.addEventListener("click", (ev) => {
      if (!ev.isTrusted) return;
      ev.stopPropagation();
      const nextPaused = !this.islandState.paused;
      this.islandState.paused = nextPaused;
      this.islandState.tone = nextPaused ? "paused" : "active";
      this.updateIsland();
      this.callbacks.onPauseToggle?.(nextPaused);
    });
    panelBtn?.addEventListener("click", (ev) => {
      if (!ev.isTrusted) return;
      ev.stopPropagation();
      this.callbacks.onOpenPanel?.();
    });
    stopBtn?.addEventListener("click", (ev) => {
      if (!ev.isTrusted) return;
      ev.stopPropagation();
      this.callbacks.onUnpairRequest?.();
    });
    stage.append(frameBorder, hud, island);

    if (this.useLightDom) {
      host.append(svgLayer, stage);
      this.shadow = null;
    } else {
      const shadow = host.attachShadow({ mode: "open" });
      const style = document.createElement("style");
      style.textContent = `
      .stage{position:${posMode};inset:0;pointer-events:none;font-family:-apple-system,BlinkMacSystemFont,"Segoe UI",sans-serif;}
      .svg-layer{position:${posMode};inset:0;width:${svgW};height:${svgH};pointer-events:none;}
      .frame-border{position:${posMode};inset:0;pointer-events:none;opacity:0;transition:opacity 320ms cubic-bezier(.2,.8,.3,1);border:2px solid color-mix(in srgb,var(--skin-primary,#16B9E6) 72%,transparent);box-shadow:inset 0 0 28px color-mix(in srgb,var(--skin-primary,#16B9E6) 36%,transparent);}
      .frame-border[data-visible="true"]{opacity:1;animation:frameBreathe 2.4s ease-in-out infinite;}
      @keyframes frameBreathe{0%,100%{opacity:.58}50%{opacity:.95}}
      .wait-dots{position:absolute;top:-10px;left:50%;transform:translateX(-50%);pointer-events:none;display:none;}
      .wait-dots[data-active="true"]{display:flex;gap:4px;}
      .wait-dots span{width:4px;height:4px;border-radius:999px;background:var(--c);animation:holdPulse .9s ease-in-out infinite alternate;}
      .wait-dots span:nth-child(2){animation-delay:.25s;}
      .wait-dots span:nth-child(3){animation-delay:.5s;}
      .hud{position:${posMode};top:14px;right:18px;display:none;align-items:center;gap:8px;padding:calc(5px * var(--font-scale,1)) calc(13px * var(--font-scale,1));border-radius:999px;background:rgba(28,31,38,0.92);backdrop-filter:blur(12px);border:1px solid color-mix(in srgb,var(--skin-primary,#62C6D2) 48%,rgba(255,246,229,0.14));box-shadow:0 6px 20px rgba(8,10,16,0.40);color:#FFF6E5;font-size:calc(11.5px * var(--font-scale,1));font-weight:600;letter-spacing:.02em;}
      .hud-dot{width:7px;height:7px;border-radius:999px;background:var(--skin-primary,#62C6D2);box-shadow:0 0 6px var(--skin-primary,#62C6D2);}
      .island{position:${posMode};top:12px;left:50%;transform:translateX(-50%) translateY(-8px) scale(.96);opacity:0;pointer-events:none;display:flex;align-items:center;gap:8px;height:38px;min-width:168px;max-width:${islandMaxW};padding:0 8px 0 10px;border-radius:999px;background:rgba(28,31,38,0.92);backdrop-filter:blur(14px) saturate(135%);-webkit-backdrop-filter:blur(14px) saturate(135%);border:1px solid rgba(255,246,229,0.14);box-shadow:0 8px 24px rgba(10,12,18,0.38),0 1px 0 rgba(255,246,229,0.06) inset;color:#FFF6E5;font-size:12px;font-weight:500;letter-spacing:.01em;transition:transform 260ms cubic-bezier(.22,1,.36,1),opacity 220ms ease,border-color 220ms ease,box-shadow 220ms ease;user-select:none;}
      .island[data-visible="true"]{opacity:1;transform:translateX(-50%) translateY(0) scale(1);pointer-events:auto;}
      .island[data-tone="active"]{border-color:rgba(98,198,210,0.45);}
      .island[data-tone="done"]{border-color:rgba(16,185,129,0.52);}
      .island[data-tone="paused"]{border-color:rgba(245,158,11,0.58);box-shadow:0 8px 24px rgba(245,158,11,0.18),0 1px 0 rgba(255,246,229,0.08) inset;}
      .island[data-tone="warn"]{border-color:rgba(239,68,68,0.62);}
      .island-avatar{width:22px;height:22px;flex-shrink:0;display:flex;align-items:center;justify-content:center;position:relative;}
      .island-dot{position:absolute;right:-1px;bottom:-1px;width:7px;height:7px;border-radius:999px;background:#62C6D2;border:1.5px solid #1C1F26;transition:background 180ms ease;}
      .island[data-tone="done"] .island-dot{background:#10B981;}
      .island[data-tone="paused"] .island-dot{background:#F59E0B;}
      .island[data-tone="warn"] .island-dot{background:#EF4444;}
      .island-body{display:flex;flex-direction:column;justify-content:center;gap:3px;min-width:0;flex:1;}
      .island-text{white-space:nowrap;overflow:hidden;text-overflow:ellipsis;max-width:240px;line-height:1.15;color:#FFF6E5;}
      .island-prog{display:none;height:3px;width:100%;min-width:110px;border-radius:999px;background:rgba(255,246,229,0.14);overflow:hidden;}
      .island-prog[data-active="true"]{display:block;}
      .island-prog-fill{height:100%;width:100%;border-radius:999px;background:linear-gradient(90deg,#62C6D2,#16B9E6);transform-origin:left center;transform:scaleX(0);will-change:transform;transition:transform 140ms ease-out;}
      .island-actions{display:flex;align-items:center;gap:3px;flex-shrink:0;margin-left:2px;padding-left:6px;border-left:1px solid rgba(255,246,229,0.12);}
      .island-btn{width:24px;height:24px;border:none;border-radius:999px;background:transparent;color:rgba(255,246,229,0.82);display:inline-flex;align-items:center;justify-content:center;cursor:pointer;padding:0;transition:background 140ms ease,color 140ms ease,transform 100ms ease;}
      .island-btn:hover{background:rgba(255,246,229,0.13);color:#FFF6E5;}
      .island-btn:active{transform:scale(0.92);}
      .island-btn[data-active="true"]{background:rgba(245,158,11,0.22);color:#FBBF24;}
      .island-btn.danger:hover{background:rgba(239,68,68,0.24);color:#FCA5A5;}
      .stage[data-human-yield="true"] .cursor{opacity:0.52 !important;transition:opacity 120ms ease;}
      .stage[data-human-yield="true"] .dango-paws{opacity:0.2;transform:scale(0.75);}
      .dango-svg{width:58px;height:58px;flex-shrink:0;overflow:visible;filter:drop-shadow(0 4px 8px rgba(24,18,28,0.28));}
      .dango-paws{transition:transform 140ms cubic-bezier(.22,1,.36,1),opacity 140ms ease;}
      .highlight{position:${posMode};left:0;top:0;border-radius:8px;pointer-events:none;display:none;will-change:transform;transition:transform 80ms ease-out,opacity 120ms ease-out;}
      .vf-corner{position:absolute;width:14px;height:14px;pointer-events:none;box-sizing:border-box;}
      .vf-tl{top:-3px;left:-3px;border-top:2.5px solid var(--vf-c,#62C6D2);border-left:2.5px solid var(--vf-c,#62C6D2);border-top-left-radius:4px;filter:drop-shadow(0 0 1.2px #392735);}
      .vf-tr{top:-3px;right:-3px;border-top:2.5px solid var(--vf-c,#62C6D2);border-right:2.5px solid var(--vf-c,#62C6D2);border-top-right-radius:4px;filter:drop-shadow(0 0 1.2px #392735);}
      .vf-bl{bottom:-3px;left:-3px;border-bottom:2.5px solid var(--vf-c,#62C6D2);border-left:2.5px solid var(--vf-c,#62C6D2);border-bottom-left-radius:4px;filter:drop-shadow(0 0 1.2px #392735);}
      .vf-br{bottom:-3px;right:-3px;border-bottom:2.5px solid var(--vf-c,#62C6D2);border-right:2.5px solid var(--vf-c,#62C6D2);border-bottom-right-radius:4px;filter:drop-shadow(0 0 1.2px #392735);}
      .vf-pip{position:absolute;top:-5px;left:-5px;width:4.5px;height:4.5px;border-radius:1.5px;background:#FFF6E5;border:1.2px solid #392735;}
      .cursor{position:${posMode};left:0;top:0;will-change:transform,opacity;pointer-events:none;}
      .voxy-wrap{position:relative;width:54px;height:54px;transform:translate(-50%,-50%);display:flex;align-items:center;justify-content:center;}
      .custom-fx-layer{position:absolute;left:50%;top:50%;width:180px;height:180px;transform:translate(-50%,-50%);overflow:visible;pointer-events:none;}
      .voxy-svg{width:54px;height:54px;flex-shrink:0;overflow:visible;filter:drop-shadow(0 5px 7px rgba(4,8,18,0.48));}
      .custom-sprite{width:52px;height:52px;object-fit:contain;pointer-events:none;user-select:none;transition:transform 120ms ease-out;filter:drop-shadow(0 4px 6px rgba(4,8,18,0.42));}
      .atlas-sprite{background-repeat:no-repeat;pointer-events:none;user-select:none;image-rendering:auto;filter:drop-shadow(0 4px 6px rgba(4,8,18,0.40));}
      .sprite-ring{position:absolute;inset:-4px;border-radius:999px;border:1.5px solid var(--c);opacity:.62;pointer-events:none;}
      .done-badge{position:absolute;top:-3px;right:-3px;width:15px;height:15px;border-radius:999px;display:none;align-items:center;justify-content:center;font-size:9.5px;font-weight:800;color:#fff;border:1.5px solid #080D1A;pointer-events:none;}
      .done-badge[data-badge="check_orb"]{display:flex;background:#10B981;}
      .done-badge[data-badge="star_orb"]{display:flex;background:#F59E0B;}
      .done-badge[data-badge="halo_ring"]{display:block;inset:-7px;width:auto;height:auto;background:transparent;border:1.8px solid #34D399;}
      .aura{position:absolute;inset:-7px;border-radius:16px;pointer-events:none;display:none;}
      .aura[data-mode="type"]{display:block;border-right:2.5px solid #EFF7FC;inset:6px -9px 6px 0;border-radius:0;animation:voxyCaret .8s steps(2) infinite;}
      .aura[data-mode="scan"]{display:block;border-top:2px solid #EFF7FC;animation:voxyScan 1.1s linear infinite;}
      .aura[data-mode="wire"]{display:block;border:1.5px dashed rgba(233,246,251,0.82);}
      .aura[data-mode="mirror"]{display:block;border-right:2px dashed #16B9E6;right:-10px;}
      .aura[data-mode="ring"]{display:block;border-radius:999px;border:1.5px solid var(--c);opacity:.68;}
      .aura[data-mode="corners"]{display:block;border:1.5px dashed var(--c);border-radius:8px;}
      .aura[data-mode="warn"]{display:block;border:2px solid #F59E0B;box-shadow:0 0 8px rgba(245,158,11,.45);}
      .aura[data-mode="permission"]{display:block;border:2.2px solid #EF4444;border-radius:12px;background:rgba(10,14,26,0.28);box-shadow:0 0 12px rgba(239,68,68,.55);animation:holdPulse .55s ease-in-out infinite alternate;}
      .aura[data-mode="glitch"]{display:block;border:1.8px dashed #22D3EE;box-shadow:-3px 0 0 rgba(34,211,238,.65),3px 0 0 rgba(244,63,94,.65);}
      .aura[data-mode="liquify"]{display:block;inset:auto -14px -8px -14px;height:12px;border-radius:999px;background:color-mix(in srgb,var(--c) 76%,transparent);border:1.2px solid #080D1A;}
      .aura[data-mode="sim"]{display:block;border-radius:999px;border:1.8px dashed var(--c);animation:auraSpin 1.1s linear infinite;}
      .aura[data-mode="wait"]{display:block;border-radius:999px;border:1.8px solid transparent;border-top-color:var(--c);border-right-color:color-mix(in srgb,var(--c) 38%,transparent);animation:auraSpin 1.2s linear infinite;}
      .aura[data-mode="web"]{display:block;border-radius:999px;border:1.8px solid var(--c);animation:ringPop 1.3s ease-out infinite;}
      .aura[data-mode="hold"]{display:block;border-radius:999px;border:2.2px solid var(--c);animation:holdPulse .6s ease-in-out infinite alternate;}
      @keyframes holdPulse{from{transform:scale(.94);opacity:.74}to{transform:scale(1.08);opacity:1}}
      @keyframes laserFade{0%{opacity:1}100%{opacity:0}}
      .laser-beam{animation:laserFade .46s cubic-bezier(.2,.7,.2,1) forwards;}
      @keyframes auraSpin{to{transform:rotate(360deg)}}
      @keyframes voxyCaret{50%{opacity:0}}
      @keyframes voxyScan{0%{transform:translateY(4px)}100%{transform:translateY(38px)}}
      .pill{position:absolute;left:50%;top:32px;transform:translateX(-50%);display:flex;align-items:center;gap:6px;padding:calc(3.5px * var(--font-scale,1)) calc(10px * var(--font-scale,1)) calc(4.5px * var(--font-scale,1));border-radius:999px;background:var(--pill-bg,rgba(8,13,24,0.90));backdrop-filter:blur(8px);border:1px solid color-mix(in srgb,var(--c) 62%,rgba(255,255,255,0.16));box-shadow:0 4px 12px rgba(4,8,18,0.44);color:var(--pill-fg,#EFF7FC);font-size:calc(11.5px * var(--font-scale,1));font-weight:600;white-space:nowrap;}
      .pill-dot{width:6px;height:6px;border-radius:999px;background:var(--c);flex-shrink:0;}
      .bar{position:absolute;left:12px;right:12px;bottom:2px;height:2px;border-radius:2px;background:rgba(255,255,255,.14);overflow:hidden;display:none;}
      .bar-fill{height:100%;width:100%;background:var(--c);border-radius:2px;transform-origin:left center;transform:scaleX(0);}
      .detail{position:absolute;left:50%;top:-38px;transform:translate(-50%,-100%);padding:3px 10px;border-radius:999px;background:rgba(8,13,24,0.92);backdrop-filter:blur(8px);border:1px solid color-mix(in srgb,var(--c) 56%,rgba(255,255,255,0.15));box-shadow:0 4px 12px rgba(4,8,18,0.42);color:#EFF7FC;font-size:calc(10.5px * var(--font-scale,1));font-weight:500;white-space:nowrap;display:none;}
      .voxel-burst{position:${posMode};left:0;top:0;width:7px;height:7px;border-radius:2px;background:var(--c);pointer-events:none;will-change:transform,opacity;animation:voxelPop .48s cubic-bezier(.2,.8,.3,1) forwards;}
      .voxel-burst[data-kind="rings"]{width:16px;height:16px;border-radius:999px;background:transparent;border:2px solid var(--c);animation:ringPop .52s ease-out forwards;}
      .voxel-burst[data-kind="sparks"]{width:9px;height:2.5px;border-radius:2px;}
      .voxel-burst[data-kind="stars"]{width:8px;height:8px;border-radius:1px;}
      .stage[data-perf-tier="balanced"] .pill,.stage[data-perf-tier="balanced"] .detail,.stage[data-perf-tier="lite"] .pill,.stage[data-perf-tier="lite"] .detail,.stage[data-perf-tier="reduced"] .pill,.stage[data-perf-tier="reduced"] .detail{backdrop-filter:none;-webkit-backdrop-filter:none;}
      .stage[data-perf-tier="balanced"] .frame-border[data-visible="true"],.stage[data-perf-tier="lite"] .frame-border[data-visible="true"],.stage[data-perf-tier="reduced"] .frame-border[data-visible="true"]{animation:none;opacity:.82;}
      .stage[data-perf-tier="lite"] .hud,.stage[data-perf-tier="lite"] .island,.stage[data-perf-tier="reduced"] .hud,.stage[data-perf-tier="reduced"] .island{backdrop-filter:none;-webkit-backdrop-filter:none;}
      .stage[data-perf-tier="lite"] .dango-svg,.stage[data-perf-tier="lite"] .voxy-svg,.stage[data-perf-tier="lite"] .custom-sprite,.stage[data-perf-tier="lite"] .atlas-sprite,.stage[data-perf-tier="lite"] .vf-corner,.stage[data-perf-tier="reduced"] .dango-svg,.stage[data-perf-tier="reduced"] .voxy-svg,.stage[data-perf-tier="reduced"] .custom-sprite,.stage[data-perf-tier="reduced"] .atlas-sprite,.stage[data-perf-tier="reduced"] .vf-corner{filter:none;}
      .stage[data-perf-tier="lite"] .aura,.stage[data-perf-tier="lite"] .wait-dots span,.stage[data-perf-tier="reduced"] .aura,.stage[data-perf-tier="reduced"] .wait-dots span{animation:none !important;}
      .stage[data-perf-tier="reduced"] .highlight,.stage[data-perf-tier="reduced"] .island,.stage[data-perf-tier="reduced"] .custom-sprite,.stage[data-perf-tier="reduced"] .dango-paws{transition:none !important;}
      .stage[data-perf-tier="reduced"] .custom-fx-layer{display:none;}
      @keyframes voxelPop{from{transform:translate3d(calc(var(--bx,0px) - 50%),calc(var(--by,0px) - 50%),0) scale(1);opacity:1}to{transform:translate3d(calc(var(--bx,0px) - 50% + var(--dx)),calc(var(--by,0px) - 50% + var(--dy)),0) scale(.2);opacity:0}}
      @keyframes ringPop{from{transform:translate3d(calc(var(--bx,0px) - 50%),calc(var(--by,0px) - 50%),0) scale(.7);opacity:.95}to{transform:translate3d(calc(var(--bx,0px) - 50%),calc(var(--by,0px) - 50%),0) scale(3.2);opacity:0}}
    `;
      shadow.append(style, svgLayer, stage);
      this.shadow = shadow;
    }
    (this.mountContainer || document.documentElement || document.body).appendChild(host);

    if (this.resizeObserver) {
      this.resizeObserver.disconnect();
      this.resizeObserver = null;
    }
    if (this.mountContainer && typeof ResizeObserver !== "undefined") {
      this.resizeObserver = new ResizeObserver(() => this.handleStageResized());
      try {
        this.resizeObserver.observe(this.mountContainer, { box: "border-box" });
      } catch {
        this.resizeObserver.observe(this.mountContainer);
      }
    }

    this.host = host;
    this.stage = stage;
    this.svgLayer = svgLayer;
    this.frameBorder = frameBorder;
    this.hudBadge = hud;
    this.islandEl = island;
    this.islandDotEl = island.querySelector<HTMLSpanElement>(".island-dot");
    this.islandTextEl = island.querySelector<HTMLSpanElement>(".island-text");
    this.islandProgWrap = island.querySelector<HTMLDivElement>(".island-prog");
    this.islandProgFill = island.querySelector<HTMLDivElement>(".island-prog-fill");
    this.islandPauseBtn = pauseBtn;
    // Invalidate mount-scoped DOM caches before populating replacement nodes.
    this.lastFontScaleStr = "";
    this.lastSkinPrimary = "";
    this.lastSkinSecondary = "";
    this.lastIslandText = "";
    this.lastIslandProgActive = "";
    this.lastIslandProgTransform = "";
    this.lastIslandPausedAttr = "";
    this.syncPerfTierAttr();
    this.bindLifecycleHooks();
    this.syncThemeVars();
    this.updateIsland();
    return true;
  }

  private bindLifecycleHooks(): void {
    if (this.lifecycleHooksBound) return;
    this.lifecycleHooksBound = true;
    if (typeof document !== "undefined" && typeof document.addEventListener === "function") {
      this.visibilityChangeHandler = () => {
        if (document.hidden) {
          this.stopLoopTimers();
        } else if (this.cursors.size > 0) {
          this.lastTick = performance.now();
          this.lastRafAt = this.lastTick;
          this.requestRepaintIfDue(this.lastTick);
          this.ensureLoop();
        }
      };
      document.addEventListener("visibilitychange", this.visibilityChangeHandler);
    }
    if (typeof window !== "undefined" && typeof window.addEventListener === "function") {
      this.windowResizeHandler = () => {
        this.handleStageResized();
      };
      window.addEventListener("resize", this.windowResizeHandler);
    }
    if (typeof window !== "undefined" && typeof window.matchMedia === "function") {
      const mql = window.matchMedia("(prefers-reduced-motion: reduce)");
      this.tierController.configure({ prefersReducedMotion: mql.matches });
      this.syncPerfTierAttr();
      if (typeof mql.addEventListener === "function") {
        this.reducedMotionMql = mql;
        this.reducedMotionHandler = (ev) => {
          this.tierController.configure({ prefersReducedMotion: ev.matches });
          this.syncPerfTierAttr();
          if (this.cursors.size > 0) {
            this.requestRepaintIfDue(performance.now());
            this.ensureLoop();
          }
        };
        mql.addEventListener("change", this.reducedMotionHandler);
      }
    }
  }

  private requestRepaintIfDue(now: number): void {
    const minIntervalMs = 1000 / this.tierController.getState().targetFps;
    if (this.lastRenderAt === 0 || now - this.lastRenderAt >= minIntervalMs * 0.9) {
      this.needsImmediatePaint = true;
    }
  }

  private stopLoopTimers(): void {
    if (this.rafId !== null && typeof cancelAnimationFrame === "function") {
      cancelAnimationFrame(this.rafId);
    }
    this.rafId = null;
    if (this.wakeTimer !== null) {
      clearTimeout(this.wakeTimer);
      this.wakeTimer = null;
    }
  }

  private syncThemeVars(): void {
    if (!this.stage) return;
    const { fontScale } = this.computeAdaptiveScales();
    const borderPrimary = this.activeBorderColor ?? this.skin.palette.primary;
    const fontScaleStr = fontScale.toFixed(3);
    if (this.lastSkinPrimary !== borderPrimary) {
      this.lastSkinPrimary = borderPrimary;
      this.stage.style.setProperty("--skin-primary", borderPrimary);
    }
    if (this.lastSkinSecondary !== this.skin.palette.secondary) {
      this.lastSkinSecondary = this.skin.palette.secondary;
      this.stage.style.setProperty("--skin-secondary", this.skin.palette.secondary);
    }
    if (this.lastFontScaleStr !== fontScaleStr) {
      this.lastFontScaleStr = fontScaleStr;
      this.stage.style.setProperty("--font-scale", fontScaleStr);
    }
  }

  public push(event: SwarmCursorEvent): void {
    const id = String(event.agent_id ?? "").trim().slice(0, 64);
    if (!id) return;
    if (event.remove) {
      this.beginExitCursor(id);
      return;
    }
    if (!this.ensureMounted()) {
      return;
    }
    const now = performance.now();
    const bounds = this.getStageBounds();
    const [tx, ty] = resolveCoords(event.space, event.x, event.y, bounds);
    const impOverride = resolveImpressionOverride(this.skin, event.signal ?? null);
    const color = colorForAgent(
      id,
      this.skin,
      event.color ?? impOverride?.color,
      event.role ?? event.signal?.modifier,
    );
    const name = (event.name ?? id).slice(0, 32);
    const tool: SwarmCursorTool = event.tool ?? "pointer";
    const ttlMs = Math.min(Math.max(event.ttl_ms ?? 4000, 250), 60000);
    const mood: SwarmGoopMood =
      event.mood ??
      (event.signal?.impression === "done"
        ? "happy"
        : event.signal?.impression === "warn"
          ? "warn"
          : "work");

    let state = this.cursors.get(id);
    let freshlySpawned = false;
    if (!state) {
      const parent = event.parent_id ? this.cursors.get(event.parent_id) : undefined;
      const sx = parent ? parent.x : tx;
      const sy = parent ? parent.y : ty;
      state = this.createCursor(id, name, color, tool, mood, event.signal ?? null, sx, sy, tx, ty, now, ttlMs);
      this.cursors.set(id, state);
      freshlySpawned = true;
    } else if (state.lifecycle === "exiting") {
      // Re-awakened during exit animation -> smoothly re-enter!
      state.lifecycle = "entering";
      state.enterStartedAt = now;
      state.exitStartedAt = null;
    }
    state.name = name;
    state.color = color;
    state.tool = tool;
    const wasHappy = !freshlySpawned && state.mood === "happy";
    state.mood = mood;
    if (event.signal !== undefined) state.signal = event.signal;
    if (event.custom_fx !== undefined) {
      state.customFx = Array.isArray(event.custom_fx)
        ? event.custom_fx.slice(0, MAX_EVENT_CUSTOM_FX).map(normalizeCustomElement)
        : [];
    }
    if (!freshlySpawned && state.lifecycle !== "entering") {
      if (mood === "happy" || state.signal?.impression === "done") {
        state.lifecycle = "completing";
      } else if (state.signal?.impression === "wait") {
        state.lifecycle = "waiting";
      } else {
        state.lifecycle = "active";
      }
    }
    const radiusMul = Math.max(0.5, Math.min(2.0, impOverride?.radius_scale ?? 1.0));
    if (typeof event.radius === "number") {
      state.targetRadius = Math.max(10, Math.min(48, event.radius * radiusMul));
    } else if (impOverride?.radius_scale !== undefined) {
      state.targetRadius = Math.max(10, Math.min(48, 23 * radiusMul));
    }
    const rayTarget = event.click_ray_target
      ? resolveCoords(event.space, event.click_ray_target[0], event.click_ray_target[1], bounds)
      : null;
    if (event.look_at) {
      state.lookAt = resolveCoords(event.space, event.look_at[0], event.look_at[1], bounds);
      state.rawLookAt = event.look_at;
      state.gazeSpace = event.space;
    } else if (rayTarget && event.click_ray_target) {
      state.lookAt = rayTarget;
      state.rawLookAt = event.click_ray_target;
      state.gazeSpace = event.space;
    } else if (state.lookAt === null) {
      state.rawLookAt = null;
      state.gazeSpace = undefined;
    }
    state.tx = tx;
    state.ty = ty;
    state.rawSpace = event.space;
    state.rawX = event.x;
    state.rawY = event.y;
    state.ttlMs = ttlMs;
    state.lastEventAt = now;
    if (freshlySpawned) {
      this.spawnRing(tx, ty, color);
    }
    if (mood === "happy" && !wasHappy) {
      state.celebrateStartedAt = now;
      this.spawnVoxelBurst(tx, ty, color, true);
    } else if (mood !== "happy") {
      state.celebrateStartedAt = null;
    }
    if (event.verb !== undefined) state.verb = event.verb.slice(0, 36);
    const bubbleText = event.thought ?? event.detail;
    if (bubbleText !== undefined) {
      state.detail = bubbleText.slice(0, 96);
      state.detailAt = now;
    }
    if (event.progress_target !== undefined) {
      state.progress = Math.min(Math.max(event.progress_target, 0), 1);
      if (typeof event.progress === "number") {
        state.displayProgress = Math.min(Math.max(event.progress, 0), 1);
      }
    } else {
      state.progress = typeof event.progress === "number" ? Math.min(Math.max(event.progress, 0), 1) : null;
    }
    if (event.path && event.path.length >= 2) {
      const last = event.path[event.path.length - 1];
      if (last) {
        const [ex, ey] = resolveCoords(event.space, last[0], last[1], bounds);
        state.tx = ex;
        state.ty = ey;
        state.rawX = last[0];
        state.rawY = last[1];
      }
    }
    state.root.style.setProperty("--c", color);
    if (event.color) {
      this.activeBorderColor = color;
    }
    this.applyVisualSignal(state);

    if (event.highlight_rect) {
      state.rawHighlightRect = event.highlight_rect;
      const [rx, ry, rw, rh] = event.highlight_rect;
      const [hx, hy] = resolveCoords(event.space, rx, ry, bounds);
      const [hw, hh] =
        event.space === "window_px" || event.space === "screen_px"
          ? [rw, rh]
          : [rw * bounds.width, rh * bounds.height];
      const pad = 4;
      state.highlightEl.style.setProperty("--vf-c", color);
      state.highlightEl.style.display = "block";
      state.highlightEl.style.transform = `translate3d(${(hx - pad).toFixed(1)}px, ${(hy - pad).toFixed(1)}px, 0)`;
      state.highlightEl.style.width = `${Math.max(12, hw + pad * 2)}px`;
      state.highlightEl.style.height = `${Math.max(12, hh + pad * 2)}px`;
      if (this.skin.body_shape !== "fold_dango" && this.skin.body_shape !== "minimal_reticle") {
        state.highlightEl.style.background = `${color}14`;
      } else {
        state.highlightEl.style.background = "transparent";
      }
    } else {
      state.rawHighlightRect = null;
      state.highlightEl.style.display = "none";
    }
    if (
      tool === "click" ||
      tool === "type" ||
      event.signal?.impression === "click" ||
      event.signal?.impression === "type"
    ) {
      state.tapAt = now;
    }

    if (event.rubber_band_from) {
      state.rawRubberBandFrom = event.rubber_band_from;
      const [ax, ay] = resolveCoords(event.space, event.rubber_band_from[0], event.rubber_band_from[1], bounds);
      state.lineEl.setAttribute("x1", String(ax));
      state.lineEl.setAttribute("y1", String(ay));
      state.lineEl.setAttribute("stroke", color);
      state.lineEl.style.display = "block";
    } else {
      state.rawRubberBandFrom = null;
      state.lineEl.style.display = "none";
    }

    if (rayTarget && this.skin.body_shape !== "fold_dango" && this.skin.body_shape !== "minimal_reticle") {
      this.spawnClickLaserRay(state.tx, state.ty, rayTarget[0], rayTarget[1], color);
    }
    if (typeof event.hold_progress === "number" || event.signal?.impression === "hold") {
      const hp = Math.max(0.08, Math.min(1, event.hold_progress ?? 0.55));
      const [hx, hy] = rayTarget ?? [tx, ty];
      this.spawnHoldChargeRing(hx, hy, hp, color);
    }
    if (event.signal?.impression === "explode") {
      this.spawnRing(tx, ty, "#F97316");
      this.spawnVoxelBurst(tx, ty, "#F97316", true);
    } else if (tool === "type" || event.signal?.impression === "type") {
      const [sx, sy] = state.lookAt ?? [tx + 18, ty - 6];
      this.spawnVoxelBurst(sx, sy, color);
    } else if (
      event.effect === "pulse" ||
      tool === "click" ||
      event.signal?.impression === "click" ||
      event.signal?.impression === "extract"
    ) {
      const [bx, by] = rayTarget ?? [tx, ty];
      this.spawnVoxelBurst(bx, by, color);
    }

    this.requestRepaintIfDue(now);
    this.updateHud();
    this.ensureLoop();
  }

  public clear(): void {
    this.stopLoopTimers();
    for (const id of [...this.cursors.keys()]) {
      this.removeCursor(id);
    }
    this.activeBorderColor = null;
    this.updateHud();
  }

  private applyVisualSignal(state: CursorState): void {
    const imp = state.signal?.impression;
    const isHappy = state.mood === "happy" || imp === "done";
    const isWarn = state.mood === "warn" || imp === "warn" || imp === "permission" || imp === "glitch";
    const isSleep = imp === "sleep" || imp === "wait" || state.lifecycle === "waiting";
    const isFocus =
      state.mood === "work" &&
      this.skin.motion?.focused_brows !== false &&
      !isHappy &&
      !isWarn &&
      !isSleep;
    if (state.eyesGroup) state.eyesGroup.style.display = !isHappy && !isWarn && !isSleep ? "block" : "none";
    if (state.focusLidsGroup) state.focusLidsGroup.style.display = isFocus ? "block" : "none";
    if (state.happyEyesGroup) state.happyEyesGroup.style.display = isHappy ? "block" : "none";
    if (state.warnEyesGroup) state.warnEyesGroup.style.display = isWarn && !isHappy ? "block" : "none";
    if (state.sleepEyesGroup) state.sleepEyesGroup.style.display = isSleep && !isHappy && !isWarn ? "block" : "none";
    if (state.antennaOrb) {
      state.antennaOrb.setAttribute(
        "fill",
        imp === "permission"
          ? "#EF4444"
          : isWarn
            ? "#F59E0B"
            : isHappy
              ? (this.skin.palette.success ?? "#34D399")
              : "var(--c)",
      );
    }
    if (state.spriteImg) {
      const nextSrc = spriteForMood(this.skin, state.mood);
      if (nextSrc && state.spriteImg.src !== nextSrc) {
        state.spriteImg.src = nextSrc;
      }
    }
    const doneBadge = this.skin.effects?.done_badge ?? "check_orb";
    if (isHappy && doneBadge !== "none") {
      state.doneBadgeEl.dataset.badge = doneBadge;
      state.doneBadgeEl.textContent = doneBadge === "check_orb" ? "✓" : doneBadge === "star_orb" ? "★" : "";
    } else {
      state.doneBadgeEl.dataset.badge = "";
      state.doneBadgeEl.textContent = "";
    }
    const auraPolicy = this.skin.effects?.aura_style ?? "adaptive";
    let auraMode = "";
    if (auraPolicy === "none") {
      auraMode = "";
    } else if (auraPolicy === "ring") {
      auraMode = "ring";
    } else if (auraPolicy === "corners") {
      auraMode = "corners";
    } else {
      if (imp === "permission") auraMode = "permission";
      else if (imp === "glitch") auraMode = "glitch";
      else if (imp === "liquify") auraMode = "liquify";
      else if (imp === "sim") auraMode = "sim";
      else if (state.mood === "warn" || imp === "warn") auraMode = "warn";
      else if (imp === "web") auraMode = "web";
      else if (imp === "hold") auraMode = "hold";
      else if (imp === "wait") auraMode = "wait";
      else if (imp === "type" || state.tool === "type") auraMode = "type";
      else if (imp === "extract" || imp === "render") auraMode = "scan";
      else if (state.signal?.wireframe || state.signal?.subd_level === 0) auraMode = "wire";
      else if (state.signal?.symmetry || imp === "mirror") auraMode = "mirror";
    }
    state.auraEl.dataset.mode = auraMode;
    state.pillEl.style.display = this.skin.effects?.show_label_pill === false ? "none" : "flex";
    if (this.skin.effects?.pill_bg) {
      state.pillEl.style.setProperty("--pill-bg", this.skin.effects.pill_bg);
    }
    if (this.skin.effects?.pill_text) {
      state.pillEl.style.setProperty("--pill-fg", this.skin.effects.pill_text);
    }
  }

  private createCursor(
    id: string,
    name: string,
    color: string,
    tool: SwarmCursorTool,
    mood: SwarmGoopMood,
    signal: SwarmSignalSlot | null,
    x: number,
    y: number,
    tx: number,
    ty: number,
    now: number,
    ttlMs: number,
  ): CursorState {
    const root = document.createElement("div");
    root.className = "cursor";
    root.style.setProperty("--c", color);
    const sec = this.skin.palette.secondary;
    const acc = this.skin.palette.accent ?? "#149C9C";
    const eye = this.skin.palette.eye;
    const pupil = this.skin.palette.pupil ?? "#0B1F45";
    const initRx = targetSubdRx(signal, mood);
    const shape = this.skin.body_shape;
    const atlasCfg = shape === "sprite_atlas" ? this.skin.sprite_atlas : undefined;
    const atlasSrc = atlasCfg && isSafeSpriteDataUri(atlasCfg.image, MAX_ATLAS_DATA_BYTES) ? atlasCfg.image.trim() : null;
    const customSpriteSrc = shape === "custom_sprite" ? spriteForMood(this.skin, mood) : null;

    let bodyHtml: string;
    let atlasDims: { cellW: number; cellH: number; cols: number; rows: number; src: string } | null = null;
    let customSpriteDims: { sizePx: number; src: string } | null = null;
    if (atlasSrc && atlasCfg) {
      const cols = Math.max(1, Math.min(32, atlasCfg.cols ?? 8));
      const rows = Math.max(1, Math.min(32, atlasCfg.rows ?? (atlasCfg.format === "codex_v2" ? 11 : 9)));
      const sc = Math.max(0.5, Math.min(2.5, atlasCfg.scale ?? 0.98));
      const cellW = Math.round(34 * sc);
      const cellH = Math.round(37 * sc);
      const ringHtml = atlasCfg.accent_ring ? `<div class="sprite-ring"></div>` : "";
      atlasDims = { cellW, cellH, cols, rows, src: atlasSrc };
      bodyHtml = `${ringHtml}<div class="atlas-sprite"></div>`;
    } else if (customSpriteSrc) {
      const spScale = Math.max(0.5, Math.min(2.0, this.skin.sprites?.scale ?? 1.15));
      const sizePx = Math.round(42 * spScale);
      const ringHtml = this.skin.sprites?.accent_ring === false ? "" : `<div class="sprite-ring"></div>`;
      customSpriteDims = { sizePx, src: customSpriteSrc };
      bodyHtml = `${ringHtml}<img class="custom-sprite" alt=""/>`;
    } else if (shape === "minimal_reticle") {
      bodyHtml = `<div class="minimal-dot" style="width:10px;height:10px;border-radius:999px;background:#FFF6E5;border:2px solid #392735;box-shadow:0 0 0 2px var(--c);"></div>`;
    } else if (shape === "fold_dango") {
      // Desktop-unified Fold Dango (Milk Seed) exact paths from voxy-family.v1.json
      bodyHtml = `
        <svg class="dango-svg" width="58" height="58" viewBox="0 0 64 64" fill="none">
          <g transform="translate(32,33) scale(20)">
            <path transform="translate(-0.07,0.08)" d="M -0.90 -0.07 C -0.85 -0.61 -0.50 -0.92 -0.04 -0.94 C 0.48 -0.98 0.82 -0.62 0.90 -0.12 C 1.02 0.06 1.06 0.32 0.94 0.54 C 0.75 0.85 0.39 0.96 -0.02 0.95 C -0.45 0.97 -0.84 0.84 -0.97 0.55 C -1.09 0.33 -1.03 0.06 -0.90 -0.07 Z" fill="#392735" opacity="0.22"/>
            <path d="M -0.90 -0.07 C -0.85 -0.61 -0.50 -0.92 -0.04 -0.94 C 0.48 -0.98 0.82 -0.62 0.90 -0.12 C 1.02 0.06 1.06 0.32 0.94 0.54 C 0.75 0.85 0.39 0.96 -0.02 0.95 C -0.45 0.97 -0.84 0.84 -0.97 0.55 C -1.09 0.33 -1.03 0.06 -0.90 -0.07 Z" fill="#FFF6E5" stroke="#392735" stroke-width="0.075" stroke-linejoin="round"/>
            <ellipse cx="-0.41" cy="0.305" rx="0.105" ry="0.055" fill="#EFAEAA" opacity="0.88"/>
            <ellipse cx="0.41" cy="0.305" rx="0.105" ry="0.055" fill="#EFAEAA" opacity="0.88"/>
            <g class="eyes-open">
              <g class="pupils">
                <ellipse cx="-0.29" cy="0.115" rx="0.13" ry="0.17" fill="#392735"/>
                <ellipse cx="0.29" cy="0.115" rx="0.13" ry="0.17" fill="#392735"/>
                <circle cx="-0.255" cy="0.063" r="0.042" fill="#FFFFFF"/>
                <circle cx="0.325" cy="0.063" r="0.042" fill="#FFFFFF"/>
              </g>
            </g>
            <g class="eyes-happy" style="display:none">
              <path d="M -0.40 0.14 Q -0.29 0.00 -0.18 0.14" stroke="#392735" stroke-width="0.085" stroke-linecap="round" fill="none"/>
              <path d="M 0.18 0.14 Q 0.29 0.00 0.40 0.14" stroke="#392735" stroke-width="0.085" stroke-linecap="round" fill="none"/>
            </g>
            <g class="eyes-warn" style="display:none">
              <path d="M -0.38 0.04 L -0.21 0.12 L -0.38 0.20" stroke="#F59E0B" stroke-width="0.085" stroke-linecap="round" stroke-linejoin="round" fill="none"/>
              <path d="M 0.38 0.04 L 0.21 0.12 L 0.38 0.20" stroke="#F59E0B" stroke-width="0.085" stroke-linecap="round" stroke-linejoin="round" fill="none"/>
            </g>
            <g class="eyes-sleep" style="display:none">
              <line x1="-0.39" y1="0.13" x2="-0.19" y2="0.13" stroke="#392735" stroke-width="0.08" stroke-linecap="round"/>
              <line x1="0.19" y1="0.13" x2="0.39" y2="0.13" stroke="#392735" stroke-width="0.08" stroke-linecap="round"/>
            </g>
            <path d="M -0.115 0.31 Q -0.045 0.375 0.035 0.31" stroke="#392735" stroke-width="0.065" stroke-linecap="round" fill="none"/>
            <g transform="translate(0.56,-0.67)">
              <path d="M -0.035 0.105 L 0.215 -0.115 Q 0.30 -0.13 0.235 -0.035 L 0.11 0.07 L 0.30 0.105 L 0.265 0.235 L 0.075 0.155 Z" fill="#465785" stroke="#392735" stroke-width="0.06" stroke-linejoin="round"/>
              <path d="M -0.22 0.025 L 0.08 -0.25 Q 0.12 -0.28 0.15 -0.24 L 0.25 -0.115 Q 0.27 -0.085 0.23 -0.055 L -0.065 0.195 Z" fill="var(--c,#62C6D2)" stroke="#392735" stroke-width="0.065" stroke-linejoin="round"/>
              <rect x="-0.102" y="-0.02" width="0.115" height="0.115" rx="0.02" transform="rotate(-39 -0.05 0.032)" fill="#E9AD55" stroke="#392735" stroke-width="0.042"/>
            </g>
            <g class="dango-paws">
              <circle class="dango-paw-l" cx="-1.12" cy="0.48" r="0.20" fill="#FFFEF8" stroke="#392735" stroke-width="0.07"/>
              <circle class="dango-paw-r" cx="1.12" cy="0.48" r="0.20" fill="#FFFEF8" stroke="#392735" stroke-width="0.07"/>
            </g>
          </g>
        </svg>
      `;
    } else {
      const shapeMarkup =
        shape === "hexie_protocol"
          ? `
          <polygon points="27,7 44,17 44,37 27,47 10,37 10,17" fill="var(--c)" stroke="#080D1A" stroke-width="1.8" stroke-linejoin="round"/>
          <polygon points="27,9.5 41.5,18 27,21 12.5,18" fill="#FFFFFF" opacity="0.22"/>
          <rect x="14.5" y="19.5" width="25" height="15" rx="7" fill="#09101E" stroke="#FFFFFF" stroke-opacity="0.22" stroke-width="0.8"/>
          <circle cx="43" cy="11" r="3.2" fill="var(--c)" stroke="#080D1A" stroke-width="1.3"/>
        `
          : shape === "nody_bezier"
            ? `
          <path d="M13,13 Q27,4 41,13" fill="none" stroke="var(--c)" stroke-width="1.8" stroke-linecap="round"/>
          <circle cx="13" cy="13" r="2.8" fill="#09101E" stroke="${eye}" stroke-width="1.4"/>
          <circle cx="41" cy="13" r="2.8" fill="#09101E" stroke="${eye}" stroke-width="1.4"/>
          <path d="M11,20 Q11,11 20,11 L34,11 Q43,11 43,20 L43,31 Q43,39 34,44 L27,49 L20,44 Q11,39 11,31 Z" fill="var(--c)" stroke="#080D1A" stroke-width="1.8"/>
          <rect x="14.5" y="17.5" width="25" height="17" rx="8" fill="#09101E" stroke="#FFFFFF" stroke-opacity="0.22" stroke-width="0.8"/>
        `
            : shape === "orb_bot"
              ? `
          <circle cx="27" cy="27" r="19" fill="var(--c)" stroke="#080D1A" stroke-width="1.8"/>
          <ellipse cx="21" cy="17.5" rx="8" ry="4.2" transform="rotate(-24 21 17.5)" fill="#FFFFFF" opacity="0.26"/>
          <rect x="14" y="19.5" width="26" height="15" rx="7.5" fill="#09101E" stroke="#FFFFFF" stroke-opacity="0.24" stroke-width="0.8"/>
        `
              : shape === "diamond_prism"
                ? `
          <polygon points="27,5 46,27 27,49 8,27" fill="var(--c)" stroke="#080D1A" stroke-width="1.8" stroke-linejoin="round"/>
          <polygon points="27,5 27,49 8,27" fill="${sec}" opacity="0.38"/>
          <polygon points="27,7 41,22 27,20" fill="${acc}" opacity="0.26"/>
          <rect x="16" y="20" width="22" height="14" rx="6.2" fill="#09101E" stroke="#FFFFFF" stroke-opacity="0.22" stroke-width="0.8"/>
        `
                : `
          <!-- Sculpted Studio Voxy: top status pip + beveled 2.5D body + crisp obsidian keyline + recessed dark glass visor -->
          <line x1="27" y1="6.8" x2="27" y2="11.8" stroke="#080D1A" stroke-width="2.4" stroke-linecap="round"/>
          <line x1="27" y1="6.8" x2="27" y2="11.8" stroke="#9BB0CC" stroke-width="1.1" stroke-linecap="round"/>
          <circle class="antenna-orb" cx="27" cy="5.4" r="2.7" fill="var(--c)" stroke="#080D1A" stroke-width="1.3"/>
          <rect class="voxy-side" x="7" y="11" width="36" height="35" rx="${initRx}" fill="${sec}" stroke="#080D1A" stroke-width="1.8"/>
          <rect class="voxy-body" x="11" y="11" width="35" height="35" rx="${initRx}" fill="var(--c)" stroke="#080D1A" stroke-width="1.8"/>
          <path d="M16,14.2 L34,14.2" stroke="#FFFFFF" stroke-opacity="0.38" stroke-width="2.0" stroke-linecap="round"/>
          <rect x="15.5" y="19.5" width="25.5" height="16.2" rx="7.2" fill="#09101E" stroke="#FFFFFF" stroke-opacity="0.24" stroke-width="0.9"/>
          <path d="M18.5,22.2 L26.5,22.2" stroke="#FFFFFF" stroke-opacity="0.16" stroke-width="1.8" stroke-linecap="round"/>
        `;
      const showGlint = this.skin.motion?.eye_catchlight !== false;
      const glintMarkup = showGlint
        ? `<circle cx="22.1" cy="24.9" r="1.0" fill="#FFFFFF"/><circle cx="32.4" cy="24.9" r="1.0" fill="#FFFFFF"/>`
        : "";
      bodyHtml = `
        <svg class="voxy-svg" width="54" height="54" viewBox="0 0 54 54" fill="none">
          ${shapeMarkup}
          <g class="eyes-open">
            <rect x="20.4" y="23.2" width="4.4" height="8.6" rx="2.2" fill="var(--c)" opacity="0.32"/>
            <rect x="30.7" y="23.2" width="4.4" height="8.6" rx="2.2" fill="var(--c)" opacity="0.32"/>
            <g class="pupils">
              <rect x="21.0" y="23.8" width="3.3" height="7.4" rx="1.65" fill="${eye}"/>
              <rect x="31.3" y="23.8" width="3.3" height="7.4" rx="1.65" fill="${eye}"/>
              ${glintMarkup}
            </g>
            <g class="eyes-focus-lids" style="display:none">
              <polygon points="19.5,22.5 26.2,24.8 26.2,22.2 19.5,22.2" fill="#09101E"/>
              <polygon points="36.0,22.5 29.3,24.8 29.3,22.2 36.0,22.2" fill="#09101E"/>
            </g>
          </g>
          <g class="eyes-happy" style="display:none">
            <path d="M20.2 28.4 Q22.8 24.4 25.4 28.4" stroke="${eye}" stroke-width="2.4" stroke-linecap="round" fill="none"/>
            <path d="M30.5 28.4 Q33.1 24.4 35.7 28.4" stroke="${eye}" stroke-width="2.4" stroke-linecap="round" fill="none"/>
          </g>
          <g class="eyes-warn" style="display:none">
            <path d="M20.2 24.8 L24.8 27.6 L20.2 30.4" stroke="#FBBF24" stroke-width="2.3" stroke-linecap="round" stroke-linejoin="round" fill="none"/>
            <path d="M35.7 24.8 L31.1 27.6 L35.7 30.4" stroke="#FBBF24" stroke-width="2.3" stroke-linecap="round" stroke-linejoin="round" fill="none"/>
          </g>
          <g class="eyes-sleep" style="display:none">
            <line x1="20.4" y1="28.0" x2="25.2" y2="28.0" stroke="${eye}" stroke-opacity="0.88" stroke-width="2.3" stroke-linecap="round"/>
            <line x1="30.7" y1="28.0" x2="35.5" y2="28.0" stroke="${eye}" stroke-opacity="0.88" stroke-width="2.3" stroke-linecap="round"/>
          </g>
        </svg>
      `;
    }

    root.innerHTML = `
      <div class="voxy-wrap">
        <svg class="custom-fx-layer custom-fx-bg" width="180" height="180" viewBox="-90 -90 180 180" fill="none"></svg>
        <div class="aura"></div>
        <div class="wait-dots"><span></span><span></span><span></span></div>
        ${bodyHtml}
        <svg class="custom-fx-layer custom-fx-fg" width="180" height="180" viewBox="-90 -90 180 180" fill="none"></svg>
        <div class="done-badge"></div>
      </div>
      <div class="pill">
        <span class="pill-dot"></span>
        <span class="pill-text"></span>
        <div class="bar"><div class="bar-fill"></div></div>
      </div>
      <div class="detail"></div>
    `;
    const spriteImg = root.querySelector<HTMLImageElement>(".custom-sprite");
    const atlasEl = root.querySelector<HTMLDivElement>(".atlas-sprite");
    if (atlasEl && atlasDims) {
      atlasEl.style.width = `${atlasDims.cellW}px`;
      atlasEl.style.height = `${atlasDims.cellH}px`;
      atlasEl.style.backgroundImage = `url("${atlasDims.src}")`;
      atlasEl.style.backgroundSize = `${atlasDims.cols * 100}% ${atlasDims.rows * 100}%`;
      atlasEl.style.backgroundPosition = "0% 0%";
    }
    if (spriteImg && customSpriteDims) {
      spriteImg.src = customSpriteDims.src;
      spriteImg.style.width = `${customSpriteDims.sizePx}px`;
      spriteImg.style.height = `${customSpriteDims.sizePx}px`;
    }

    const highlightEl = document.createElement("div");
    highlightEl.className = "highlight";
    highlightEl.innerHTML =
      '<span class="vf-corner vf-tl"></span><span class="vf-corner vf-tr"></span><span class="vf-corner vf-bl"></span><span class="vf-corner vf-br"></span><span class="vf-pip"></span>';
    const lineEl = document.createElementNS("http://www.w3.org/2000/svg", "line");
    lineEl.setAttribute("stroke-width", "1.8");
    lineEl.setAttribute("stroke-dasharray", "6 5");
    lineEl.style.display = "none";

    const initRootT = `translate3d(${x.toFixed(1)}px, ${y.toFixed(1)}px, 0) rotate(0.0deg)`;
    root.style.transform = initRootT;
    this.stage!.append(highlightEl, root);
    this.svgLayer!.appendChild(lineEl);

    return {
      id,
      name,
      color,
      tool,
      mood,
      lifecycle: "entering",
      enterStartedAt: now,
      exitStartedAt: null,
      celebrateStartedAt: mood === "happy" ? now : null,
      signal,
      customFx: [],
      subdRx: initRx,
      radius: 26.5,
      targetRadius: 26.5,
      lookAt: null,
      lookDx: 0,
      lookDy: 0,
      x,
      y,
      vx: 0,
      vy: 0,
      tx,
      ty,
      progress: null,
      displayProgress: 0,
      verb: "",
      detail: "",
      lastEventAt: now,
      detailAt: now,
      ttlMs,
      root,
      wrapEl: root.querySelector(".voxy-wrap")!,
      spriteImg,
      atlasEl,
      bodyRect: root.querySelector(".voxy-body"),
      sideRect: root.querySelector(".voxy-side"),
      eyesGroup: root.querySelector(".eyes-open"),
      pupilsGroup: root.querySelector(".pupils"),
      focusLidsGroup: root.querySelector(".eyes-focus-lids"),
      happyEyesGroup: root.querySelector(".eyes-happy"),
      warnEyesGroup: root.querySelector(".eyes-warn"),
      sleepEyesGroup: root.querySelector(".eyes-sleep"),
      antennaOrb: root.querySelector(".antenna-orb"),
      doneBadgeEl: root.querySelector(".done-badge")!,
      auraEl: root.querySelector(".aura")!,
      fxBgSvg: root.querySelector<SVGSVGElement>(".custom-fx-bg")!,
      fxFgSvg: root.querySelector<SVGSVGElement>(".custom-fx-fg")!,
      pawLeftEl: root.querySelector<SVGCircleElement>(".dango-paw-l"),
      pawRightEl: root.querySelector<SVGCircleElement>(".dango-paw-r"),
      tapAt: 0,
      waitDotsEl: root.querySelector(".wait-dots")!,
      pillEl: root.querySelector(".pill")!,
      pillText: root.querySelector(".pill-text")!,
      progressBar: root.querySelector(".bar")!,
      progressFill: root.querySelector(".bar-fill")!,
      detailEl: root.querySelector(".detail")!,
      highlightEl,
      lineEl,
      fxBgKey: "",
      fxBgNodes: [],
      fxFgKey: "",
      fxFgNodes: [],
      lastRootTransform: initRootT,
      lastRootOpacity: "",
      lastWrapTransform: "",
      lastSubdRx: "",
      lastEyeTransform: "",
      lastPupilTransform: "",
      lastPawRx: "",
      lastPawRy: "",
      lastPawLx: "",
      lastPawLy: "",
      lastPillText: "",
      lastProgressDisplay: "",
      lastProgressTransform: "",
      lastDetailDisplay: "",
      lastDetailText: "",
      lastDetailOpacity: "",
      lastLineX2: "",
      lastLineY2: "",
      lastAtlasBgPos: "",
      lastAtlasTransform: "",
      lastSpriteTransform: "",
      lastWaitDotsActive: "",
    };
  }

  private maxActiveBurstsForTier(): number {
    switch (this.tierController.getState().resolved) {
      case "reduced":
        return 0;
      case "lite":
        return 2;
      case "balanced":
        return 8;
      default:
        return 16;
    }
  }

  private appendTransientBurst(el: HTMLElement, durationMs: number): void {
    if (!this.stage) return;
    if (this.activeBurstCount >= this.maxActiveBurstsForTier()) return;
    this.activeBurstCount += 1;
    this.stage.appendChild(el);
    const timer = setTimeout(() => {
      this.burstTimers.delete(timer);
      el.remove();
      this.activeBurstCount = Math.max(0, this.activeBurstCount - 1);
    }, durationMs);
    this.burstTimers.add(timer);
  }

  /** Declarative click / extract / celebration burst respecting `effects.click_burst` & `motion.celebrate_animation`. */
  private spawnVoxelBurst(x: number, y: number, color: string, celebrate = false): void {
    if (!this.stage) return;
    const tier = this.tierController.getState().resolved;
    if (tier === "reduced") return;
    const burstKind = celebrate
      ? this.skin.motion?.celebrate_animation === "none"
        ? "none"
        : this.skin.motion?.celebrate_animation === "ring_burst"
          ? "rings"
          : this.skin.motion?.celebrate_animation === "sparkle_rise"
            ? "stars"
            : "voxels"
      : (this.skin.effects?.click_burst ?? "voxels");
    if (burstKind === "none") return;

    if (tier === "lite" || burstKind === "rings") {
      this.spawnRing(x, y, color);
      return;
    }

    const palette =
      this.skin.effects?.celebrate_colors && this.skin.effects.celebrate_colors.length > 0
        ? this.skin.effects.celebrate_colors
        : [color, this.skin.palette.success ?? "#34D399", this.skin.palette.eye];

    const rawCount = celebrate
      ? Math.max(0, Math.min(12, this.skin.effects?.celebrate_count ?? 6))
      : burstKind === "sparks"
        ? 6
        : 4;
    const count = tier === "balanced" ? Math.min(4, rawCount) : rawCount;
    for (let idx = 0; idx < count; idx += 1) {
      if (this.activeBurstCount >= this.maxActiveBurstsForTier()) break;
      const ang = (idx / Math.max(1, count)) * Math.PI * 2 + 0.45;
      const dist = celebrate ? 32 : 22;
      const dx = Math.cos(ang) * dist;
      const dy = Math.sin(ang) * dist - (celebrate ? 10 : 0);
      const px = document.createElement("div");
      px.className = "voxel-burst";
      px.dataset.kind = burstKind;
      px.style.setProperty("--c", celebrate ? (palette[idx % palette.length] ?? color) : color);
      px.style.setProperty("--dx", `${dx.toFixed(1)}px`);
      px.style.setProperty("--dy", `${dy.toFixed(1)}px`);
      px.style.setProperty("--bx", `${x.toFixed(1)}px`);
      px.style.setProperty("--by", `${y.toFixed(1)}px`);
      this.appendTransientBurst(px, 560);
    }
  }

  private spawnRing(x: number, y: number, color: string): void {
    if (!this.stage || this.tierController.getState().resolved === "reduced") return;
    const ring = document.createElement("div");
    ring.className = "voxel-burst";
    ring.dataset.kind = "rings";
    ring.style.setProperty("--c", color);
    ring.style.setProperty("--bx", `${x.toFixed(1)}px`);
    ring.style.setProperty("--by", `${y.toFixed(1)}px`);
    this.appendTransientBurst(ring, 560);
  }

  private spawnClickLaserRay(x1: number, y1: number, x2: number, y2: number, color: string): void {
    if (!this.svgLayer) return;
    const halo = document.createElementNS("http://www.w3.org/2000/svg", "line");
    halo.setAttribute("class", "laser-beam");
    halo.setAttribute("x1", String(x1));
    halo.setAttribute("y1", String(y1));
    halo.setAttribute("x2", String(x2));
    halo.setAttribute("y2", String(y2));
    halo.setAttribute("stroke", color);
    halo.setAttribute("stroke-opacity", "0.45");
    halo.setAttribute("stroke-width", "6");
    halo.setAttribute("stroke-linecap", "round");

    const core = document.createElementNS("http://www.w3.org/2000/svg", "line");
    core.setAttribute("class", "laser-beam");
    core.setAttribute("x1", String(x1));
    core.setAttribute("y1", String(y1));
    core.setAttribute("x2", String(x2));
    core.setAttribute("y2", String(y2));
    core.setAttribute("stroke", "#FFFFFF");
    core.setAttribute("stroke-opacity", "0.92");
    core.setAttribute("stroke-width", "2.1");
    core.setAttribute("stroke-linecap", "round");

    this.svgLayer.append(halo, core);
    this.spawnRing(x2, y2, color);
    const timer = setTimeout(() => {
      this.transientTimers.delete(timer);
      halo.remove();
      core.remove();
    }, 500);
    this.transientTimers.add(timer);
  }

  private spawnHoldChargeRing(x: number, y: number, progress: number, color: string): void {
    if (!this.svgLayer) return;
    const r = 16;
    const circ = 2 * Math.PI * r;
    const circle = document.createElementNS("http://www.w3.org/2000/svg", "circle");
    circle.setAttribute("class", "laser-beam");
    circle.setAttribute("cx", String(x));
    circle.setAttribute("cy", String(y));
    circle.setAttribute("r", String(r));
    circle.setAttribute("fill", "none");
    circle.setAttribute("stroke", color);
    circle.setAttribute("stroke-width", "3");
    circle.setAttribute("stroke-dasharray", `${(circ * progress).toFixed(1)} ${circ.toFixed(1)}`);
    circle.setAttribute("transform", `rotate(-90 ${x} ${y})`);
    this.svgLayer.appendChild(circle);
    const timer = setTimeout(() => {
      this.transientTimers.delete(timer);
      circle.remove();
    }, 520);
    this.transientTimers.add(timer);
  }

  private beginExitCursor(id: string): void {
    const state = this.cursors.get(id);
    if (!state) return;
    if (state.lifecycle !== "exiting") {
      state.lifecycle = "exiting";
      state.exitStartedAt = performance.now();
      state.highlightEl.style.display = "none";
      state.lineEl.style.display = "none";
      if (this.skin.dynamics?.exit_style === "explode_out") {
        this.spawnRing(state.x, state.y, state.color);
        this.spawnVoxelBurst(state.x, state.y, state.color, true);
      }
      this.updateHud();
      this.ensureLoop();
    }
  }

  private renderCustomFxForCursor(
    c: CursorState,
    nowSec: number,
    vfxScale: number,
    tier: ResolvedPerformanceTier,
  ): boolean {
    const bg = c.fxBgSvg;
    const fg = c.fxFgSvg;
    if (vfxScale <= 0.01 || c.lifecycle === "exiting" || tier === "reduced") {
      if (c.fxBgKey !== "" || bg.childElementCount > 0) {
        c.fxBgKey = "";
        c.fxBgNodes = [];
        bg.replaceChildren();
      }
      if (c.fxFgKey !== "" || fg.childElementCount > 0) {
        c.fxFgKey = "";
        c.fxFgNodes = [];
        fg.replaceChildren();
      }
      return false;
    }
    const imp = c.signal?.impression;
    const elements: Array<ReturnType<typeof normalizeCustomElement>> = [];
    if (tier !== "lite" && this.skin.fx_layers?.length) {
      for (const spec of this.skin.fx_layers) {
        if (spec.element && fxLayerMatches(spec, imp, c.mood)) {
          elements.push(normalizeCustomElement(spec.element));
        }
      }
    }
    for (const el of c.customFx) {
      elements.push(el);
    }
    if (elements.length === 0) {
      if (c.fxBgKey !== "" || bg.childElementCount > 0) {
        c.fxBgKey = "";
        c.fxBgNodes = [];
        bg.replaceChildren();
      }
      if (c.fxFgKey !== "" || fg.childElementCount > 0) {
        c.fxFgKey = "";
        c.fxFgNodes = [];
        fg.replaceChildren();
      }
      return false;
    }

    const ns = "http://www.w3.org/2000/svg";
    const bgSpecs: typeof elements = [];
    const fgSpecs: typeof elements = [];
    let bgKey = "";
    let fgKey = "";
    for (const el of elements) {
      const token = `${el.shape}:${Math.max(1, el.count)};`;
      if (el.layer === "background") {
        bgSpecs.push(el);
        bgKey += token;
      } else {
        fgSpecs.push(el);
        fgKey += token;
      }
    }

    const ensureLayerPool = (
      svg: SVGSVGElement,
      specs: typeof elements,
      key: string,
      prevKey: string,
      prevNodes: SVGElement[],
    ): SVGElement[] => {
      if (key === prevKey) return prevNodes;
      if (specs.length === 0) {
        if (svg.childElementCount > 0) svg.replaceChildren();
        return [];
      }
      const frag = document.createDocumentFragment();
      const nodes: SVGElement[] = [];
      for (const el of specs) {
        const count = Math.max(1, el.count);
        if (el.shape === "halo") {
          const glow = document.createElementNS(ns, "circle");
          const ring = document.createElementNS(ns, "circle");
          nodes.push(glow, ring);
          frag.append(glow, ring);
        } else if (el.shape === "ring") {
          const ring = document.createElementNS(ns, "circle");
          nodes.push(ring);
          frag.appendChild(ring);
        } else if (el.shape === "scanline") {
          const line = document.createElementNS(ns, "line");
          nodes.push(line);
          frag.appendChild(line);
        } else if (el.shape === "badge_dot") {
          const dot = document.createElementNS(ns, "circle");
          dot.setAttribute("stroke", "#FFFFFF");
          dot.setAttribute("stroke-width", "1.2");
          nodes.push(dot);
          frag.appendChild(dot);
        } else {
          const tag =
            el.shape === "spark_burst"
              ? "rect"
              : el.shape === "orbiter"
                ? "circle"
                : el.shape === "diamond"
                  ? "polygon"
                  : "path";
          for (let k = 0; k < count; k += 1) {
            const node = document.createElementNS(ns, tag);
            if (tag === "path") node.setAttribute("stroke-linecap", "round");
            nodes.push(node);
            frag.appendChild(node);
          }
        }
      }
      svg.replaceChildren(frag);
      return nodes;
    };

    c.fxBgNodes = ensureLayerPool(bg, bgSpecs, bgKey, c.fxBgKey, c.fxBgNodes);
    c.fxBgKey = bgKey;
    c.fxFgNodes = ensureLayerPool(fg, fgSpecs, fgKey, c.fxFgKey, c.fxFgNodes);
    c.fxFgKey = fgKey;

    const baseUnit = 23 * vfxScale;
    const setAttr = (el: SVGElement, attr: string, value: string) => {
      if (el.getAttribute(attr) !== value) el.setAttribute(attr, value);
    };

    const updateLayerNodes = (specs: typeof elements, nodes: SVGElement[]) => {
      let cursor = 0;
      for (const el of specs) {
        const col = el.color ?? c.color;
        const t = nowSec * el.speed;
        const rad = baseUnit * el.radius_ratio;
        const cx = el.offset[0] * baseUnit;
        const cy = el.offset[1] * baseUnit;
        let mScale = 1.0;
        let mAlpha = 1.0;
        let phase = 0.0;
        if (el.motion === "pulse") {
          const s = 0.5 + 0.5 * Math.sin(t);
          mScale = 0.88 + 0.24 * s;
          mAlpha = 0.55 + 0.45 * s;
          phase = s;
        } else if (el.motion === "orbit") {
          mAlpha = 0.92;
          phase = t;
        } else if (el.motion === "rise") {
          phase = (t * 0.42) % 1;
          mAlpha = Math.max(0, Math.min(1, 1 - phase * 0.82));
        } else if (el.motion === "sweep") {
          phase = (t * 0.48) % 1;
          mAlpha = 0.85;
        } else if (el.motion === "flash") {
          const on = Math.sin(t * 2.5) > 0 ? 1.0 : 0.22;
          mScale = 1.0 + 0.08 * on;
          mAlpha = on;
          phase = on;
        }
        const op = Math.max(0, Math.min(1, el.opacity * mAlpha));
        const count = Math.max(1, el.count);

        if (el.shape === "ring" || el.shape === "halo") {
          if (el.shape === "halo") {
            const glow = nodes[cursor++];
            if (glow) {
              setAttr(glow, "cx", cx.toFixed(1));
              setAttr(glow, "cy", cy.toFixed(1));
              setAttr(glow, "r", (rad * mScale).toFixed(1));
              setAttr(glow, "stroke", col);
              setAttr(glow, "stroke-width", (4.5 * vfxScale).toFixed(1));
              setAttr(glow, "stroke-opacity", (op * 0.32).toFixed(2));
            }
          }
          const ring = nodes[cursor++];
          if (ring) {
            setAttr(ring, "cx", cx.toFixed(1));
            setAttr(ring, "cy", cy.toFixed(1));
            setAttr(ring, "r", (rad * mScale).toFixed(1));
            setAttr(ring, "stroke", col);
            setAttr(ring, "stroke-width", (1.8 * vfxScale).toFixed(1));
            setAttr(ring, "stroke-opacity", op.toFixed(2));
          }
        } else if (el.shape === "scanline") {
          const sweepY =
            el.motion === "sweep" ? (phase * 2 - 1) * rad * 0.72 : Math.sin(t) * rad * 0.65;
          const line = nodes[cursor++];
          if (line) {
            setAttr(line, "x1", (cx - rad * 0.88).toFixed(1));
            setAttr(line, "x2", (cx + rad * 0.88).toFixed(1));
            setAttr(line, "y1", (cy + sweepY).toFixed(1));
            setAttr(line, "y2", (cy + sweepY).toFixed(1));
            setAttr(line, "stroke", col);
            setAttr(line, "stroke-width", (2.0 * vfxScale).toFixed(1));
            setAttr(line, "stroke-opacity", op.toFixed(2));
          }
        } else if (el.shape === "badge_dot") {
          const dot = nodes[cursor++];
          if (dot) {
            setAttr(dot, "cx", cx.toFixed(1));
            setAttr(dot, "cy", cy.toFixed(1));
            setAttr(dot, "r", Math.max(2.5, 5.0 * mScale * vfxScale).toFixed(1));
            setAttr(dot, "fill", col);
            setAttr(dot, "fill-opacity", op.toFixed(2));
          }
        } else {
          for (let k = 0; k < count; k += 1) {
            const node = nodes[cursor++];
            if (!node) continue;
            let px = cx;
            let py = cy;
            let localA = 1.0;
            if (el.shape === "spark_burst") {
              const p = (t * 0.55 + k / count) % 1;
              if (el.motion === "rise") {
                const spread = (k - (count - 1) * 0.5) * 9.0 * vfxScale;
                px = cx + spread + Math.sin(p * Math.PI * 2) * 3.0 * vfxScale;
                py = cy - p * rad * 1.15;
              } else {
                const ang = (k / count) * Math.PI * 2 + 0.3;
                const dist = rad * (0.45 + p * 0.95);
                px = cx + Math.cos(ang) * dist;
                py = cy + Math.sin(ang) * dist;
              }
              localA = Math.max(0, Math.min(1, 1 - p * 0.85));
              const sz = Math.max(1.8 * vfxScale, (5.2 - p * 2.4) * vfxScale);
              setAttr(node, "x", (px - sz * 0.5).toFixed(1));
              setAttr(node, "y", (py - sz * 0.5).toFixed(1));
              setAttr(node, "width", sz.toFixed(1));
              setAttr(node, "height", sz.toFixed(1));
              setAttr(node, "rx", (sz * 0.25).toFixed(1));
              setAttr(node, "fill", col);
              setAttr(node, "fill-opacity", (op * localA).toFixed(2));
              continue;
            }
            if (el.motion === "orbit" || el.shape === "orbiter") {
              const ang = t + (k / count) * Math.PI * 2;
              px = cx + Math.cos(ang) * rad * mScale;
              py = cy + Math.sin(ang) * rad * mScale * 0.86;
            } else if (el.motion === "rise") {
              const p = (t * 0.45 + k / count) % 1;
              px = cx + (k - (count - 1) * 0.5) * 11.0 * vfxScale + Math.sin(p * Math.PI * 2) * 3.0 * vfxScale;
              py = cy - p * rad * 1.35;
              localA = Math.max(0, Math.min(1, 1 - p * 0.85));
            } else {
              const ang = (k / count) * Math.PI * 2 - Math.PI * 0.5;
              px = cx + Math.cos(ang) * rad;
              py = cy + Math.sin(ang) * rad;
            }

            if (el.shape === "orbiter") {
              setAttr(node, "cx", px.toFixed(1));
              setAttr(node, "cy", py.toFixed(1));
              setAttr(node, "r", Math.max(1.8, 3.4 * vfxScale).toFixed(1));
              setAttr(node, "fill", col);
              setAttr(node, "fill-opacity", (op * localA).toFixed(2));
            } else if (el.shape === "diamond") {
              const d = Math.max(2.5, 5.2 * mScale * vfxScale);
              setAttr(
                node,
                "points",
                `${px.toFixed(1)},${(py - d).toFixed(1)} ${(px + d).toFixed(1)},${py.toFixed(1)} ${px.toFixed(1)},${(py + d).toFixed(1)} ${(px - d).toFixed(1)},${py.toFixed(1)}`,
              );
              setAttr(node, "stroke", col);
              setAttr(node, "stroke-width", (1.6 * vfxScale).toFixed(1));
              setAttr(node, "stroke-opacity", (op * localA).toFixed(2));
            } else {
              const s = (5.5 + 2.5 * mScale) * vfxScale;
              setAttr(
                node,
                "d",
                `M${px.toFixed(1)} ${(py - s).toFixed(1)} L${px.toFixed(1)} ${(py + s).toFixed(1)} M${(px - s).toFixed(1)} ${py.toFixed(1)} L${(px + s).toFixed(1)} ${py.toFixed(1)}`,
              );
              setAttr(node, "stroke", col);
              setAttr(node, "stroke-width", (1.6 * vfxScale).toFixed(1));
              setAttr(node, "stroke-opacity", (op * localA).toFixed(2));
            }
          }
        }
      }
    };

    updateLayerNodes(bgSpecs, c.fxBgNodes);
    updateLayerNodes(fgSpecs, c.fxFgNodes);
    return elements.length > 0;
  }

  private removeCursor(id: string): void {
    const state = this.cursors.get(id);
    if (!state) return;
    state.root.remove();
    state.highlightEl.remove();
    state.lineEl.remove();
    this.cursors.delete(id);
  }

  private updateHud(): void {
    this.syncThemeVars();
    let activeCount = 0;
    for (const c of this.cursors.values()) {
      if (c.lifecycle !== "exiting") activeCount += 1;
    }
    if (this.frameBorder) {
      const wantBorder =
        this.dockMode === "island"
          ? this.showFrameBorder && (activeCount > 0 || this.islandState.paired)
          : activeCount > 0 && this.dockMode !== "off";
      this.frameBorder.dataset.visible = wantBorder ? "true" : "false";
    }
    this.updateIsland();
    if (!this.hudBadge) return;
    if (
      activeCount === 0 ||
      this.dockMode === "off" ||
      this.dockMode === "frame" ||
      this.dockMode === "island"
    ) {
      this.hudBadge.style.display = "none";
    } else {
      this.hudBadge.style.display = "flex";
      const label = this.hudBadge.querySelector(".hud-text");
      if (label) {
        label.textContent = this.metricsText
          ? `${this.hudTitle} · ${this.metricsText}`
          : `${this.hudTitle} · ${activeCount} VOXY AGENT${activeCount === 1 ? "" : "S"} · LIVE`;
      }
    }
  }

  private updateIsland(): void {
    if (!this.islandEl) return;
    const isIslandDock = this.dockMode === "island";
    const visible =
      isIslandDock &&
      this.islandMode !== "off" &&
      (this.islandState.paired ||
        this.islandState.paused ||
        this.islandState.progress !== null ||
        (this.islandMode === "always" && this.cursors.size > 0));
    this.islandEl.dataset.visible = visible ? "true" : "false";
    this.islandEl.dataset.tone = this.islandState.paused ? "paused" : this.islandState.tone;
    if (this.islandTextEl) {
      let nextText: string;
      if (this.islandState.paused) {
        nextText = "已暂停 · 真人接管中";
      } else if (this.islandState.statusText) {
        nextText = this.islandState.statusText;
      } else if (this.islandState.origin) {
        let host = this.islandState.origin;
        try {
          host = new URL(this.islandState.origin).host;
        } catch {
          // Keep raw origin when synthetic.
        }
        nextText = `已连接 · ${host}`;
      } else {
        nextText = "DCC-CUA 就绪";
      }
      if (this.lastIslandText !== nextText) {
        this.lastIslandText = nextText;
        this.islandTextEl.textContent = nextText;
      }
    }
    if (this.islandProgWrap && this.islandProgFill) {
      const hasProg = typeof this.islandState.progress === "number";
      const progActive = hasProg ? "true" : "false";
      if (this.lastIslandProgActive !== progActive) {
        this.lastIslandProgActive = progActive;
        this.islandProgWrap.dataset.active = progActive;
      }
      if (hasProg) {
        const ratio = Math.max(0, Math.min(1, this.islandState.progress ?? 0));
        const nextTransform = `scaleX(${ratio.toFixed(3)})`;
        if (this.lastIslandProgTransform !== nextTransform) {
          this.lastIslandProgTransform = nextTransform;
          this.islandProgFill.style.transform = nextTransform;
        }
      }
    }
    if (this.islandPauseBtn) {
      const pausedAttr = this.islandState.paused ? "true" : "false";
      if (this.lastIslandPausedAttr !== pausedAttr) {
        this.lastIslandPausedAttr = pausedAttr;
        this.islandPauseBtn.dataset.active = pausedAttr;
        this.islandPauseBtn.title = this.islandState.paused
          ? "恢复自动操作 (Resume)"
          : "暂停 / 真人接管 (Pause)";
        this.islandPauseBtn.innerHTML = this.islandState.paused
          ? '<svg viewBox="0 0 16 16" width="12" height="12" fill="currentColor"><path d="M4.5 3.2L12.5 8L4.5 12.8Z"/></svg>'
          : '<svg viewBox="0 0 16 16" width="12" height="12" fill="currentColor"><rect x="3.5" y="3" width="3" height="10" rx="1"/><rect x="9.5" y="3" width="3" height="10" rx="1"/></svg>';
      }
    }
  }

  private ensureLoop(): void {
    if (this.wakeTimer !== null) {
      clearTimeout(this.wakeTimer);
      this.wakeTimer = null;
    }
    if (typeof document !== "undefined" && document.hidden) return;
    if (typeof requestAnimationFrame !== "function") return;
    if (this.rafId !== null) return;
    this.lastTick = performance.now();
    this.lastRafAt = this.lastTick;
    const tick = (now: number) => {
      if (typeof document !== "undefined" && document.hidden) {
        this.rafId = null;
        return;
      }
      const rafDeltaMs = now - this.lastRafAt;
      this.lastRafAt = now;
      if (rafDeltaMs > 0) {
        const res = this.tierController.recordFrame(rafDeltaMs);
        if (res.changed) this.syncPerfTierAttr();
      }
      const tierState = this.tierController.getState();
      const tier = tierState.resolved;
      const minIntervalMs = 1000 / tierState.targetFps;
      if (
        !this.needsImmediatePaint &&
        this.lastRenderAt > 0 &&
        now - this.lastRenderAt < minIntervalMs * 0.9 &&
        this.cursors.size > 0
      ) {
        this.rafId = requestAnimationFrame(tick);
        return;
      }
      this.needsImmediatePaint = false;
      this.lastRenderAt = now;

      const dt = Math.min(Math.max((now - this.lastTick) / 1000, 0.001), 0.5);
      this.lastTick = now;
      const omega = Math.max(8, Math.min(48, this.skin.motion?.spring_omega ?? SPRING_OMEGA));
      const idleAnim =
        tier === "reduced" ? "still" : (this.skin.motion?.idle_animation ?? "orbital_hover");
      const hoverAmp = Math.max(0, Math.min(2.5, this.skin.motion?.hover_amp ?? 1.0));
      const hopHeight = Math.max(0, Math.min(2.5, this.skin.motion?.hop_height ?? 1.0));
      const gazeStr = Math.max(0, Math.min(2.0, this.skin.motion?.gaze_strength ?? 1.0));
      const flipSprite = this.skin.sprites?.flip_with_gaze !== false;
      const dynCfg = normalizeDynamicsConfig(this.skin.dynamics);
      const sqMul = tier === "reduced" ? 0 : dynCfg.squash_intensity;
      const expired: string[] = [];

      const adaptive = this.computeAdaptiveScales();
      if (this.stage) {
        const nextFontScale = adaptive.fontScale.toFixed(3);
        if (this.lastFontScaleStr !== nextFontScale) {
          this.lastFontScaleStr = nextFontScale;
          this.stage.style.setProperty("--font-scale", nextFontScale);
        }
      }
      let hudDirty = false;
      let keepAnimating = false;
      let earliestWakeDelayMs = Infinity;

      for (const [id, c] of this.cursors) {
        const xStep = stepCriticallyDampedSpring(c.x, c.tx, c.vx, omega, dt);
        const yStep = stepCriticallyDampedSpring(c.y, c.ty, c.vy, omega, dt);
        c.x = xStep.pos;
        c.y = yStep.pos;
        c.vx = xStep.vel;
        c.vy = yStep.vel;
        if (!xStep.settled || !yStep.settled) keepAnimating = true;

        // Lifecycle state machine: Entering -> Active <-> Waiting -> Completing -> Exiting
        const prevLifecycle = c.lifecycle;
        const idle = now - c.lastEventAt;
        if (c.lifecycle !== "exiting" && idle > c.ttlMs) {
          c.lifecycle = "exiting";
          c.exitStartedAt = now;
          c.highlightEl.style.display = "none";
          c.lineEl.style.display = "none";
          hudDirty = true;
        } else if (c.lifecycle === "entering") {
          if (now - c.enterStartedAt >= ENTER_DURATION_MS) {
            if (c.mood === "happy" || c.signal?.impression === "done") {
              c.lifecycle = "completing";
            } else if (c.signal?.impression === "wait") {
              c.lifecycle = "waiting";
            } else {
              c.lifecycle = "active";
            }
          }
        } else if (c.lifecycle === "active") {
          if (
            idle >= AUTO_WAIT_IDLE_MS &&
            c.mood !== "happy" &&
            c.mood !== "warn" &&
            c.signal?.impression !== "done"
          ) {
            c.lifecycle = "waiting";
          }
        }
        if (c.lifecycle !== prevLifecycle) {
          this.applyVisualSignal(c);
        }

        let lifecycleScale = 1.0;
        let dynScaleX = 1.0;
        let dynScaleY = 1.0;
        let dynOffsetX = 0;
        let lifecycleOpacity = 1.0;
        let lifecycleY = 0;
        if (c.lifecycle === "entering") {
          keepAnimating = true;
          const u = Math.min(1, Math.max(0, (now - c.enterStartedAt) / ENTER_DURATION_MS));
          const overshoot = 1 - Math.exp(-8.5 * u) * Math.cos(u * 10.5);
          lifecycleScale = 0.30 + 0.70 * overshoot;
          lifecycleOpacity = Math.min(1, u / 0.35);
          if (dynCfg.enter_style === "none" || tier === "reduced") {
            lifecycleScale = 1.0;
          } else if (dynCfg.enter_style === "pop_in") {
            dynScaleX = 1 + 0.16 * sqMul * (1 - u);
            dynScaleY = 1 - 0.14 * sqMul * (1 - u);
          } else if (dynCfg.enter_style === "portal_warp") {
            dynScaleX = 1 + 0.36 * sqMul * (1 - u);
            dynScaleY = 1 - 0.24 * sqMul * (1 - u);
            dynOffsetX = -(1 - u) * (1 - u) * 28;
          } else if (dynCfg.enter_style === "liquify_rise") {
            const p = 1 - u;
            dynScaleX = 1 + 0.65 * sqMul * p;
            dynScaleY = 1 - 0.42 * sqMul * p;
            lifecycleY = p * 12;
          } else if (u < 0.44) {
            const d = 1 - u / 0.44;
            lifecycleY = -d * d * 34;
            dynScaleX = 1 - 0.20 * sqMul;
            dynScaleY = 1 + 0.26 * sqMul;
          } else {
            const b = (u - 0.44) / 0.56;
            const land = Math.exp(-b * 5.2) * Math.cos(b * 9.5);
            dynScaleX = 1 + 0.34 * sqMul * land;
            dynScaleY = 1 - 0.28 * sqMul * land;
            lifecycleY = -Math.sin(b * Math.PI) * (1 - b) * 10;
          }
        } else if (c.lifecycle === "exiting") {
          keepAnimating = true;
          const exitStart = c.exitStartedAt ?? now;
          const u = Math.min(1, Math.max(0, (now - exitStart) / EXIT_DURATION_MS));
          if (dynCfg.exit_style === "none" || tier === "reduced") {
            lifecycleOpacity = Math.max(0, 1 - u);
          } else if (dynCfg.exit_style === "shrink_fade") {
            lifecycleScale = 1 - 0.65 * u * u;
            lifecycleOpacity = Math.max(0, 1 - u * u);
          } else if (dynCfg.exit_style === "melt_away") {
            dynScaleX = 1 + 0.72 * sqMul * u;
            dynScaleY = Math.max(0.25, 1 - 0.62 * sqMul * u);
            lifecycleY = u * 16;
            lifecycleOpacity = Math.max(0, 1 - u * u);
          } else if (u < 0.30) {
            const crouch = u / 0.30;
            lifecycleScale = 1.0 + crouch * 0.06;
            dynScaleX = 1 + 0.30 * sqMul * crouch;
            dynScaleY = 1 - 0.28 * sqMul * crouch;
            lifecycleY = crouch * 7;
            lifecycleOpacity = 1.0;
          } else {
            const v = (u - 0.30) / 0.70;
            lifecycleScale = 1.06 * (1 - v * v) + 0.14 * (v * v);
            dynScaleX = Math.max(0.35, 1 - 0.48 * sqMul);
            dynScaleY = 1 + 0.65 * sqMul;
            lifecycleOpacity = Math.max(0, 1 - v * v);
            lifecycleY = -v * v * 40;
          }
        } else if (c.lifecycle === "waiting" && (tier === "full" || tier === "balanced")) {
          keepAnimating = true;
          lifecycleScale = 1.0 + Math.sin(now * 0.0036) * 0.038;
          lifecycleOpacity = 0.92 + 0.08 * Math.cos(now * 0.0036);
          lifecycleY = Math.sin(now * 0.0036) * 2.6;
        } else if (c.lifecycle === "completing" && c.celebrateStartedAt !== null) {
          const ct = Math.max(0, (now - c.celebrateStartedAt) / 1000);
          if (ct < 2.2) {
            keepAnimating = true;
            const hop = Math.abs(Math.sin(ct * 7.5)) * Math.exp(-ct * 1.35) * hopHeight;
            lifecycleY = -hop * 11;
            lifecycleScale = 1.0 + hop * 0.09;
          }
        }
        const impNow = c.signal?.impression;
        if (impNow === "liquify" && tier !== "reduced") {
          dynScaleX *= 1.58 + Math.sin(now * 0.005) * 0.06;
          dynScaleY *= 0.56 - Math.sin(now * 0.005) * 0.04;
          lifecycleY += 9;
          if (tier === "full" || tier === "balanced") keepAnimating = true;
        } else if (impNow === "permission") {
          const age = Math.max(0, (now - c.lastEventAt) / 850);
          if (age < 1) {
            keepAnimating = true;
            dynOffsetX += Math.sin(age * 36) * 10 * dynCfg.recoil_intensity * (1 - age) * (1 - age);
          }
        } else if (impNow === "glitch" && tier !== "reduced") {
          const step = Math.floor(now / 36);
          dynOffsetX += Math.sin(step * 17.3) * 4;
          lifecycleY += Math.cos(step * 31.7) * 2;
          if (tier === "full" || tier === "balanced") keepAnimating = true;
        }
        const fxActive = this.renderCustomFxForCursor(c, now / 1000, dynCfg.vfx_scale, tier);
        if (fxActive && (tier === "full" || tier === "balanced")) {
          keepAnimating = true;
        }

        // Only show minimal wait-dots on custom PNG sprites that lack SVG sleepy eyes & atlas wait rows
        const needsSpriteWaitCue = c.lifecycle === "waiting" && !c.eyesGroup && !c.atlasEl;
        const nextWaitDots = needsSpriteWaitCue ? "true" : "false";
        if (c.lastWaitDotsActive !== nextWaitDots) {
          c.lastWaitDotsActive = nextWaitDots;
          c.waitDotsEl.dataset.active = nextWaitDots;
        }
        if (
          c.lifecycle === "waiting" &&
          !c.auraEl.dataset.mode &&
          this.skin.effects?.aura_style !== "none"
        ) {
          c.auraEl.dataset.mode = "wait";
        }

        // Smooth live SubD corner morphing + dynamic sizing + 1K/2K/4K adaptive scaling
        const goalRx = targetSubdRx(c.signal, c.mood);
        const morphAlpha = Math.min(dt * 10, 1);
        c.subdRx += (goalRx - c.subdRx) * morphAlpha;
        c.radius += (c.targetRadius - c.radius) * morphAlpha;
        if (Math.abs(goalRx - c.subdRx) < 0.04) c.subdRx = goalRx;
        else keepAnimating = true;
        if (Math.abs(c.targetRadius - c.radius) < 0.08) c.radius = c.targetRadius;
        else keepAnimating = true;

        const scaleFactor = Math.max(
          0.12,
          Math.min(2.8, (c.radius / 26.5) * adaptive.cursorScale * lifecycleScale),
        );
        let hoverX = 0;
        let hoverY = 0;
        if (
          idleAnim !== "still" &&
          c.lifecycle !== "exiting" &&
          (tier === "full" || tier === "balanced")
        ) {
          keepAnimating = true;
          if (c.mood === "idle" || c.lifecycle === "waiting") {
            if (idleAnim === "figure8_float") {
              hoverX = Math.sin(now * 0.0026) * 5.2 * hoverAmp;
              hoverY = Math.sin(now * 0.0052) * 3.2 * hoverAmp;
            } else if (idleAnim === "bouncy_hop") {
              hoverY = -Math.abs(Math.sin(now * 0.0042)) * 8.5 * hopHeight;
            } else if (idleAnim === "gentle_bob") {
              hoverY = Math.sin(now * 0.0022) * 3.0 * hoverAmp;
            } else {
              hoverX = Math.cos(now * 0.0014) * 1.8 * hoverAmp;
              hoverY = Math.sin(now * 0.0045) * 4.0 * hoverAmp;
            }
          } else {
            hoverY = Math.sin(now * 0.004) * 1.6 * hoverAmp;
          }
        }
        const nextWrapTransform = `translate(calc(-50% + ${(hoverX + dynOffsetX).toFixed(1)}px), calc(-50% + ${(hoverY + lifecycleY).toFixed(1)}px)) scale(${(scaleFactor * dynScaleX).toFixed(3)}, ${(scaleFactor * dynScaleY).toFixed(3)})`;
        if (c.lastWrapTransform !== nextWrapTransform) {
          c.lastWrapTransform = nextWrapTransform;
          c.wrapEl.style.transform = nextWrapTransform;
        }
        const nextRx = c.subdRx.toFixed(2);
        if (c.lastSubdRx !== nextRx) {
          c.lastSubdRx = nextRx;
          if (c.bodyRect) c.bodyRect.setAttribute("rx", nextRx);
          if (c.sideRect) c.sideRect.setAttribute("rx", nextRx);
        }

        let gLx = 0;
        let gLy = 0;
        if (c.lookAt) {
          const ddx = c.lookAt[0] - c.x;
          const ddy = c.lookAt[1] - c.y;
          const len = Math.hypot(ddx, ddy);
          if (len > 4) {
            gLx = ddx / len;
            gLy = ddy / len;
          }
        } else {
          const spd = Math.hypot(c.vx, c.vy);
          if (spd > 18) {
            gLx = c.vx / spd;
            gLy = c.vy / spd;
          }
        }
        const gazeAlpha = Math.min(dt * 14, 1);
        c.lookDx += (gLx - c.lookDx) * gazeAlpha;
        c.lookDy += (gLy - c.lookDy) * gazeAlpha;
        if (Math.abs(gLx - c.lookDx) < 0.01) c.lookDx = gLx;
        else keepAnimating = true;
        if (Math.abs(gLy - c.lookDy) < 0.01) c.lookDy = gLy;
        else keepAnimating = true;

        if (c.spriteImg && flipSprite) {
          const nextSpriteT = c.lookDx < -0.22 ? "scaleX(-1)" : "scaleX(1)";
          if (c.lastSpriteTransform !== nextSpriteT) {
            c.lastSpriteTransform = nextSpriteT;
            c.spriteImg.style.transform = nextSpriteT;
          }
        }
        if (c.atlasEl && this.skin.sprite_atlas) {
          const atlas = this.skin.sprite_atlas;
          const cols = Math.max(1, Math.min(32, atlas.cols ?? 8));
          const rows = Math.max(1, Math.min(32, atlas.rows ?? (atlas.format === "codex_v2" ? 11 : 9)));
          const fps = Math.max(1, Math.min(30, atlas.fps ?? 9));
          const spd = Math.hypot(c.vx, c.vy);
          let row = 0;
          let col = 0;
          let flip = false;
          const hasLookRows = (atlas.format === "codex_v2" && rows >= 11) || Boolean(atlas.states?.look_a && atlas.states?.look_b);
          if ((spd > 28 && Math.abs(c.vx) >= Math.abs(c.vy) * 0.45) || spd > 48) {
            const facingRight = Math.abs(c.vx) > 4 ? c.vx >= 0 : c.lookDx >= 0;
            const [rIdx, frames] = atlasRowForState(atlas, facingRight ? "move_right" : "move_left");
            row = rIdx;
            col = Math.floor((now / 1000) * fps) % frames;
            keepAnimating = true;
          } else if (c.lookAt && (c.mood === "look" || c.mood === "work") && hasLookRows && Math.hypot(c.lookDx, c.lookDy) > 0.25) {
            let ang = Math.atan2(c.lookDx, -c.lookDy);
            if (ang < 0) ang += Math.PI * 2;
            const sector = Math.round((ang / (Math.PI * 2)) * 16) % 16;
            const [rIdx, frames] = atlasRowForState(atlas, sector < 8 ? "look_a" : "look_b");
            row = rIdx;
            col = (sector < 8 ? sector : sector - 8) % frames;
          } else {
            const imp = c.signal?.impression;
            const vl = c.verb.toLowerCase();
            const isWaitVerb = vl.includes("wait") || vl.includes("pause") || vl.includes("confirm") || vl.includes("think");
            const isWaveVerb = vl.includes("wave") || vl.includes("hello") || vl.includes("greet") || vl.includes("swap");
            const isReviewVerb = vl.includes("review") || vl.includes("inspect") || vl.includes("audit") || vl.includes("scan");
            const stateKey =
              c.mood === "warn" || imp === "warn"
                ? "warn"
                : c.mood === "happy" || imp === "done" || c.lifecycle === "completing"
                  ? "happy"
                  : imp === "wait" || c.lifecycle === "waiting" || (c.mood === "idle" && isWaitVerb)
                    ? "wait"
                    : c.mood === "shy" || isWaveVerb
                      ? "wave"
                      : c.mood === "look" || imp === "extract" || isReviewVerb
                        ? "review"
                        : c.mood === "work" || (imp && imp !== "idle" && imp !== "pointer")
                          ? "work"
                          : "idle";
            const [rIdx, frames] = atlasRowForState(atlas, stateKey);
            row = rIdx;
            col = tier === "reduced" ? 0 : Math.floor((now / 1000) * fps) % frames;
            if (frames > 1 && (tier === "full" || tier === "balanced")) keepAnimating = true;
            flip = !hasLookRows && (stateKey === "review" || stateKey === "work") && Boolean(c.lookAt) && c.lookDx < -0.35;
          }
          const bx = cols > 1 ? (col / (cols - 1)) * 100 : 0;
          const by = rows > 1 ? (row / (rows - 1)) * 100 : 0;
          const nextAtlasBg = `${bx.toFixed(2)}% ${by.toFixed(2)}%`;
          const nextAtlasT = flip ? "scaleX(-1)" : "scaleX(1)";
          if (c.lastAtlasBgPos !== nextAtlasBg) {
            c.lastAtlasBgPos = nextAtlasBg;
            c.atlasEl.style.backgroundPosition = nextAtlasBg;
          }
          if (c.lastAtlasTransform !== nextAtlasT) {
            c.lastAtlasTransform = nextAtlasT;
            c.atlasEl.style.transform = nextAtlasT;
          }
        }
        const isDango = this.skin.body_shape === "fold_dango";
        const maxTotalX = isDango ? 0.14 : this.skin.body_shape === "diamond_prism" ? 2.4 : 4.2;
        const maxTotalY = isDango ? 0.10 : this.skin.body_shape === "diamond_prism" ? 1.8 : 2.8;
        const gazeUnitX = isDango ? c.lookDx * 0.11 * gazeStr : c.lookDx * 3.4 * gazeStr;
        const gazeUnitY = isDango ? c.lookDy * 0.08 * gazeStr : c.lookDy * 2.6 * gazeStr;
        const totalGazeX = Math.max(-maxTotalX, Math.min(maxTotalX, gazeUnitX));
        const totalGazeY = Math.max(-maxTotalY, Math.min(maxTotalY, gazeUnitY));
        if (c.eyesGroup) {
          const nextEyeT = `translate(${(totalGazeX * 0.55).toFixed(3)}, ${(totalGazeY * 0.55).toFixed(3)})`;
          if (c.lastEyeTransform !== nextEyeT) {
            c.lastEyeTransform = nextEyeT;
            c.eyesGroup.setAttribute("transform", nextEyeT);
          }
        }
        if (c.pupilsGroup) {
          const nextPupilT = `translate(${(totalGazeX * 0.45).toFixed(3)}, ${(totalGazeY * 0.45).toFixed(3)})`;
          if (c.lastPupilTransform !== nextPupilT) {
            c.lastPupilTransform = nextPupilT;
            c.pupilsGroup.setAttribute("transform", nextPupilT);
          }
        }
        // Detached white paw reach + contact tap cue for Fold Dango!
        if (isDango && c.pawLeftEl && c.pawRightEl) {
          const tapElapsed = now - c.tapAt;
          const tapActive = !this.humanYieldActive && tapElapsed >= 0 && tapElapsed < 360;
          if (tapActive) keepAnimating = true;
          const reach = tapActive ? Math.sin((tapElapsed / 360) * Math.PI) : 0;
          const reachRight = c.lookDx >= 0;
          const rx = (reachRight ? 1.12 + reach * 0.42 * Math.max(0.25, c.lookDx) : 1.12).toFixed(3);
          const ry = (reachRight ? 0.48 + reach * (0.36 * c.lookDy - 0.12) : 0.48).toFixed(3);
          const lx = (!reachRight ? -1.12 + reach * 0.42 * Math.min(-0.25, c.lookDx) : -1.12).toFixed(3);
          const ly = (!reachRight ? 0.48 + reach * (0.36 * c.lookDy - 0.12) : 0.48).toFixed(3);
          if (c.lastPawRx !== rx) {
            c.lastPawRx = rx;
            c.pawRightEl.setAttribute("cx", rx);
          }
          if (c.lastPawRy !== ry) {
            c.lastPawRy = ry;
            c.pawRightEl.setAttribute("cy", ry);
          }
          if (c.lastPawLx !== lx) {
            c.lastPawLx = lx;
            c.pawLeftEl.setAttribute("cx", lx);
          }
          if (c.lastPawLy !== ly) {
            c.lastPawLy = ly;
            c.pawLeftEl.setAttribute("cy", ly);
          }
        }

        const sigTag = formatSignalBadge(c.signal, this.skin);
        const verbPart = c.verb && sigTag && c.verb.toLowerCase() !== sigTag.toLowerCase()
          ? `${c.verb} [${sigTag}]`
          : c.verb || sigTag;

        if (c.progress !== null) {
          c.displayProgress += (c.progress - c.displayProgress) * Math.min(dt * 12, 1);
          if (Math.abs(c.progress - c.displayProgress) < 0.004) c.displayProgress = c.progress;
          else keepAnimating = true;
          const pct = Math.round(c.displayProgress * 100);
          const nextPill = verbPart ? `${c.name} · ${verbPart} ${pct}%` : `${c.name} · ${pct}%`;
          if (c.lastPillText !== nextPill) {
            c.lastPillText = nextPill;
            c.pillText.textContent = nextPill;
          }
          if (c.lastProgressDisplay !== "block") {
            c.lastProgressDisplay = "block";
            c.progressBar.style.display = "block";
          }
          const nextProgT = `scaleX(${c.displayProgress.toFixed(3)})`;
          if (c.lastProgressTransform !== nextProgT) {
            c.lastProgressTransform = nextProgT;
            c.progressFill.style.transform = nextProgT;
          }
        } else {
          const nextPill = verbPart ? `${c.name} · ${verbPart}` : c.name;
          if (c.lastPillText !== nextPill) {
            c.lastPillText = nextPill;
            c.pillText.textContent = nextPill;
          }
          if (c.lastProgressDisplay !== "none") {
            c.lastProgressDisplay = "none";
            c.progressBar.style.display = "none";
          }
        }

        const detailAge = (now - c.detailAt) / 1000;
        if (c.detail && detailAge < 3.0) {
          keepAnimating = true;
          if (c.lastDetailDisplay !== "block") {
            c.lastDetailDisplay = "block";
            c.detailEl.style.display = "block";
          }
          if (c.lastDetailText !== c.detail) {
            c.lastDetailText = c.detail;
            c.detailEl.textContent = c.detail;
          }
          const nextDetailOp = (detailAge <= 2.4 ? 1 : Math.max(0, 1 - (detailAge - 2.4) / 0.6)).toFixed(2);
          if (c.lastDetailOpacity !== nextDetailOp) {
            c.lastDetailOpacity = nextDetailOp;
            c.detailEl.style.opacity = nextDetailOp;
          }
        } else if (c.lastDetailDisplay !== "none") {
          c.lastDetailDisplay = "none";
          c.detailEl.style.display = "none";
        }

        const tilt = Math.max(-14, Math.min(14, c.vx * 0.015));
        const nextOpacity = lifecycleOpacity.toFixed(3);
        const nextRootT = `translate3d(${c.x.toFixed(1)}px, ${c.y.toFixed(1)}px, 0) rotate(${tilt.toFixed(1)}deg)`;
        if (c.lastRootOpacity !== nextOpacity) {
          c.lastRootOpacity = nextOpacity;
          c.root.style.opacity = nextOpacity;
        }
        if (c.lastRootTransform !== nextRootT) {
          c.lastRootTransform = nextRootT;
          c.root.style.transform = nextRootT;
        }
        if (c.lineEl.style.display !== "none") {
          const sx = c.x.toFixed(1);
          const sy = c.y.toFixed(1);
          if (c.lastLineX2 !== sx) {
            c.lastLineX2 = sx;
            c.lineEl.setAttribute("x2", sx);
          }
          if (c.lastLineY2 !== sy) {
            c.lastLineY2 = sy;
            c.lineEl.setAttribute("y2", sy);
          }
        }
        if (c.lifecycle === "exiting" && lifecycleOpacity <= 0.005) {
          expired.push(id);
        } else if (c.lifecycle !== "exiting") {
          const ttlRemaining = Math.max(50, c.lastEventAt + c.ttlMs - now + 16);
          earliestWakeDelayMs = Math.min(earliestWakeDelayMs, ttlRemaining);
          if (
            c.lifecycle === "active" &&
            c.mood !== "happy" &&
            c.mood !== "warn" &&
            c.signal?.impression !== "done"
          ) {
            const waitRemaining = Math.max(50, c.lastEventAt + AUTO_WAIT_IDLE_MS - now + 16);
            earliestWakeDelayMs = Math.min(earliestWakeDelayMs, waitRemaining);
          }
        }
      }

      for (const id of expired) this.removeCursor(id);
      if (expired.length > 0 || hudDirty) this.updateHud();

      if (this.cursors.size > 0 && keepAnimating) {
        this.rafId = requestAnimationFrame(tick);
      } else {
        this.rafId = null;
        if (this.cursors.size > 0 && Number.isFinite(earliestWakeDelayMs)) {
          this.wakeTimer = setTimeout(() => {
            this.wakeTimer = null;
            if (this.cursors.size > 0) {
              this.requestRepaintIfDue(performance.now());
              this.ensureLoop();
            }
          }, earliestWakeDelayMs);
        }
      }
    };
    this.rafId = requestAnimationFrame(tick);
  }
}
