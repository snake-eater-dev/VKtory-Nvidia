//! Static page definitions, setting metadata, and 3-line descriptions for the F1 Vulkan Settings Menu.

use super::settings::{
    SEC_GRAPHS, SEC_MEMORY, SEC_SYSTEM, SEC_TIMING, SEC_VULKAN,
};

/// Tabs along the top of the F1 Settings Menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Picture = 0,
    Vulkan = 1,
    Display = 2,
    StatsPanel = 3,
    Controls = 4,
    Tools = 5,
    Advanced = 6,
}

impl Page {
    pub const ALL: [Page; 7] = [
        Page::Picture,
        Page::Vulkan,
        Page::Display,
        Page::StatsPanel,
        Page::Controls,
        Page::Tools,
        Page::Advanced,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Page::Picture => "PICTURE",
            Page::Vulkan => "VULKAN / PERF",
            Page::Display => "DISPLAY & HUD",
            Page::StatsPanel => "STATS PANEL",
            Page::Controls => "CONTROLS",
            Page::Tools => "TOOLS",
            Page::Advanced => "ADVANCED",
        }
    }
}

/// How an item behaves when activated or cycled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ItemKind {
    Preset,
    OptionList,
    AdapterPicker,
    PanelSection(u8),
    BindRow(usize),
    Action(u8),
}

/// Special action IDs on the TOOLS page.
pub const ACT_PRELOAD_SHADERS: u8 = 1;
pub const ACT_CLEAR_CACHE: u8 = 2;
pub const ACT_EXPORT_SAVE: u8 = 3;
pub const ACT_IMPORT_SAVE: u8 = 4;
pub const ACT_RESET_DEFAULTS: u8 = 5;
pub const ACT_RESTART_NOW: u8 = 6;
pub const ACT_CLOSE_NOW: u8 = 7;

