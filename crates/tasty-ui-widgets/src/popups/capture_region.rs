//! The Windows picker and gallery use the same theme-independent picture inks.
use tasty_design_tokens::dtcg::{self, ThemeMode};
use tasty_type_appearance::{color::HexColor, theme::Theme};

#[derive(Clone, Copy)]
pub struct CaptureInks {
    pub dim: HexColor,
    pub opacity: f32,
    pub light: HexColor,
    pub dark: HexColor,
}

impl CaptureInks {
    pub fn for_theme(theme: &Theme) -> Result<Self, String> {
        static MOCHA: std::sync::OnceLock<Result<CaptureInks, String>> = std::sync::OnceLock::new();
        static LATTE: std::sync::OnceLock<Result<CaptureInks, String>> = std::sync::OnceLock::new();
        let (cache, mode) = if theme.is_light {
            (&LATTE, ThemeMode::Latte)
        } else {
            (&MOCHA, ThemeMode::Mocha)
        };
        cache.get_or_init(|| Self::resolve(mode)).clone()
    }

    fn resolve(mode: ThemeMode) -> Result<Self, String> {
        let tokens = dtcg::parse(tasty_design_tokens::DTCG_JSON).map_err(|e| e.to_string())?;
        let value = |name: &str| tokens.resolve(name, mode).map_err(|e| e.to_string());
        let edge =
            |name: &str| HexColor::from_hex(&value(name)?).ok_or_else(|| format!("invalid {name}"));
        let dim = value("semantic.capture-dim-bg")?;
        let invalid = || "invalid capture dim token".to_owned();
        let mut parts = dim
            .strip_prefix("rgba(")
            .and_then(|v| v.strip_suffix(')'))
            .ok_or_else(invalid)?
            .split(',')
            .map(str::trim);
        let mut component = || {
            parts
                .next()
                .and_then(|v| v.parse::<u8>().ok())
                .ok_or_else(invalid)
        };
        let dim = HexColor {
            r: component()?,
            g: component()?,
            b: component()?,
            a: u8::MAX,
        };
        let opacity = parts
            .next()
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|v| (0.0..=1.0).contains(v))
            .ok_or_else(invalid)?;
        if parts.next().is_some() {
            return Err(invalid());
        }
        Ok(Self {
            dim,
            opacity,
            light: edge("semantic.capture-edge-light")?,
            dark: edge("semantic.capture-edge-dark")?,
        })
    }
}
