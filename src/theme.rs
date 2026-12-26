use std::path::PathBuf;
use std::sync::LazyLock;

use crate::i18n::Msg;
use crate::models::TerminalSettings;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppThemeMode {
    Dark,
    Light,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RgbColor(pub u8, pub u8, pub u8);

impl RgbColor {
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self(r, g, b)
    }

    pub fn to_rgba(self, alpha: u8) -> [u8; 4] {
        [self.0, self.1, self.2, alpha]
    }
}

#[derive(Debug, Clone, Copy)]
pub struct TerminalPalette {
    pub background: RgbColor,
    pub foreground: RgbColor,
    pub cursor: RgbColor,
    pub cursor_accent: RgbColor,
    pub selection_rgba: [u8; 4],
    pub ansi_16: [RgbColor; 16],
}

pub const CHROME_DARK_TERM: TerminalPalette = TerminalPalette {
    background: RgbColor::new(0x11, 0x12, 0x14),
    foreground: RgbColor::new(0xe2, 0xe4, 0xe9),
    cursor: RgbColor::new(0x58, 0x93, 0xd4),
    cursor_accent: RgbColor::new(0x11, 0x12, 0x14),
    selection_rgba: [0x3b, 0x78, 0xc2, 0x48],
    ansi_16: [
        RgbColor::new(0x26, 0x28, 0x2e), // black
        RgbColor::new(0xe5, 0x73, 0x73), // red
        RgbColor::new(0x63, 0xc4, 0x88), // green
        RgbColor::new(0xe5, 0xc0, 0x7b), // yellow
        RgbColor::new(0x6c, 0xa4, 0xe8), // blue
        RgbColor::new(0xc4, 0x8e, 0xd9), // magenta
        RgbColor::new(0x5f, 0xc2, 0xd1), // cyan
        RgbColor::new(0xd8, 0xda, 0xe0), // white
        RgbColor::new(0x68, 0x6c, 0x76), // brightBlack
        RgbColor::new(0xef, 0x92, 0x92), // brightRed
        RgbColor::new(0x82, 0xd4, 0xa0), // brightGreen
        RgbColor::new(0xed, 0xd0, 0x93), // brightYellow
        RgbColor::new(0x8b, 0xb8, 0xf0), // brightBlue
        RgbColor::new(0xd4, 0xa8, 0xe6), // brightMagenta
        RgbColor::new(0x82, 0xd3, 0xdf), // brightCyan
        RgbColor::new(0xf5, 0xf6, 0xf8), // brightWhite
    ],
};

pub const CHROME_LIGHT_TERM: TerminalPalette = TerminalPalette {
    background: RgbColor::new(0xff, 0xff, 0xff),
    foreground: RgbColor::new(0x0a, 0x0a, 0x0c),
    cursor: RgbColor::new(0x2f, 0x75, 0xc3),
    cursor_accent: RgbColor::new(0xff, 0xff, 0xff),
    selection_rgba: [0x2f, 0x75, 0xc3, 0x33],
    ansi_16: [
        RgbColor::new(0x1f, 0x1f, 0x1f),
        RgbColor::new(0xd9, 0x30, 0x25),
        RgbColor::new(0x18, 0x80, 0x38),
        RgbColor::new(0xb0, 0x60, 0x00),
        RgbColor::new(0x0b, 0x57, 0xd0),
        RgbColor::new(0x93, 0x34, 0xe6),
        RgbColor::new(0x00, 0x7b, 0x83),
        RgbColor::new(0x44, 0x47, 0x46),
        RgbColor::new(0x74, 0x77, 0x75),
        RgbColor::new(0xc5, 0x22, 0x1f),
        RgbColor::new(0x13, 0x73, 0x33),
        RgbColor::new(0xea, 0x86, 0x00),
        RgbColor::new(0x1a, 0x73, 0xe8),
        RgbColor::new(0x84, 0x30, 0xce),
        RgbColor::new(0x00, 0x7b, 0x83),
        RgbColor::new(0x1f, 0x1f, 0x1f),
    ],
};