/// Metadata for a single row in the F1 menu.
#[derive(Clone, Copy)]
pub struct MenuItem {
    pub label: &'static str,
    pub env_key: &'static str,
    pub default_val: &'static str,
    pub options: &'static [(&'static str, &'static str)],
    pub live: bool,
    pub kind: ItemKind,
    pub desc: [&'static str; 3],
}

const OPT_ON_OFF_DEF_OFF: &[(&str, &str)] = &[("0", "OFF"), ("1", "ON")];
const OPT_ON_OFF_DEF_ON: &[(&str, &str)] = &[("1", "ON"), ("0", "OFF")];

static PICTURE_ITEMS: &[MenuItem] = &[
    MenuItem {
        label: "GRAPHICS PRESET",
        env_key: "",
        default_val: "CUSTOM",
        options: &[],
        live: false,
        kind: ItemKind::Preset,
        desc: [
            "Quick-apply a tested console profile, resolution target, FPS cap,",
            "and Vulkan recording configuration in one click.",
            "Switching individual options afterwards keeps your custom mix.",
        ],
    },
    MenuItem {
        label: "CONSOLE PROFILE",
        env_key: "VICTORY_MENU_CONSOLE",
        default_val: "series-x",
        options: &[("series-x", "XBOX SERIES X"), ("series-s", "XBOX SERIES S")],
        live: false,
        kind: ItemKind::OptionList,
        desc: [
            "Selects whether the title sees Series X or Series S memory budgets",
            "and internal rendering presets. Series S cuts shadow & LOD costs.",
            "Takes effect after restarting the game.",
        ],
    },
    MenuItem {
        label: "RENDER RESOLUTION",
        env_key: "VICTORY_MENU_RES",
        default_val: "native",
        options: &[
            ("native", "NATIVE / AUTO"),
            ("720p", "1280 x 720 (720P)"),
            ("1080p", "1920 x 1080 (1080P)"),
            ("1440p", "2560 x 1440 (1440P)"),
            ("4k", "3840 x 2160 (4K)"),
        ],
        live: false,
        kind: ItemKind::OptionList,
        desc: [
            "Target internal render scale patched at startup before display",
            "buffers allocate. Lowering resolution reduces GPU frame time & VRAM.",
            "Takes effect after restarting the game.",
        ],
    },
    MenuItem {
        label: "FRAME RATE CAP",
        env_key: "VICTORY_MENU_FPS",
        default_val: "60",
        options: &[("none", "NONE (UNCAPPED)"), ("120", "120 FPS"), ("60", "60 FPS"), ("30", "30 FPS")],
        live: true,
        kind: ItemKind::OptionList,
        desc: [
            "Paces the title clock immediately with zero restart needed.",
            "60 FPS gives steady frame times; NONE lets Vulkan run as fast",
            "as your GPU & CPU recording threads can push frames.",
        ],
    },
    MenuItem {
        label: "SHADOW LIFT",
        env_key: "VICTORY_SHADOW_LIFT",
        default_val: "0",
        options: &[("0", "0% (OFF)"), ("15", "15%"), ("30", "30%"), ("50", "50%"), ("75", "75%"), ("100", "100% (MAX)")],
        live: true,
        kind: ItemKind::OptionList,
        desc: [
            "Lifts crushed near-black shadows in the Vulkan present compute",
            "shader without washing out highlights or midtones.",
            "Applies live every frame cleanly in linear-encoded display space.",
        ],
    },
    MenuItem {
        label: "SKIP INTRO MOVIES",
        env_key: "VICTORY_SKIP_MOVIES",
        default_val: "0",
        options: OPT_ON_OFF_DEF_OFF,
        live: false,
        kind: ItemKind::OptionList,
        desc: [
            "Skips publisher and intro Bink videos at launch so the title boots",
            "straight toward menus and saves.",
            "Takes effect on next launch.",
        ],
    },
];

static VULKAN_ITEMS: &[MenuItem] = &[
    MenuItem {
        label: "GPU ADAPTER",
        env_key: "VICTORY_ADAPTER",
        default_val: "",
        options: &[],
        live: false,
        kind: ItemKind::AdapterPicker,
        desc: [
            "Picks which Vulkan physical device runs the renderer on launch.",
            "AUTO prefers the discrete NVIDIA/AMD GPU over integrated graphics.",
            "Takes effect after restarting the game.",
        ],
    },
    MenuItem {
        label: "PRESENT MODE",
        env_key: "VKB_PRESENT_MODE",
        default_val: "auto",
        options: &[
            ("auto", "AUTO (LOW LATENCY)"),
            ("immediate", "IMMEDIATE (TEAR / FASTEST)"),
            ("mailbox", "MAILBOX (FAST VSYNC)"),
            ("fifo", "FIFO (VSYNC)"),
        ],
        live: true,
        kind: ItemKind::OptionList,
        desc: [
            "Rebuilds the Vulkan swapchain live with zero restart.",
            "IMMEDIATE drops latency to minimum; MAILBOX eliminates tearing;",
            "FIFO locks swaps strictly to monitor refresh.",
        ],
    },
    MenuItem {
        label: "RECORDING THREADS",
        env_key: "VKB_REC_THREADS",
        default_val: "3",
        options: &[("1", "1"), ("2", "2"), ("3", "3"), ("4", "4"), ("6", "6"), ("8", "8")],
        live: true,
        kind: ItemKind::OptionList,
        desc: [
            "Worker threads recording console command lists into Vulkan buffers.",
            "Watch RECORD BUSY in F3: 3-4 threads works well on 6-8 core CPUs.",
            "Applies live immediately via vkback runtime switches.",
        ],
    },
    MenuItem {
        label: "POOL TRIM INTERVAL",
        env_key: "VKB_POOL_TRIM_MS",
        default_val: "1000",
        options: &[("0", "0 MS (EVERY RETIRE)"), ("250", "250 MS"), ("500", "500 MS"), ("1000", "1000 MS"), ("2500", "2500 MS")],
        live: true,
        kind: ItemKind::OptionList,
        desc: [
            "Interval between Vulkan command-pool memory trims under load.",
            "1000 ms avoids frequent driver overhead while keeping memory tidy.",
            "Applies live immediately via vkback runtime switches.",
        ],
    },
    MenuItem {
        label: "VRAM BUDGET CAP",
        env_key: "VICTORY_VRAM_BUDGET_MB",
        default_val: "",
        options: &[
            ("", "AUTO (DRIVER)"),
            ("4096", "4096 MB"),
            ("6144", "6144 MB"),
            ("7168", "7168 MB"),
            ("8192", "8192 MB"),
            ("12288", "12288 MB"),
        ],
        live: false,
        kind: ItemKind::OptionList,
        desc: [
            "Caps the device-local VRAM budget seen by vkback texture residency.",
            "Set 6144-7168 MB on 8 GB cards to keep spare headroom for swapchain.",
            "Takes effect on next launch.",
        ],
    },
    MenuItem {
        label: "FRAME INTERVAL DRAWS",
        env_key: "VICTORY_FRAME_INTERVAL_DRAWS",
        default_val: "0",
        options: &[("0", "ALL FRAMES"), ("100", "100 DRAWS"), ("250", "250 DRAWS"), ("500", "500 DRAWS (WORLD ONLY)")],
        live: false,
        kind: ItemKind::OptionList,
        desc: [
            "Only applies your FPS cap on frames with at least N draw calls,",
            "keeping menus and intro videos smooth at console pacing.",
            "Takes effect on next launch.",
        ],
    },
    MenuItem {
        label: "KEEP RAM FLOOR",
        env_key: "VICTORY_KEEP_RAM_GB",
        default_val: "0",
        options: &[("0", "OFF"), ("4", "4 GB"), ("8", "8 GB"), ("12", "12 GB"), ("16", "16 GB")],
        live: false,
        kind: ItemKind::OptionList,
        desc: [
            "Requests a Windows minimum working-set floor in system RAM to",
            "reduce OS paging under heavy open-world texture streaming.",
            "Takes effect on next launch.",
        ],
    },
    MenuItem {
        label: "SHADER CACHE AGE LIMIT",
        env_key: "VICTORY_SHADER_CACHE_DAYS",
        default_val: "0",
        options: &[("0", "KEEP FOREVER"), ("7", "7 DAYS"), ("14", "14 DAYS"), ("30", "30 DAYS"), ("90", "90 DAYS")],
        live: false,
        kind: ItemKind::OptionList,
        desc: [
            "Automatically prunes translated shader cache files unused for more",
            "than N days at startup to reclaim disk space safely.",
            "Checked once during startup.",
        ],
    },
    MenuItem {
        label: "LEAVE OUT PASSES",
        env_key: "VICTORY_LEAVE_OUT",
        default_val: "",
        options: &[("", "NONE (FULL RENDER)"), ("clear", "CLEAR EXISTING")],
        live: false,
        kind: ItemKind::OptionList,
        desc: [
            "Bridges VICTORY_LEAVE_OUT shader/pipeline skip hashes to vkback.",
            "Useful only for isolating a broken shader hash during debugging.",
            "Takes effect on next launch.",
        ],
    },
];

static DISPLAY_ITEMS: &[MenuItem] = &[
    MenuItem {
        label: "DISPLAY MODE",
        env_key: "VICTORY_DISPLAY",
        default_val: "",
        options: &[("", "BORDERLESS (DEFAULT)"), ("fullscreen", "FULLSCREEN"), ("windowed", "WINDOWED")],
        live: false,
        kind: ItemKind::OptionList,
        desc: [
            "Controls window style at startup (borderless fullscreen vs framed",
            "window). You can also toggle borderless anytime with Alt+Enter.",
            "Takes effect on next launch.",
        ],
    },
    MenuItem {
        label: "FULLSCREEN ASPECT",
        env_key: "VICTORY_FULLSCREEN",
        default_val: "keep",
        options: &[("keep", "LETTERBOX (KEEP ASPECT)"), ("fill", "FILL SCREEN"), ("stretch", "STRETCH")],
        live: false,
        kind: ItemKind::OptionList,
        desc: [
            "Determines how non-16:9 displays handle letterboxing.",
            "KEEP preserves exact 16:9 proportions; FILL/STRETCH fills ultrawides.",
            "Takes effect on next launch.",
        ],
    },
    MenuItem {
        label: "TOP-LEFT FPS PILL",
        env_key: "VICTORY_FPS_LINE",
        default_val: "0",
        options: OPT_ON_OFF_DEF_OFF,
        live: true,
        kind: ItemKind::OptionList,
        desc: [
            "Shows a compact Vice City FPS, frame time, and GPU busy pill in",
            "the top-left corner without taking up screen space.",
            "Toggles live immediately inside Vulkan.",
        ],
    },
    MenuItem {
        label: "BOTTLENECK ADVISOR (F2)",
        env_key: "VICTORY_ADVISOR",
        default_val: "0",
        options: OPT_ON_OFF_DEF_OFF,
        live: true,
        kind: ItemKind::OptionList,
        desc: [
            "Analyzes Vulkan GPU time, command recording, shader compilation,",
            "and VRAM/GTT headroom live, highlighting what limits frame rate.",
            "Also toggleable anytime with F2.",
        ],
    },
    MenuItem {
        label: "STATS PANEL (F3)",
        env_key: "VICTORY_PANEL",
        default_val: "0",
        options: OPT_ON_OFF_DEF_OFF,
        live: true,
        kind: ItemKind::OptionList,
        desc: [
            "Displays the full real-time Vulkan telemetry card and 2-minute",
            "sparkline graphs (FPS, CPU, RAM, VRAM/GTT) in the top-right corner.",
            "Also toggleable anytime with F3.",
        ],
    },
    MenuItem {
        label: "OVERLAY SEE-THROUGH",
        env_key: "VICTORY_OVERLAY_OPACITY",
        default_val: "25",
        options: &[("0", "0% (SOLID)"), ("25", "25%"), ("50", "50%"), ("75", "75%")],
        live: true,
        kind: ItemKind::OptionList,
        desc: [
            "Adjusts glass transparency of the F1 menu, F2 advisor, and F3 panel",
            "backgrounds while keeping text crisp and readable at 100% opacity.",
            "Applies live immediately.",
        ],
    },
    MenuItem {
        label: "KEYBOARD PROMPTS",
        env_key: "VICTORY_SHOW_KEYS",
        default_val: "1",
        options: OPT_ON_OFF_DEF_ON,
        live: false,
        kind: ItemKind::OptionList,
        desc: [
            "Replaces controller button prompts with bound keyboard keys when",
            "mouse & keyboard mode is active.",
            "Takes effect on next launch.",
        ],
    },
    MenuItem {
        label: "MENU GAMEPAD ACCESS",
        env_key: "VICTORY_MENU_PAD",
        default_val: "1",
        options: &[("1", "L3 + R3 TOGGLE & NAV"), ("menu", "NAVIGATE WHEN OPEN"), ("0", "OFF")],
        live: false,
        kind: ItemKind::OptionList,
        desc: [
            "Lets you open F1 with L3+R3 on controller and steer rows using the",
            "D-pad, A to confirm, and B to go back.",
            "Takes effect on next launch.",
        ],
    },
];

static STATS_ITEMS: &[MenuItem] = &[
    MenuItem {
        label: "SHOW TIMING & FPS",
        env_key: "VICTORY_PANEL_SECTIONS",
        default_val: "1",
        options: &[],
        live: true,
        kind: ItemKind::PanelSection(SEC_TIMING),
        desc: [
            "Includes FPS, frame time (ms), longest/p99 ms, console mode,",
            "and internal vs window resolution on the F3 Stats Panel.",
            "Toggles live immediately.",
        ],
    },
    MenuItem {
        label: "SHOW VULKAN PIPELINE",
        env_key: "VICTORY_PANEL_SECTIONS",
        default_val: "1",
        options: &[],
        live: true,
        kind: ItemKind::PanelSection(SEC_VULKAN),
        desc: [
            "Includes draws, dispatches, pipelines compiling, dropped draws,",
            "vkback CPU recording ms, and GPU busy ms on the F3 Stats Panel.",
            "Toggles live immediately.",
        ],
    },
    MenuItem {
        label: "SHOW VRAM & GTT MEMORY",
        env_key: "VICTORY_PANEL_SECTIONS",
        default_val: "1",
        options: &[],
        live: true,
        kind: ItemKind::PanelSection(SEC_MEMORY),
        desc: [
            "Includes Vulkan VK_EXT_memory_budget VRAM used/budget and GTT",
            "shared system memory used/budget on the F3 Stats Panel.",
            "Toggles live immediately.",
        ],
    },
    MenuItem {
        label: "SHOW CPU & SYSTEM RAM",
        env_key: "VICTORY_PANEL_SECTIONS",
        default_val: "1",
        options: &[],
        live: true,
        kind: ItemKind::PanelSection(SEC_SYSTEM),
        desc: [
            "Includes process private RAM, free system RAM, commit headroom,",
            "and Game/PC CPU usage percentages on the F3 Stats Panel.",
            "Toggles live immediately.",
        ],
    },
    MenuItem {
        label: "SHOW 2-MINUTE GRAPHS",
        env_key: "VICTORY_PANEL_SECTIONS",
        default_val: "1",
        options: &[],
        live: true,
        kind: ItemKind::PanelSection(SEC_GRAPHS),
        desc: [
            "Includes the 4 rolling 2-minute sparkline charts (FPS, CPU, RAM,",
            "and VRAM/GTT) at the bottom of the F3 Stats Panel.",
            "Toggles live immediately.",
        ],
    },
    MenuItem {
        label: "OVERLAY SEE-THROUGH",
        env_key: "VICTORY_OVERLAY_OPACITY",
        default_val: "25",
        options: &[("0", "0% (SOLID)"), ("25", "25%"), ("50", "50%"), ("75", "75%")],
        live: true,
        kind: ItemKind::OptionList,
        desc: [
            "Adjusts background glass transparency of all Vulkan HUD overlays.",
            "Higher % shows more of the game behind F1, F2, and F3 panels.",
            "Applies live immediately.",
        ],
    },
];

static CONTROLS_HEAD: &[MenuItem] = &[
    MenuItem {
        label: "VEHICLE AUTO-CENTER",
        env_key: "VICTORY_VEHICLE_AUTO_CENTER",
        default_val: "0",
        options: OPT_ON_OFF_DEF_OFF,
        live: true,
        kind: ItemKind::OptionList,
        desc: [
            "Controls camera auto-centering while driving vehicles in mouse mode.",
            "OFF keeps full manual mouse look without camera fightback.",
            "Synced live with the F8 hotkey.",
        ],
    },
    MenuItem {
        label: "MENU GAMEPAD ACCESS",
        env_key: "VICTORY_MENU_PAD",
        default_val: "1",
        options: &[("1", "L3 + R3 TOGGLE & NAV"), ("menu", "NAVIGATE WHEN OPEN"), ("0", "OFF")],
        live: false,
        kind: ItemKind::OptionList,
        desc: [
            "Configures gamepad shortcut (L3+R3) and D-pad navigation for F1.",
            "Useful when couch-playing before touching the mouse or keyboard.",
            "Takes effect on next launch.",
        ],
    },
];

static TOOLS_ITEMS: &[MenuItem] = &[
    MenuItem {
        label: "PRELOAD / WARM SHADERS",
        env_key: "",
        default_val: "",
        options: &[],
        live: false,
        kind: ItemKind::Action(ACT_PRELOAD_SHADERS),
        desc: [
            "Restarts via victory shaders precompiler on the title folder before",
            "entering the game, translating shaders upfront to cut hitches.",
            "Requires relaunch; saves current settings automatically.",
        ],
    },
    MenuItem {
        label: "CLEAR SHADER CACHE",
        env_key: "",
        default_val: "",
        options: &[],
        live: false,
        kind: ItemKind::Action(ACT_CLEAR_CACHE),
        desc: [
            "Clears translated shader caches, vkback shader-db entries, and",
            "Vulkan pipeline caches cleanly on restart.",
            "Helpful after driver updates or graphical glitches.",
        ],
    },
    MenuItem {
        label: "EXPORT SAVE (ZIP)",
        env_key: "",
        default_val: "",
        options: &[],
        live: true,
        kind: ItemKind::Action(ACT_EXPORT_SAVE),
        desc: [
            "Zips the active saves and storage into the game's Saves folder",
            "live without restarting (excluding SettingsProfileSettings).",
            "Ready to back up or share cleanly.",
        ],
    },
    MenuItem {
        label: "IMPORT SAVE (ZIP)",
        env_key: "",
        default_val: "",
        options: &[],
        live: false,
        kind: ItemKind::Action(ACT_IMPORT_SAVE),
        desc: [
            "Stages the newest save zip/folder from the Saves folder and",
            "restarts cleanly to swap it in while preserving profile settings.",
            "Automatically backs up your existing save first.",
        ],
    },
    MenuItem {
        label: "RESET ALL TO DEFAULTS",
        env_key: "",
        default_val: "",
        options: &[],
        live: true,
        kind: ItemKind::Action(ACT_RESET_DEFAULTS),
        desc: [
            "Restores every option in victory-settings.txt back to its default",
            "value and applies all live switches immediately.",
            "Restart afterward for startup-only options.",
        ],
    },
    MenuItem {
        label: "SAVE AND RESTART NOW",
        env_key: "",
        default_val: "",
        options: &[],
        live: false,
        kind: ItemKind::Action(ACT_RESTART_NOW),
        desc: [
            "Writes victory-settings.txt, suspends the title cleanly, and",
            "relaunches victory with all updated startup settings.",
            "Recommended whenever * or restart-required items were changed.",
        ],
    },
    MenuItem {
        label: "SAVE AND CLOSE GAME",
        env_key: "",
        default_val: "",
        options: &[],
        live: false,
        kind: ItemKind::Action(ACT_CLOSE_NOW),
        desc: [
            "Writes victory-settings.txt and cleanly suspends & exits the title",
            "without force-killing save or shader caches.",
            "",
        ],
    },
];

static ADVANCED_ITEMS: &[MenuItem] = &[
    MenuItem {
        label: "SHADER COMPILE LINE",
        env_key: "VKB_SHADER_OVERLAY",
        default_val: "1",
        options: OPT_ON_OFF_DEF_ON,
        live: false,
        kind: ItemKind::OptionList,
        desc: [
            "Shows the bottom-left shader compilation progress line during",
            "pipeline waits while keeping the F1/F2/F3 Vulkan HUD available.",
            "Takes effect on next launch.",
        ],
    },
    MenuItem {
        label: "ARCHIVE INTEGRITY CHECK",
        env_key: "VICTORY_ARCHIVE_CHECK",
        default_val: "1",
        options: OPT_ON_OFF_DEF_ON,
        live: false,
        kind: ItemKind::OptionList,
        desc: [
            "Verifies .rpf archives and headers next to the game on startup.",
            "Turn OFF only if testing intentionally trimmed test packages.",
            "Takes effect on next launch.",
        ],
    },
    MenuItem {
        label: "ALLOW MODDED EXECUTABLE",
        env_key: "VICTORY_ALLOW_MODDED",
        default_val: "0",
        options: OPT_ON_OFF_DEF_OFF,
        live: false,
        kind: ItemKind::OptionList,
        desc: [
            "Allows running modified game executables that do not match the",
            "known stock executable hash (address-sensitive hooks stay cautious).",
            "Takes effect on next launch.",
        ],
    },
    MenuItem {
        label: "NATIVE RESOLUTION OVERRIDE",
        env_key: "VICTORY_NATIVE_SIZE",
        default_val: "",
        options: &[
            ("", "AUTO"),
            ("1920x1080", "1920 x 1080"),
            ("2560x1440", "2560 x 1440"),
            ("3840x2160", "3840 x 2160"),
        ],
        live: false,
        kind: ItemKind::OptionList,
        desc: [
            "Explicitly passes VICTORY_NATIVE_SIZE WxH patching targets for",
            "custom desktop or ultrawide setups.",
            "Takes effect on next launch.",
        ],
    },
    MenuItem {
        label: "NATIVE ULTRAWIDE / WIDE",
        env_key: "VICTORY_NATIVE_WIDE",
        default_val: "0",
        options: OPT_ON_OFF_DEF_OFF,
        live: false,
        kind: ItemKind::OptionList,
        desc: [
            "Enables experimental widescreen/ultrawide scaling support for",
            "custom aspect ratios via native resolution patching.",
            "Takes effect on next launch.",
        ],
    },
    MenuItem {
        label: "KEEP OLD SHADERS",
        env_key: "VICTORY_KEEP_OLD_SHADERS",
        default_val: "0",
        options: OPT_ON_OFF_DEF_OFF,
        live: false,
        kind: ItemKind::OptionList,
        desc: [
            "Prevents automatic cleanup of older translator shader caches when",
            "upgrading victory builds.",
            "Takes effect on next launch.",
        ],
    },
    MenuItem {
        label: "QUIET WATCHDOG",
        env_key: "VICTORY_QUIET_WATCHDOG",
        default_val: "0",
        options: OPT_ON_OFF_DEF_OFF,
        live: false,
        kind: ItemKind::OptionList,
        desc: [
            "Reduces verbose periodic title watchdog diagnostics in logs during",
            "normal gaming sessions.",
            "Takes effect on next launch.",
        ],
    },
];

/// Builds all rows for `page` (Controls appends bindable `bindings.ini` rows cleanly).
pub fn items_for(page: Page) -> Vec<MenuItem> {
    match page {
        Page::Picture => PICTURE_ITEMS.to_vec(),
        Page::Vulkan => VULKAN_ITEMS.to_vec(),
        Page::Display => DISPLAY_ITEMS.to_vec(),
        Page::StatsPanel => STATS_ITEMS.to_vec(),
        Page::Tools => TOOLS_ITEMS.to_vec(),
        Page::Advanced => ADVANCED_ITEMS.to_vec(),
        Page::Controls => {
            let mut out = CONTROLS_HEAD.to_vec();
            for (idx, (_, title)) in super::settings::Binds::ROWS.iter().enumerate() {
                out.push(MenuItem {
                    label: title,
                    env_key: "",
                    default_val: "",
                    options: &[],
                    live: true,
                    kind: ItemKind::BindRow(idx),
                    desc: [
                        "Live MNK binding saved immediately to bindings.ini and",
                        "reloaded in-game with zero restart (Left/Right tweaks sensitivity).",
                        "Press Enter or Click to bind a new key/mouse button (Esc cancels).",
                    ],
                });
            }
            out
        }
    }
}

/// Every persisted setting key reset by TOOLS -> RESET ALL TO DEFAULTS.
pub const ALL_SETTING_KEYS: &[&str] = &[
    "VICTORY_MENU_CONSOLE",
    "VICTORY_MENU_RES",
    "VICTORY_MENU_FPS",
    "VICTORY_SHADOW_LIFT",
    "VICTORY_SKIP_MOVIES",
    "VICTORY_ADAPTER",
    "VKB_PRESENT_MODE",
    "VKB_REC_THREADS",
    "VKB_POOL_TRIM_MS",
    "VICTORY_VRAM_BUDGET_MB",
    "VICTORY_FRAME_INTERVAL_DRAWS",
    "VICTORY_KEEP_RAM_GB",
    "VICTORY_SHADER_CACHE_DAYS",
    "VICTORY_LEAVE_OUT",
    "VICTORY_DISPLAY",
    "VICTORY_FULLSCREEN",
    "VICTORY_FPS_LINE",
    "VICTORY_ADVISOR",
    "VICTORY_PANEL",
    "VICTORY_OVERLAY_OPACITY",
    "VICTORY_SHOW_KEYS",
    "VICTORY_MENU_PAD",
    "VICTORY_PANEL_SECTIONS",
    "VICTORY_VEHICLE_AUTO_CENTER",
    "VKB_SHADER_OVERLAY",
    "VICTORY_ARCHIVE_CHECK",
    "VICTORY_ALLOW_MODDED",
    "VICTORY_NATIVE_SIZE",
    "VICTORY_NATIVE_WIDE",
    "VICTORY_KEEP_OLD_SHADERS",
    "VICTORY_QUIET_WATCHDOG",
];
