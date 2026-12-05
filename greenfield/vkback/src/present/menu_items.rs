//! Page tabs, localized row definitions, and settings keys for the F1 Vulkan Settings Menu.

use super::i18n::text_or_key as tr;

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
        let key = match self {
            Page::Picture => "menu.tab.picture",
            Page::Vulkan => "menu.tab.vulkan",
            Page::Display => "menu.tab.display",
            Page::StatsPanel => "menu.tab.stats",
            Page::Controls => "menu.tab.controls",
            Page::Tools => "menu.tab.tools",
            Page::Advanced => "menu.tab.advanced",
        };
        let t = tr(key);
        if t == key {
            match self {
                Page::Picture => "PICTURE",
                Page::Vulkan => "VULKAN",
                Page::Display => "DISPLAY",
                Page::StatsPanel => "STATS PANEL",
                Page::Controls => "CONTROLS",
                Page::Tools => "TOOLS",
                Page::Advanced => "ADVANCED",
            }
        } else {
            t
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ItemKind {
    Preset,
    OptionList,
    Toggle,
    AdapterPicker,
    BindRow(usize),
    Action(u8),
}

pub const ACT_PRELOAD_SHADERS: u8 = 1;
pub const ACT_CLEAR_CACHE: u8 = 2;
pub const ACT_EXPORT_SAVE: u8 = 3;
pub const ACT_IMPORT_SAVE: u8 = 4;
pub const ACT_RESET_DEFAULTS: u8 = 5;
pub const ACT_RESTART_NOW: u8 = 6;
pub const ACT_CLOSE_NOW: u8 = 7;
pub const ACT_AUTODETECT: u8 = 8;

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

impl MenuItem {
    pub fn display_label(&self) -> String {
        let t = tr(self.label);
        if t == self.label && self.label.contains('.') {
            self.label.rsplit('.').next().unwrap_or(self.label).replace('_', " ").to_ascii_uppercase()
        } else {
            t.to_owned()
        }
    }

    pub fn display_desc(&self) -> Vec<String> {
        self.desc
            .iter()
            .filter(|s| !s.is_empty())
            .map(|s| {
                let t = tr(s);
                t.to_owned()
            })
            .collect()
    }
}

const OPT_ON_OFF_DEF_OFF: &[(&str, &str)] = &[("0", "menu.value.off"), ("1", "menu.value.on")];
const OPT_ON_OFF_DEF_ON: &[(&str, &str)] = &[("1", "menu.value.on"), ("0", "menu.value.off")];

static PICTURE_ITEMS: &[MenuItem] = &[
    MenuItem {
        label: "menu.item.preset",
        env_key: "",
        default_val: "CUSTOM",
        options: &[],
        live: false,
        kind: ItemKind::Preset,
        desc: ["menu.help.preset.1", "menu.help.preset.2", "menu.help.preset.3"],
    },
    MenuItem {
        label: "menu.item.console",
        env_key: "VICTORY_MENU_CONSOLE",
        default_val: "series-x",
        options: &[("series-x", "XBOX SERIES X"), ("series-s", "XBOX SERIES S")],
        live: false,
        kind: ItemKind::OptionList,
        desc: ["menu.help.console.1", "menu.help.console.2", "menu.help.console.3"],
    },
    MenuItem {
        label: "menu.item.render_resolution",
        env_key: "VICTORY_MENU_RES",
        default_val: "native",
        options: &[
            ("native", "menu.option.resolution.native"),
            ("720p", "1280x720 (720P)"),
            ("1080p", "1920x1080 (1080P)"),
            ("1440p", "2560x1440 (1440P)"),
            ("4k", "3840x2160 (4K)"),
        ],
        live: false,
        kind: ItemKind::OptionList,
        desc: ["menu.help.render_resolution.1", "menu.help.render_resolution.2", "menu.help.render_resolution.3"],
    },
    MenuItem {
        label: "menu.item.dlss",
        env_key: "VICTORY_MENU_DLSS",
        default_val: "off",
        options: &[
            ("off", "menu.value.off"),
            ("quality", "QUALITY"),
            ("balanced", "BALANCED"),
            ("performance", "PERFORMANCE"),
            ("ultraperformance", "ULTRA PERFORMANCE"),
            ("dlaa", "DLAA"),
        ],
        live: false,
        kind: ItemKind::OptionList,
        desc: [
            "Selects NVIDIA Streamline DLSS Super Resolution quality tier.",
            "Takes effect on next launch when Streamline DLLs are installed.",
            "",
        ],
    },
    MenuItem {
        label: "menu.item.sharpening",
        env_key: "VICTORY_SHARPEN",
        default_val: "0",
        options: &[("0", "0% (OFF)"), ("20", "20%"), ("40", "40%"), ("60", "60%"), ("80", "80%"), ("100", "100%")],
        live: true,
        kind: ItemKind::OptionList,
        desc: [
            "Applies 5-tap contrast-adaptive sharpening in the Vulkan present shader.",
            "Toggles and adjusts live with zero restart.",
            "",
        ],
    },
    MenuItem {
        label: "menu.item.ray_tracing",
        env_key: "VICTORY_MENU_RT",
        default_val: "on",
        options: &[("on", "ON (SOFTWARE RT)"), ("off", "OFF (FASTER)")],
        live: false,
        kind: ItemKind::OptionList,
        desc: ["menu.help.ray_tracing.1", "menu.help.ray_tracing.2", "menu.help.ray_tracing.3"],
    },
    MenuItem {
        label: "menu.item.frame_rate_cap",
        env_key: "VICTORY_MENU_FPS",
        default_val: "60",
        options: &[("none", "menu.value.none"), ("120", "120 FPS"), ("60", "60 FPS"), ("30", "30 FPS")],
        live: true,
        kind: ItemKind::OptionList,
        desc: ["menu.help.frame_rate_cap.1", "menu.help.frame_rate_cap.2", "menu.help.frame_rate_cap.3"],
    },
    MenuItem {
        label: "menu.item.gray_shadow_lift",
        env_key: "VICTORY_SHADOW_LIFT",
        default_val: "0",
        options: &[("0", "0% (OFF)"), ("15", "15%"), ("30", "30%"), ("50", "50%"), ("75", "75%"), ("100", "100%")],
        live: true,
        kind: ItemKind::OptionList,
        desc: ["menu.help.gray_shadow_lift.1", "menu.help.gray_shadow_lift.2", "menu.help.gray_shadow_lift.3"],
    },
    MenuItem {
        label: "menu.item.skip_bink_movies",
        env_key: "VICTORY_SKIP_MOVIES",
        default_val: "0",
        options: OPT_ON_OFF_DEF_OFF,
        live: false,
        kind: ItemKind::Toggle,
        desc: ["menu.help.skip_bink_movies.1", "menu.help.skip_bink_movies.2", "menu.help.skip_bink_movies.3"],
    },
];

static VULKAN_ITEMS: &[MenuItem] = &[
    MenuItem {
        label: "menu.item.gpu",
        env_key: "VICTORY_ADAPTER",
        default_val: "",
        options: &[],
        live: false,
        kind: ItemKind::AdapterPicker,
        desc: ["menu.help.gpu.1", "menu.help.gpu.2", "menu.help.gpu.3"],
    },
    MenuItem {
        label: "menu.item.present_mode",
        env_key: "VKB_PRESENT_MODE",
        default_val: "auto",
        options: &[
            ("auto", "menu.option.pm.auto"),
            ("immediate", "menu.option.pm.immediate"),
            ("mailbox", "menu.option.pm.mailbox"),
            ("fifo", "menu.option.pm.fifo"),
        ],
        live: true,
        kind: ItemKind::OptionList,
        desc: [
            "Rebuilds the Vulkan swapchain live with zero restart.",
            "IMMEDIATE drops latency; MAILBOX avoids tearing; FIFO locks VSync.",
            "",
        ],
    },
    MenuItem {
        label: "menu.item.rec_threads",
        env_key: "VKB_REC_THREADS",
        default_val: "3",
        options: &[("1", "1"), ("2", "2"), ("3", "3"), ("4", "4"), ("6", "6"), ("8", "8")],
        live: true,
        kind: ItemKind::OptionList,
        desc: [
            "Worker threads recording console command lists into Vulkan buffers.",
            "Applies live immediately via vkback runtime switches.",
            "",
        ],
    },
    MenuItem {
        label: "menu.item.pool_trim",
        env_key: "VKB_POOL_TRIM_MS",
        default_val: "1000",
        options: &[("0", "0 MS"), ("250", "250 MS"), ("500", "500 MS"), ("1000", "1000 MS"), ("2500", "2500 MS")],
        live: true,
        kind: ItemKind::OptionList,
        desc: [
            "Interval between Vulkan command-pool memory trims under load.",
            "Applies live immediately via vkback runtime switches.",
            "",
        ],
    },
    MenuItem {
        label: "menu.item.video_memory_limit",
        env_key: "VICTORY_VRAM_BUDGET_MB",
        default_val: "",
        options: &[
            ("", "AUTO"),
            ("4096", "4096 MB"),
            ("6144", "6144 MB"),
            ("7168", "7168 MB"),
            ("8192", "8192 MB"),
            ("12288", "12288 MB"),
        ],
        live: false,
        kind: ItemKind::OptionList,
        desc: ["menu.help.video_memory_limit.1", "menu.help.video_memory_limit.2", "menu.help.video_memory_limit.3"],
    },
    MenuItem {
        label: "menu.item.interval_draws",
        env_key: "VICTORY_FRAME_INTERVAL_DRAWS",
        default_val: "0",
        options: &[("0", "ALL FRAMES"), ("100", "100 DRAWS"), ("250", "250 DRAWS"), ("500", "500 DRAWS")],
        live: false,
        kind: ItemKind::OptionList,
        desc: [
            "Only applies FPS cap on frames with at least N draws, keeping menus fast.",
            "Takes effect on next launch.",
            "",
        ],
    },
    MenuItem {
        label: "menu.item.keep_ram",
        env_key: "VICTORY_KEEP_RAM_GB",
        default_val: "0",
        options: &[("0", "menu.value.off"), ("4", "4 GB"), ("8", "8 GB"), ("12", "12 GB"), ("16", "16 GB")],
        live: false,
        kind: ItemKind::OptionList,
        desc: [
            "Requests a minimum working-set RAM floor to cut Windows paging.",
            "Takes effect on next launch.",
            "",
        ],
    },
    MenuItem {
        label: "menu.item.cache_days",
        env_key: "VICTORY_SHADER_CACHE_DAYS",
        default_val: "0",
        options: &[("0", "KEEP ALL"), ("7", "7 DAYS"), ("14", "14 DAYS"), ("30", "30 DAYS"), ("90", "90 DAYS")],
        live: false,
        kind: ItemKind::OptionList,
        desc: [
            "Automatically prunes unused shader cache files older than N days on startup.",
            "",
            "",
        ],
    },
];

static DISPLAY_ITEMS: &[MenuItem] = &[
    MenuItem {
        label: "menu.item.language",
        env_key: "VICTORY_MENU_LANGUAGE",
        default_val: "",
        options: &[("", "SYSTEM / AUTO"), ("en", "ENGLISH"), ("zh-CN", "中文 (简体)")],
        live: true,
        kind: ItemKind::OptionList,
        desc: ["menu.help.language.1", "menu.help.language.2", "menu.help.language.3"],
    },
    MenuItem {
        label: "menu.item.ui_scale",
        env_key: "VICTORY_UI_PCT",
        default_val: "",
        options: &[("", "AUTO"), ("85", "85%"), ("100", "100%"), ("125", "125%"), ("150", "150%"), ("200", "200%")],
        live: true,
        kind: ItemKind::OptionList,
        desc: [
            "Scales the F1 menu, F2 advisor, and F3 telemetry panel live.",
            "AUTO adapts smoothly to window height.",
            "",
        ],
    },
    MenuItem {
        label: "menu.item.hud_side",
        env_key: "VICTORY_HUD_SIDE",
        default_val: "right",
        options: &[
            ("left", "menu.option.hud_side.top_left"),
            ("right", "menu.option.hud_side.top_right"),
            ("bottom-left", "menu.option.hud_side.bottom_left"),
            ("bottom-right", "menu.option.hud_side.bottom_right"),
        ],
        live: true,
        kind: ItemKind::OptionList,
        desc: ["menu.help.hud_side.1", "menu.help.hud_side.2", "menu.help.hud_side.3"],
    },
    MenuItem {
        label: "menu.item.display_mode",
        env_key: "VICTORY_DISPLAY",
        default_val: "",
        options: &[("", "BORDERLESS"), ("fullscreen", "FULLSCREEN"), ("windowed", "WINDOWED")],
        live: false,
        kind: ItemKind::OptionList,
        desc: ["Supports Alt+Enter borderless fullscreen switching anytime.", "Takes effect on next launch.", ""],
    },
    MenuItem {
        label: "menu.item.aspect_mode",
        env_key: "VICTORY_FULLSCREEN",
        default_val: "keep",
        options: &[("keep", "LETTERBOX (16:9)"), ("fill", "FILL"), ("stretch", "STRETCH")],
        live: false,
        kind: ItemKind::OptionList,
        desc: ["menu.help.fullscreen.1", "menu.help.fullscreen.2", "menu.help.fullscreen.3"],
    },
    MenuItem {
        label: "menu.item.fps_line",
        env_key: "VICTORY_FPS_LINE",
        default_val: "0",
        options: OPT_ON_OFF_DEF_OFF,
        live: true,
        kind: ItemKind::Toggle,
        desc: ["menu.help.fps_line.1", "menu.help.fps_line.2", "menu.help.fps_line.3"],
    },
    MenuItem {
        label: "menu.item.what_limits_fps",
        env_key: "VICTORY_ADVISOR",
        default_val: "0",
        options: OPT_ON_OFF_DEF_OFF,
        live: true,
        kind: ItemKind::Toggle,
        desc: ["menu.help.what_limits_fps.1", "menu.help.what_limits_fps.2", "menu.help.what_limits_fps.3"],
    },
    MenuItem {
        label: "menu.item.stats_panel",
        env_key: "VICTORY_PANEL",
        default_val: "0",
        options: OPT_ON_OFF_DEF_OFF,
        live: true,
        kind: ItemKind::Toggle,
        desc: ["menu.help.stats_panel.1", "menu.help.stats_panel.2", "menu.help.stats_panel.3"],
    },
    MenuItem {
        label: "menu.item.stats_transparency",
        env_key: "VICTORY_OVERLAY_OPACITY",
        default_val: "25",
        options: &[("0", "0% (SOLID)"), ("25", "25%"), ("50", "50%"), ("75", "75%")],
        live: true,
        kind: ItemKind::OptionList,
        desc: ["menu.help.stats_transparency.1", "menu.help.stats_transparency.2", "menu.help.stats_transparency.3"],
    },
    MenuItem {
        label: "menu.item.show_keys",
        env_key: "VICTORY_SHOW_KEYS",
        default_val: "1",
        options: OPT_ON_OFF_DEF_ON,
        live: false,
        kind: ItemKind::Toggle,
        desc: ["Shows keyboard glyphs on button prompts when MNK mode is active.", "Takes effect on next launch.", ""],
    },
];

static STATS_ITEMS: &[MenuItem] = &[
    MenuItem { label: "menu.item.stats_fps", env_key: "VICTORY_PANEL_FPS", default_val: "1", options: OPT_ON_OFF_DEF_ON, live: true, kind: ItemKind::Toggle, desc: ["menu.help.stats_fps.1", "menu.help.stats_fps.2", "menu.help.stats_fps.3"] },
    MenuItem { label: "menu.item.stats_game", env_key: "VICTORY_PANEL_GAME", default_val: "1", options: OPT_ON_OFF_DEF_ON, live: true, kind: ItemKind::Toggle, desc: ["menu.help.stats_game.1", "menu.help.stats_game.2", "menu.help.stats_game.3"] },
    MenuItem { label: "menu.item.stats_picture", env_key: "VICTORY_PANEL_PICTURE", default_val: "1", options: OPT_ON_OFF_DEF_ON, live: true, kind: ItemKind::Toggle, desc: ["menu.help.stats_picture.1", "menu.help.stats_picture.2", "menu.help.stats_picture.3"] },
    MenuItem { label: "menu.item.stats_gpu", env_key: "VICTORY_PANEL_GPU", default_val: "1", options: OPT_ON_OFF_DEF_ON, live: true, kind: ItemKind::Toggle, desc: ["menu.help.stats_gpu.1", "menu.help.stats_gpu.2", "menu.help.stats_gpu.3"] },
    MenuItem { label: "menu.item.stats_memory", env_key: "VICTORY_PANEL_MEMORY", default_val: "1", options: OPT_ON_OFF_DEF_ON, live: true, kind: ItemKind::Toggle, desc: ["menu.help.stats_memory.1", "menu.help.stats_memory.2", "menu.help.stats_memory.3"] },
    MenuItem { label: "menu.item.stats_cpu", env_key: "VICTORY_PANEL_CPU", default_val: "1", options: OPT_ON_OFF_DEF_ON, live: true, kind: ItemKind::Toggle, desc: ["menu.help.stats_cpu.1", "menu.help.stats_cpu.2", "menu.help.stats_cpu.3"] },
    MenuItem { label: "menu.item.stats_specs", env_key: "VICTORY_PANEL_SPECS", default_val: "1", options: OPT_ON_OFF_DEF_ON, live: true, kind: ItemKind::Toggle, desc: ["menu.help.stats_specs.1", "menu.help.stats_specs.2", "menu.help.stats_specs.3"] },
    MenuItem { label: "menu.item.stats_cost", env_key: "VICTORY_PANEL_COST", default_val: "1", options: OPT_ON_OFF_DEF_ON, live: true, kind: ItemKind::Toggle, desc: ["menu.help.stats_cost.1", "menu.help.stats_cost.2", "menu.help.stats_cost.3"] },
    MenuItem { label: "menu.item.stats_graphs", env_key: "VICTORY_PANEL_GRAPHS", default_val: "1", options: OPT_ON_OFF_DEF_ON, live: true, kind: ItemKind::Toggle, desc: ["menu.help.stats_graphs.1", "menu.help.stats_graphs.2", "menu.help.stats_graphs.3"] },
];

static CONTROLS_HEAD: &[MenuItem] = &[
    MenuItem {
        label: "menu.item.vehicle_auto_center",
        env_key: "VICTORY_VEHICLE_AUTO_CENTER",
        default_val: "0",
        options: OPT_ON_OFF_DEF_OFF,
        live: true,
        kind: ItemKind::Toggle,
        desc: ["menu.help.vehicle_auto_center.1", "menu.help.vehicle_auto_center.2", "menu.help.vehicle_auto_center.3"],
    },
    MenuItem {
        label: "menu.item.menu_pad",
        env_key: "VICTORY_MENU_PAD",
        default_val: "1",
        options: &[("1", "L3 + R3 TOGGLE & NAV"), ("menu", "NAV WHEN OPEN"), ("0", "menu.value.off")],
        live: false,
        kind: ItemKind::OptionList,
        desc: ["menu.help.menu_pad.1", "menu.help.menu_pad.2", "menu.help.menu_pad.3"],
    },
];

static TOOLS_ITEMS: &[MenuItem] = &[
    MenuItem { label: "menu.option.autodetect.run", env_key: "", default_val: "", options: &[], live: true, kind: ItemKind::Action(ACT_AUTODETECT), desc: ["Re-runs hardware detection and previews changes with Undo.", "", ""] },
    MenuItem { label: "menu.action.preload_shaders", env_key: "", default_val: "", options: &[], live: false, kind: ItemKind::Action(ACT_PRELOAD_SHADERS), desc: ["menu.help.preload.1", "menu.help.preload.2", "menu.help.preload.3"] },
    MenuItem { label: "menu.action.clear_shaders", env_key: "", default_val: "", options: &[], live: false, kind: ItemKind::Action(ACT_CLEAR_CACHE), desc: ["menu.help.clear.1", "menu.help.clear.2", "menu.help.clear.3"] },
    MenuItem { label: "menu.action.export_save", env_key: "", default_val: "", options: &[], live: true, kind: ItemKind::Action(ACT_EXPORT_SAVE), desc: ["menu.help.export.1", "menu.help.export.2", "menu.help.export.3"] },
    MenuItem { label: "menu.action.import_save", env_key: "", default_val: "", options: &[], live: false, kind: ItemKind::Action(ACT_IMPORT_SAVE), desc: ["menu.help.import.1", "menu.help.import.2", "menu.help.import.3"] },
    MenuItem { label: "menu.action.reset_defaults", env_key: "", default_val: "", options: &[], live: true, kind: ItemKind::Action(ACT_RESET_DEFAULTS), desc: ["Restores defaults in victory-settings.txt and applies live switches.", "", ""] },
    MenuItem { label: "menu.action.save_and_restart", env_key: "", default_val: "", options: &[], live: false, kind: ItemKind::Action(ACT_RESTART_NOW), desc: ["Writes settings cleanly and relaunches victory.", "", ""] },
    MenuItem { label: "menu.action.save_and_close", env_key: "", default_val: "", options: &[], live: false, kind: ItemKind::Action(ACT_CLOSE_NOW), desc: ["Writes settings and suspends cleanly without killing save caches.", "", ""] },
];

static ADVANCED_ITEMS: &[MenuItem] = &[
    MenuItem { label: "menu.item.shader_overlay", env_key: "VKB_SHADER_OVERLAY", default_val: "1", options: OPT_ON_OFF_DEF_ON, live: false, kind: ItemKind::Toggle, desc: ["Shows the bottom-left shader compilation bar during pipeline waits.", "Takes effect on next launch.", ""] },
    MenuItem { label: "menu.item.archive_check", env_key: "VICTORY_ARCHIVE_CHECK", default_val: "1", options: OPT_ON_OFF_DEF_ON, live: false, kind: ItemKind::Toggle, desc: ["Verifies game archive headers on startup.", "Takes effect on next launch.", ""] },
    MenuItem { label: "menu.item.allow_modded", env_key: "VICTORY_ALLOW_MODDED", default_val: "0", options: OPT_ON_OFF_DEF_OFF, live: false, kind: ItemKind::Toggle, desc: ["Allows modified game executables.", "Takes effect on next launch.", ""] },
    MenuItem { label: "menu.item.native_size", env_key: "VICTORY_NATIVE_SIZE", default_val: "", options: &[("", "AUTO"), ("1920x1080", "1920x1080"), ("2560x1440", "2560x1440"), ("3840x2160", "3840x2160")], live: false, kind: ItemKind::OptionList, desc: ["Overrides VICTORY_NATIVE_SIZE target dimensions.", "Takes effect on next launch.", ""] },
    MenuItem { label: "menu.item.native_wide", env_key: "VICTORY_NATIVE_WIDE", default_val: "0", options: OPT_ON_OFF_DEF_OFF, live: false, kind: ItemKind::Toggle, desc: ["Enables experimental ultrawide scaling support.", "Takes effect on next launch.", ""] },
    MenuItem { label: "menu.item.keep_old_shaders", env_key: "VICTORY_KEEP_OLD_SHADERS", default_val: "0", options: OPT_ON_OFF_DEF_OFF, live: false, kind: ItemKind::Toggle, desc: ["Retains older translated shader caches across updates.", "Takes effect on next launch.", ""] },
    MenuItem { label: "menu.item.quiet_watchdog", env_key: "VICTORY_QUIET_WATCHDOG", default_val: "0", options: OPT_ON_OFF_DEF_OFF, live: false, kind: ItemKind::Toggle, desc: ["Reduces verbose periodic watchdog messages in run logs.", "Takes effect on next launch.", ""] },
    MenuItem { label: "menu.item.leave_out", env_key: "VICTORY_LEAVE_OUT", default_val: "", options: &[("", "menu.value.none"), ("clear", "CLEAR")], live: false, kind: ItemKind::OptionList, desc: ["Bridges shader/pipeline skip hashes to vkback.", "Takes effect on next launch.", ""] },
];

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
                    desc: ["Live MNK binding saved to bindings.ini.", "Left/Right adjusts sensitivity.", "Enter/Click rebinds (Esc cancels)."],
                });
            }
            out
        }
    }
}