pub const TOKYO_NIGHT_TERM: TerminalPalette = TerminalPalette {
    background: RgbColor::new(0x1a, 0x1b, 0x26),
    foreground: RgbColor::new(0xc0, 0xca, 0xf5),
    cursor: RgbColor::new(0x7a, 0xa2, 0xf7),
    cursor_accent: RgbColor::new(0x1a, 0x1b, 0x26),
    selection_rgba: [0x7a, 0xa2, 0xf7, 0x47],
    ansi_16: [
        RgbColor::new(0x15, 0x16, 0x1e),
        RgbColor::new(0xf7, 0x76, 0x8e),
        RgbColor::new(0x9e, 0xce, 0x6a),
        RgbColor::new(0xe0, 0xaf, 0x68),
        RgbColor::new(0x7a, 0xa2, 0xf7),
        RgbColor::new(0xbb, 0x9a, 0xf7),
        RgbColor::new(0x7d, 0xcf, 0xff),
        RgbColor::new(0xa9, 0xb1, 0xd6),
        RgbColor::new(0x41, 0x48, 0x68),
        RgbColor::new(0xf7, 0x76, 0x8e),
        RgbColor::new(0x9e, 0xce, 0x6a),
        RgbColor::new(0xe0, 0xaf, 0x68),
        RgbColor::new(0x7a, 0xa2, 0xf7),
        RgbColor::new(0xbb, 0x9a, 0xf7),
        RgbColor::new(0x7d, 0xcf, 0xff),
        RgbColor::new(0xc0, 0xca, 0xf5),
    ],
};

pub const ONE_DARK_TERM: TerminalPalette = TerminalPalette {
    background: RgbColor::new(0x21, 0x25, 0x2b),
    foreground: RgbColor::new(0xab, 0xb2, 0xbf),
    cursor: RgbColor::new(0x52, 0x8b, 0xff),
    cursor_accent: RgbColor::new(0x21, 0x25, 0x2b),
    selection_rgba: [0x52, 0x8b, 0xff, 0x47],
    ansi_16: [
        RgbColor::new(0x28, 0x2c, 0x34),
        RgbColor::new(0xe0, 0x6c, 0x75),
        RgbColor::new(0x98, 0xc3, 0x79),
        RgbColor::new(0xe5, 0xc0, 0x7b),
        RgbColor::new(0x61, 0xaf, 0xef),
        RgbColor::new(0xc6, 0x78, 0xdd),
        RgbColor::new(0x56, 0xb6, 0xc2),
        RgbColor::new(0xdc, 0xdf, 0xe4),
        RgbColor::new(0x5c, 0x63, 0x70),
        RgbColor::new(0xe0, 0x6c, 0x75),
        RgbColor::new(0x98, 0xc3, 0x79),
        RgbColor::new(0xe5, 0xc0, 0x7b),
        RgbColor::new(0x61, 0xaf, 0xef),
        RgbColor::new(0xc6, 0x78, 0xdd),
        RgbColor::new(0x56, 0xb6, 0xc2),
        RgbColor::new(0xff, 0xff, 0xff),
    ],
};

pub const CATPPUCCIN_MOCHA_TERM: TerminalPalette = TerminalPalette {
    background: RgbColor::new(0x1e, 0x1e, 0x2e),
    foreground: RgbColor::new(0xcd, 0xd6, 0xf4),
    cursor: RgbColor::new(0xf5, 0xe0, 0xdc),
    cursor_accent: RgbColor::new(0x1e, 0x1e, 0x2e),
    selection_rgba: [0x89, 0xb4, 0xfa, 0x47],
    ansi_16: [
        RgbColor::new(0x45, 0x47, 0x5a),
        RgbColor::new(0xf3, 0x8b, 0xa8),
        RgbColor::new(0xa6, 0xe3, 0xa1),
        RgbColor::new(0xf9, 0xe2, 0xaf),
        RgbColor::new(0x89, 0xb4, 0xfa),
        RgbColor::new(0xf5, 0xc2, 0xe7),
        RgbColor::new(0x94, 0xe2, 0xd5),
        RgbColor::new(0xba, 0xc2, 0xde),
        RgbColor::new(0x58, 0x5b, 0x70),
        RgbColor::new(0xf3, 0x8b, 0xa8),
        RgbColor::new(0xa6, 0xe3, 0xa1),
        RgbColor::new(0xf9, 0xe2, 0xaf),
        RgbColor::new(0x89, 0xb4, 0xfa),
        RgbColor::new(0xf5, 0xc2, 0xe7),
        RgbColor::new(0x94, 0xe2, 0xd5),
        RgbColor::new(0xa6, 0xad, 0xc8),
    ],
};

