#[derive(Clone, Copy)]
pub struct Rgba {
    pub r: f64,
    pub g: f64,
    pub b: f64,
    pub a: f64,
}

impl Rgba {
    pub const fn hex(rgb: u32) -> Self {
        Self {
            r: ((rgb >> 16) & 0xff) as f64 / 255.0,
            g: ((rgb >> 8) & 0xff) as f64 / 255.0,
            b: (rgb & 0xff) as f64 / 255.0,
            a: 1.0,
        }
    }

    pub const fn from_rgba(r: u8, g: u8, b: u8, a: f64) -> Self {
        Self {
            r: r as f64 / 255.0,
            g: g as f64 / 255.0,
            b: b as f64 / 255.0,
            a,
        }
    }

    pub const fn with_alpha(self, scale: f64) -> Self {
        Self {
            r: self.r,
            g: self.g,
            b: self.b,
            a: self.a * scale,
        }
    }
}

#[derive(Clone, Copy)]
pub struct BgColor {
    pub name: &'static str,
    pub bg: Rgba,
    pub ink: Rgba,
    pub outline: Rgba,
    pub hud_bg: Rgba,
    pub hud_ink: Rgba,
}

pub const BG_COLORS: [BgColor; 12] = [
    BgColor {
        name: "white",
        bg: Rgba::hex(0xffffff),
        ink: Rgba::hex(0x000000),
        outline: Rgba::hex(0xd9d9d9),
        hud_bg: Rgba::from_rgba(0, 0, 0, 0.08),
        hud_ink: Rgba::from_rgba(0, 0, 0, 0.72),
    },
    BgColor {
        name: "red",
        bg: Rgba::hex(0xff2b2b),
        ink: Rgba::hex(0x000000),
        outline: Rgba::hex(0xffffff),
        hud_bg: Rgba::from_rgba(0, 0, 0, 0.14),
        hud_ink: Rgba::from_rgba(0, 0, 0, 0.86),
    },
    BgColor {
        name: "orange",
        bg: Rgba::hex(0xff7a00),
        ink: Rgba::hex(0x000000),
        outline: Rgba::hex(0xffffff),
        hud_bg: Rgba::from_rgba(0, 0, 0, 0.12),
        hud_ink: Rgba::from_rgba(0, 0, 0, 0.86),
    },
    BgColor {
        name: "yellow",
        bg: Rgba::hex(0xffe600),
        ink: Rgba::hex(0x000000),
        outline: Rgba::hex(0xffffff),
        hud_bg: Rgba::from_rgba(0, 0, 0, 0.10),
        hud_ink: Rgba::from_rgba(0, 0, 0, 0.84),
    },
    BgColor {
        name: "green",
        bg: Rgba::hex(0x8ace00),
        ink: Rgba::hex(0x000000),
        outline: Rgba::hex(0xffffff),
        hud_bg: Rgba::from_rgba(0, 0, 0, 0.10),
        hud_ink: Rgba::from_rgba(0, 0, 0, 0.86),
    },
    BgColor {
        name: "blue",
        bg: Rgba::hex(0x1e6bff),
        ink: Rgba::hex(0x000000),
        outline: Rgba::hex(0xffffff),
        hud_bg: Rgba::from_rgba(255, 255, 255, 0.16),
        hud_ink: Rgba::from_rgba(255, 255, 255, 0.94),
    },
    BgColor {
        name: "indigo",
        bg: Rgba::hex(0x3f00ff),
        ink: Rgba::hex(0x000000),
        outline: Rgba::hex(0xffffff),
        hud_bg: Rgba::from_rgba(255, 255, 255, 0.16),
        hud_ink: Rgba::from_rgba(255, 255, 255, 0.94),
    },
    BgColor {
        name: "purple",
        bg: Rgba::hex(0x8b2cff),
        ink: Rgba::hex(0x000000),
        outline: Rgba::hex(0xffffff),
        hud_bg: Rgba::from_rgba(255, 255, 255, 0.16),
        hud_ink: Rgba::from_rgba(255, 255, 255, 0.94),
    },
    BgColor {
        name: "pink",
        bg: Rgba::hex(0xff6ec7),
        ink: Rgba::hex(0x000000),
        outline: Rgba::hex(0xffffff),
        hud_bg: Rgba::from_rgba(0, 0, 0, 0.12),
        hud_ink: Rgba::from_rgba(0, 0, 0, 0.86),
    },
    BgColor {
        name: "cyan",
        bg: Rgba::hex(0x00e5ff),
        ink: Rgba::hex(0x000000),
        outline: Rgba::hex(0xffffff),
        hud_bg: Rgba::from_rgba(0, 0, 0, 0.10),
        hud_ink: Rgba::from_rgba(0, 0, 0, 0.86),
    },
    BgColor {
        name: "black",
        bg: Rgba::hex(0x000000),
        ink: Rgba::hex(0xffffff),
        outline: Rgba::hex(0x2b2b2b),
        hud_bg: Rgba::from_rgba(255, 255, 255, 0.14),
        hud_ink: Rgba::from_rgba(255, 255, 255, 0.88),
    },
    BgColor {
        name: "gray",
        bg: Rgba::hex(0xbdbdbd),
        ink: Rgba::hex(0x000000),
        outline: Rgba::hex(0xffffff),
        hud_bg: Rgba::from_rgba(0, 0, 0, 0.10),
        hud_ink: Rgba::from_rgba(0, 0, 0, 0.84),
    },
];

