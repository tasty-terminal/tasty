//! Runtime modeless windows. Sizes are in logical pixels.
use serde::{Deserialize, Serialize};
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Declaration {
    pub id: String,
    pub kind: String,
    pub title_i18n_key: String,
    #[serde(default)]
    pub default_size: Option<[u32; 2]>,
    #[serde(default)]
    pub min_size: Option<[u32; 2]>,
    #[serde(default = "yes")]
    pub resizable: bool,
    #[serde(default)]
    pub multi_instance: bool,
    #[serde(default)]
    pub owner: Owner,
}
fn yes() -> bool {
    true
}
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Owner {
    #[default]
    None,
    Window,
}

impl Declaration {
    pub fn validate(&self) -> Result<(), String> {
        if self.id.is_empty()
            || self.id.len() > 64
            || !self
                .id
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
            || self.title_i18n_key.trim().is_empty()
            || self.title_i18n_key.len() > 192
            || self.kind.is_empty()
        {
            return Err("invalid plugin window declaration".into());
        }
        for size in [self.default_size, self.min_size].into_iter().flatten() {
            if size.iter().any(|v| !(1..=8192).contains(v)) {
                return Err("invalid window size".into());
            }
        }
        if let (Some([w, h]), Some([x, y])) = (self.default_size, self.min_size)
            && (w < x || h < y)
        {
            return Err("default size below minimum".into());
        }
        Ok(())
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Opened {
    pub window_id: u64,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn declarations_do_not_grant_focus_or_silent_restore() {
        let raw = json!({"id":"doc","kind":"viewer","title_i18n_key":"viewer.title"});
        let mut decl: Declaration = serde_json::from_value(raw.clone()).unwrap();
        assert_eq!(decl.owner, Owner::None);
        assert!(!decl.multi_instance);
        assert!(decl.resizable);
        decl.validate().unwrap();
        decl.default_size = Some([800, 500]);
        decl.min_size = Some([900, 200]);
        assert!(decl.validate().is_err());
        decl.min_size = Some([0, 1]);
        assert!(decl.validate().is_err());
        for key in ["focus", "active", "restore", "modality", "plugin_id"] {
            let mut param = raw.clone();
            param[key] = json!(true);
            assert!(serde_json::from_value::<Declaration>(param).is_err());
        }
    }
}