pub const GITHUB_LIGHT_TERM: TerminalPalette = TerminalPalette {
    background: RgbColor::new(0xf6, 0xf8, 0xfa),
    foreground: RgbColor::new(0x1f, 0x23, 0x28),
    cursor: RgbColor::new(0x09, 0x69, 0xda),
    cursor_accent: RgbColor::new(0xf6, 0xf8, 0xfa),
    selection_rgba: [0x09, 0x69, 0xda, 0x33],
    ansi_16: [
        RgbColor::new(0x24, 0x29, 0x2f),
        RgbColor::new(0xcf, 0x22, 0x2e),
        RgbColor::new(0x11, 0x63, 0x29),
        RgbColor::new(0x4d, 0x2d, 0x00),
        RgbColor::new(0x09, 0x69, 0xda),
        RgbColor::new(0x82, 0x50, 0xdf),
        RgbColor::new(0x1b, 0x7c, 0x83),
        RgbColor::new(0x6e, 0x77, 0x81),
        RgbColor::new(0x57, 0x60, 0x6a),
        RgbColor::new(0xa4, 0x0e, 0x26),
        RgbColor::new(0x1a, 0x7f, 0x37),
        RgbColor::new(0x63, 0x3c, 0x01),
        RgbColor::new(0x21, 0x8b, 0xff),
        RgbColor::new(0xa4, 0x75, 0xf9),
        RgbColor::new(0x31, 0x92, 0xaa),
        RgbColor::new(0x1f, 0x23, 0x28),
    ],
};

pub const NATIVE_DARK_TERM: TerminalPalette = TerminalPalette {
    background: RgbColor::new(0x1e, 0x1e, 0x1e),
    foreground: RgbColor::new(0xf2, 0xf2, 0xf2),
    cursor: RgbColor::new(0x92, 0x92, 0x92),
    cursor_accent: RgbColor::new(0x1e, 0x1e, 0x1e),
    selection_rgba: [0x64, 0x94, 0xed, 0x59],
    ansi_16: [
        RgbColor::new(0x00, 0x00, 0x00),
        RgbColor::new(0x99, 0x00, 0x00),
        RgbColor::new(0x00, 0xa6, 0x00),
        RgbColor::new(0x99, 0x99, 0x00),
        RgbColor::new(0x20, 0x66, 0xd0),
        RgbColor::new(0xb2, 0x00, 0xb2),
        RgbColor::new(0x00, 0xa6, 0xb2),
        RgbColor::new(0xbf, 0xbf, 0xbf),
        RgbColor::new(0x66, 0x66, 0x66),
        RgbColor::new(0xe5, 0x00, 0x00),
        RgbColor::new(0x00, 0xd9, 0x00),
        RgbColor::new(0xe5, 0xe5, 0x00),
        RgbColor::new(0x4f, 0x8f, 0xf7),
        RgbColor::new(0xe5, 0x00, 0xe5),
        RgbColor::new(0x00, 0xe5, 0xe5),
        RgbColor::new(0xe5, 0xe5, 0xe5),
    ],
};