pub const ALL_SETTING_KEYS: &[&str] = &[
    "VICTORY_MENU_CONSOLE",
    "VICTORY_MENU_RES",
    "VICTORY_MENU_DLSS",
    "VICTORY_SHARPEN",
    "VICTORY_MENU_RT",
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
    "VICTORY_MENU_LANGUAGE",
    "VICTORY_UI_PCT",
    "VICTORY_HUD_SIDE",
    "VICTORY_DISPLAY",
    "VICTORY_FULLSCREEN",
    "VICTORY_FPS_LINE",
    "VICTORY_ADVISOR",
    "VICTORY_PANEL",
    "VICTORY_OVERLAY_OPACITY",
    "VICTORY_SHOW_KEYS",
    "VICTORY_MENU_PAD",
    "VICTORY_PANEL_SECTIONS",
    "VICTORY_PANEL_FPS",
    "VICTORY_PANEL_GAME",
    "VICTORY_PANEL_PICTURE",
    "VICTORY_PANEL_GPU",
    "VICTORY_PANEL_MEMORY",
    "VICTORY_PANEL_CPU",
    "VICTORY_PANEL_SPECS",
    "VICTORY_PANEL_COST",
    "VICTORY_PANEL_GRAPHS",
    "VICTORY_VEHICLE_AUTO_CENTER",
    "VKB_SHADER_OVERLAY",
    "VICTORY_ARCHIVE_CHECK",
    "VICTORY_ALLOW_MODDED",
    "VICTORY_NATIVE_SIZE",
    "VICTORY_NATIVE_WIDE",
    "VICTORY_KEEP_OLD_SHADERS",
    "VICTORY_QUIET_WATCHDOG",
];