pub use brtlyrics_core::live::{IdleMode, TextMode};

pub const WHITE_INDEX: usize = 0;
pub const BLACK_INDEX: usize = 10;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum StyleMode {
    Brat,
    Outline,
}

impl StyleMode {
    pub fn toggle(self) -> Self {
        match self {
            Self::Brat => Self::Outline,
            Self::Outline => Self::Brat,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Brat => "brat",
            Self::Outline => "outline",
        }
    }
}

pub const DEMO_PARAGRAPHS: [&str; 3] = [
    "turn it up until the speakers shake we came here just to lose track of every hour tonight",
    "every single word snaps right onto the screen building line by line until the whole square is full",
    "late night glow running through the room press z to flip the color from white all the way to black",
];

pub const TARGET_LANGS: [(&str, &str); 110] = [
    ("en", "English"),
    ("af", "Afrikaans"),
    ("sq", "Albanian"),
    ("am", "Amharic"),
    ("ar", "Arabic"),
    ("hy", "Armenian"),
    ("as", "Assamese"),
    ("az", "Azerbaijani"),
    ("eu", "Basque"),
    ("be", "Belarusian"),
    ("bn", "Bengali"),
    ("bs", "Bosnian"),
    ("bg", "Bulgarian"),
    ("ca", "Catalan"),
    ("ceb", "Cebuano"),
    ("ny", "Chichewa"),
    ("zh-CN", "Chinese (Simplified)"),
    ("zh-TW", "Chinese (Traditional)"),
    ("co", "Corsican"),
    ("hr", "Croatian"),
    ("cs", "Czech"),
    ("da", "Danish"),
    ("nl", "Dutch"),
    ("eo", "Esperanto"),
    ("et", "Estonian"),
    ("tl", "Filipino"),
    ("fi", "Finnish"),
    ("fr", "French"),
    ("fy", "Frisian"),
    ("gl", "Galician"),
    ("ka", "Georgian"),
    ("de", "German"),
    ("el", "Greek"),
    ("gu", "Gujarati"),
    ("ht", "Haitian Creole"),
    ("ha", "Hausa"),
    ("haw", "Hawaiian"),
    ("he", "Hebrew"),
    ("hi", "Hindi"),
    ("hmn", "Hmong"),
    ("hu", "Hungarian"),
    ("is", "Icelandic"),
    ("ig", "Igbo"),
    ("id", "Indonesian"),
    ("ga", "Irish"),
    ("it", "Italian"),
    ("ja", "Japanese"),
    ("jv", "Javanese"),
    ("kn", "Kannada"),
    ("kk", "Kazakh"),
    ("km", "Khmer"),
    ("rw", "Kinyarwanda"),
    ("ko", "Korean"),
    ("ku", "Kurdish"),
    ("ky", "Kyrgyz"),
    ("lo", "Lao"),
    ("la", "Latin"),
    ("lv", "Latvian"),
    ("lt", "Lithuanian"),
    ("lb", "Luxembourgish"),
    ("mk", "Macedonian"),
    ("mg", "Malagasy"),
    ("ms", "Malay"),
    ("ml", "Malayalam"),
    ("mt", "Maltese"),
    ("mi", "Maori"),
    ("mr", "Marathi"),
    ("mn", "Mongolian"),
    ("my", "Myanmar (Burmese)"),
    ("ne", "Nepali"),
    ("no", "Norwegian"),
    ("or", "Odia"),
    ("ps", "Pashto"),
    ("fa", "Persian"),
    ("pl", "Polish"),
    ("pt", "Portuguese"),
    ("pa", "Punjabi"),
    ("ro", "Romanian"),
    ("ru", "Russian"),
    ("sm", "Samoan"),
    ("gd", "Scots Gaelic"),
    ("sr", "Serbian"),
    ("st", "Sesotho"),
    ("sn", "Shona"),
    ("sd", "Sindhi"),
    ("si", "Sinhala"),
    ("sk", "Slovak"),
    ("sl", "Slovenian"),
    ("so", "Somali"),
    ("es", "Spanish"),
    ("su", "Sundanese"),
    ("sw", "Swahili"),
    ("sv", "Swedish"),
    ("tg", "Tajik"),
    ("ta", "Tamil"),
    ("tt", "Tatar"),
    ("te", "Telugu"),
    ("th", "Thai"),
    ("tr", "Turkish"),
    ("tk", "Turkmen"),
    ("uk", "Ukrainian"),
    ("ur", "Urdu"),
    ("ug", "Uyghur"),
    ("uz", "Uzbek"),
    ("vi", "Vietnamese"),
    ("cy", "Welsh"),
    ("xh", "Xhosa"),
    ("yi", "Yiddish"),
    ("yo", "Yoruba"),
    ("zu", "Zulu"),
];