pub const NATIVE_LIGHT_TERM: TerminalPalette = TerminalPalette {
    background: RgbColor::new(0xff, 0xff, 0xff),
    foreground: RgbColor::new(0x00, 0x00, 0x00),
    cursor: RgbColor::new(0x92, 0x92, 0x92),
    cursor_accent: RgbColor::new(0xff, 0xff, 0xff),
    selection_rgba: [0xa4, 0xcd, 0xff, 0xa6],
    ansi_16: [
        RgbColor::new(0x00, 0x00, 0x00),
        RgbColor::new(0x99, 0x00, 0x00),
        RgbColor::new(0x00, 0xa6, 0x00),
        RgbColor::new(0x99, 0x99, 0x00),
        RgbColor::new(0x00, 0x00, 0xb2),
        RgbColor::new(0xb2, 0x00, 0xb2),
        RgbColor::new(0x00, 0xa6, 0xb2),
        RgbColor::new(0xbf, 0xbf, 0xbf),
        RgbColor::new(0x66, 0x66, 0x66),
        RgbColor::new(0xe5, 0x00, 0x00),
        RgbColor::new(0x00, 0xd9, 0x00),
        RgbColor::new(0xb5, 0x89, 0x00),
        RgbColor::new(0x00, 0x00, 0xff),
        RgbColor::new(0xe5, 0x00, 0xe5),
        RgbColor::new(0x00, 0xa6, 0xb2),
        RgbColor::new(0xe5, 0xe5, 0xe5),
    ],
};

pub struct TerminalFontOption {
    pub id: &'static str,
    pub label: Msg,
    pub font_family: &'static str,
}

pub const TERMINAL_FONT_OPTIONS: &[TerminalFontOption] = &[
    TerminalFontOption {
        id: "jetbrains",
        label: Msg::SettingsTerminalFontJetbrains,
        font_family: "JetBrains Mono",
    },
    TerminalFontOption {
        id: "sf_mono",
        label: Msg::SettingsTerminalFontSfMono,
        font_family: if cfg!(target_os = "macos") {
            "SF Mono"
        } else {
            "Cascadia Mono"
        },
    },
    TerminalFontOption {
        id: "fira_code",
        label: Msg::SettingsTerminalFontFiraCode,
        font_family: "Fira Code",
    },
    TerminalFontOption {
        id: "cascadia",
        label: Msg::SettingsTerminalFontCascadia,
        font_family: "Cascadia Code",
    },
    TerminalFontOption {
        id: "system",
        label: Msg::SettingsTerminalFontSystem,
        font_family: if cfg!(windows) {
            "Consolas"
        } else if cfg!(target_os = "macos") {
            "Menlo"
        } else {
            "monospace"
        },
    },
];

pub struct TerminalSchemeOption {
    pub id: &'static str,
    pub label: Msg,
}

pub const TERMINAL_COLOR_SCHEMES: &[TerminalSchemeOption] = &[
    TerminalSchemeOption {
        id: "follow",
        label: Msg::SettingsTerminalSchemeFollow,
    },
    TerminalSchemeOption {
        id: "native",
        label: Msg::SettingsTerminalSchemeNative,
    },
    TerminalSchemeOption {
        id: "antigravity_dark",
        label: Msg::SettingsTerminalSchemeAntigravityDark,
    },
    TerminalSchemeOption {
        id: "antigravity_light",
        label: Msg::SettingsTerminalSchemeAntigravityLight,
    },
    TerminalSchemeOption {
        id: "tokyo_night",
        label: Msg::SettingsTerminalSchemeTokyoNight,
    },
    TerminalSchemeOption {
        id: "one_dark",
        label: Msg::SettingsTerminalSchemeOneDark,
    },
    TerminalSchemeOption {
        id: "catppuccin_mocha",
        label: Msg::SettingsTerminalSchemeCatppuccinMocha,
    },
    TerminalSchemeOption {
        id: "github_light",
        label: Msg::SettingsTerminalSchemeGithubLight,
    },
];

static INSTALLED_FONT_FILES: LazyLock<Vec<String>> = LazyLock::new(|| {
    let mut dirs: Vec<PathBuf> = Vec::new();
    #[cfg(windows)]
    {
        if let Ok(windir) = std::env::var("WINDIR") {
            dirs.push(PathBuf::from(windir).join("Fonts"));
        } else {
            dirs.push(PathBuf::from(r"C:\Windows\Fonts"));
        }
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            dirs.push(PathBuf::from(local).join(r"Microsoft\Windows\Fonts"));
        }
    }
    #[cfg(target_os = "macos")]
    {
        dirs.push(PathBuf::from("/System/Library/Fonts"));
        dirs.push(PathBuf::from("/System/Library/Fonts/Supplemental"));
        dirs.push(PathBuf::from("/Library/Fonts"));
        if let Some(home) = dirs::home_dir() {
            dirs.push(home.join("Library/Fonts"));
        }
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        dirs.push(PathBuf::from("/usr/share/fonts"));
        dirs.push(PathBuf::from("/usr/local/share/fonts"));
        if let Some(home) = dirs::home_dir() {
            dirs.push(home.join(".local/share/fonts"));
            dirs.push(home.join(".fonts"));
        }
    }

    let mut out = Vec::new();
    fn collect_fonts(dir: &std::path::Path, depth: u8, out: &mut Vec<String>) {
        if depth > 3 {
            return;
        }
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                collect_fonts(&path, depth + 1, out);
            } else if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                let lower = name.to_ascii_lowercase();
                if lower.ends_with(".ttf")
                    || lower.ends_with(".ttc")
                    || lower.ends_with(".otf")
                {
                    out.push(lower);
                }
            }
        }
    }
    for d in dirs {
        collect_fonts(&d, 0, &mut out);
    }
    out
});

pub fn is_font_family_installed(family: &str) -> bool {
    let files = &*INSTALLED_FONT_FILES;
    if files.is_empty() {
        // Fallback conservatively only to OS built-in fonts if font dirs are unreadable.
        return matches!(
            family,
            "Consolas" | "Menlo" | "Segoe UI" | "monospace" | "sans-serif"
        );
    }
    let patterns: &[&str] = match family {
        "JetBrains Mono" => &["jetbrainsmono", "jetbrains mono"],
        "Cascadia Mono" => &["cascadiamono", "cascadia mono"],
        "Cascadia Code" => &["cascadiacode", "cascadia code", "cascadia."],
        "Fira Code" => &["firacode", "fira code"],
        "SF Mono" => &["sf-mono", "sfmono", "sf mono"],
        "Menlo" => &["menlo"],
        "Monaco" => &["monaco"],
        "Consolas" => &["consola"],
        "Lucida Console" => &["lucon"],
        "Courier New" => &["cour.ttf", "courier"],
        "DejaVu Sans Mono" => &["dejavusansmono"],
        "Liberation Mono" => &["liberationmono"],
        "Ubuntu Mono" => &["ubuntumono"],
        "Noto Sans Mono" => &["notosansmono"],
        "Microsoft YaHei UI" => &["msyh"],
        "Segoe UI" => &["segoeui"],
        "PingFang SC" => &["pingfang"],
        "Noto Sans CJK SC" => &["notosanscjk"],
        _ => return false,
    };
    files
        .iter()
        .any(|f| patterns.iter().any(|pat| f.contains(pat)))
}

pub fn best_installed_monospace_font() -> &'static str {
    #[cfg(windows)]
    const CANDIDATES: &[&str] = &[
        "Cascadia Mono",
        "JetBrains Mono",
        "Cascadia Code",
        "Fira Code",
        "Consolas",
        "Lucida Console",
        "Courier New",
    ];
    #[cfg(target_os = "macos")]
    const CANDIDATES: &[&str] = &["SF Mono", "JetBrains Mono", "Menlo", "Monaco"];
    #[cfg(all(unix, not(target_os = "macos")))]
    const CANDIDATES: &[&str] = &[
        "JetBrains Mono",
        "Fira Code",
        "DejaVu Sans Mono",
        "Liberation Mono",
        "Ubuntu Mono",
        "Noto Sans Mono",
    ];

    for &cand in CANDIDATES {
        if is_font_family_installed(cand) {
            return cand;
        }
    }
    if cfg!(windows) {
        "Consolas"
    } else if cfg!(target_os = "macos") {
        "Menlo"
    } else {
        "monospace"
    }
}

pub fn best_installed_ui_font() -> &'static str {
    #[cfg(windows)]
    {
        if is_font_family_installed("Microsoft YaHei UI") {
            return "Microsoft YaHei UI";
        }
        return "Segoe UI";
    }
    #[cfg(target_os = "macos")]
    {
        if is_font_family_installed("PingFang SC") {
            return "PingFang SC";
        }
        return "Helvetica Neue";
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if is_font_family_installed("Noto Sans CJK SC") {
            return "Noto Sans CJK SC";
        }
        return "sans-serif";
    }
}

pub fn resolve_terminal_font_family(id: &str) -> &'static str {
    if let Some(opt) = TERMINAL_FONT_OPTIONS.iter().find(|opt| opt.id == id) {
        if opt.id != "system" && is_font_family_installed(opt.font_family) {
            return opt.font_family;
        }
        if opt.id == "system" && is_font_family_installed(opt.font_family) {
            return opt.font_family;
        }
    }
    best_installed_monospace_font()
}

pub fn resolve_terminal_palette(scheme: &str, app_theme: AppThemeMode) -> TerminalPalette {
    match scheme {
        "follow" => match app_theme {
            AppThemeMode::Light => CHROME_LIGHT_TERM,
            AppThemeMode::Dark => CHROME_DARK_TERM,
        },
        "native" => match app_theme {
            AppThemeMode::Light => NATIVE_LIGHT_TERM,
            AppThemeMode::Dark => NATIVE_DARK_TERM,
        },
        "antigravity_dark" => CHROME_DARK_TERM,
        "antigravity_light" => CHROME_LIGHT_TERM,
        "tokyo_night" => TOKYO_NIGHT_TERM,
        "one_dark" => ONE_DARK_TERM,
        "catppuccin_mocha" => CATPPUCCIN_MOCHA_TERM,
        "github_light" => GITHUB_LIGHT_TERM,
        _ => match app_theme {
            AppThemeMode::Light => CHROME_LIGHT_TERM,
            AppThemeMode::Dark => CHROME_DARK_TERM,
        },
    }
}

#[derive(Debug, Clone)]
pub struct EffectiveTerminalConfig {
    pub font_family: &'static str,
    pub font_size: u8,
    pub cursor_style: String,
    pub cursor_blink: bool,
    pub color_scheme: String,
    pub palette: TerminalPalette,
    pub command_completion: bool,
}

pub fn effective_terminal_config(
    settings: &TerminalSettings,
    is_local: bool,
    app_theme: AppThemeMode,
) -> EffectiveTerminalConfig {
    if is_local && settings.local_mode == "native" {
        return EffectiveTerminalConfig {
            font_family: resolve_terminal_font_family("system"),
            font_size: settings.font_size,
            cursor_style: "block".to_string(),
            cursor_blink: false,
            color_scheme: "native".to_string(),
            palette: resolve_terminal_palette("native", app_theme),
            command_completion: false,
        };
    }
    EffectiveTerminalConfig {
        font_family: resolve_terminal_font_family(&settings.font_family),
        font_size: settings.font_size,
        cursor_style: settings.cursor_style.clone(),
        cursor_blink: settings.cursor_blink,
        color_scheme: settings.color_scheme.clone(),
        palette: resolve_terminal_palette(&settings.color_scheme, app_theme),
        command_completion: settings.command_completion,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_local_mode_overrides_cursor_and_completion() {
        let mut settings = TerminalSettings::default();
        settings.local_mode = "native".to_string();
        settings.cursor_style = "bar".to_string();
        settings.command_completion = true;
        let eff = effective_terminal_config(&settings, true, AppThemeMode::Dark);
        assert_eq!(eff.cursor_style, "block");
        assert!(!eff.cursor_blink);
        assert!(!eff.command_completion);
        assert_eq!(eff.color_scheme, "native");
    }

    #[test]
    fn resolves_all_color_schemes() {
        for opt in TERMINAL_COLOR_SCHEMES {
            let p = resolve_terminal_palette(opt.id, AppThemeMode::Dark);
            assert_ne!(p.background, p.foreground);
        }
    }

    #[test]
    fn resolves_installed_terminal_and_ui_fonts() {
        for opt in TERMINAL_FONT_OPTIONS {
            let resolved = resolve_terminal_font_family(opt.id);
            assert!(!resolved.is_empty());
        }
        assert!(!best_installed_monospace_font().is_empty());
        assert!(!best_installed_ui_font().is_empty());
    }
}
