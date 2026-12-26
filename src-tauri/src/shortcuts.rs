//! Customizable global shortcuts (stage 8).
//!
//! Specs are strings like "ctrl+shift+k", "alt+`", "ctrl+1". Parsing is
//! strict: unknown modifiers/keys are errors, never silently ignored, so
//! the settings UI can show exactly what is wrong. At least one modifier
//! is required (a bare letter as a system-wide hotkey would hijack typing
//! everywhere).

use crate::store::Shortcuts;
use tauri_plugin_global_shortcut::{Code, Modifiers, Shortcut};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShortcutAction {
    Account(usize),
    Previous,
    /// Reserved for a future next-account shortcut (MMKEY:next).
    #[allow(dead_code)]
    Next,
    Palette,
    ToggleFloating,
}

pub fn parse_modifiers(spec: &str) -> Result<Modifiers, String> {
    let mut mods = Modifiers::empty();
    for part in spec.split('+') {
        match part.trim().to_ascii_lowercase().as_str() {
            "ctrl" | "control" => mods |= Modifiers::CONTROL,
            "shift" => mods |= Modifiers::SHIFT,
            "alt" => mods |= Modifiers::ALT,
            "meta" | "win" | "super" | "cmd" => mods |= Modifiers::META,
            "" => return Err("快捷键不能为空".into()),
            other => return Err(format!("未知修饰键：{other}（可用 ctrl/shift/alt/meta）")),
        }
    }
    if mods.is_empty() {
        return Err("快捷键至少需要一个修饰键（ctrl/shift/alt/meta）".into());
    }
    Ok(mods)
}

pub fn parse_code(key: &str) -> Result<Code, String> {
    let k = key.trim().to_ascii_lowercase();
    let code = match k.as_str() {
        "`" | "backquote" => Code::Backquote,
        "1" => Code::Digit1, "2" => Code::Digit2, "3" => Code::Digit3,
        "4" => Code::Digit4, "5" => Code::Digit5, "6" => Code::Digit6,
        "7" => Code::Digit7, "8" => Code::Digit8, "9" => Code::Digit9,
        "0" => Code::Digit0,
        "a" => Code::KeyA, "b" => Code::KeyB, "c" => Code::KeyC, "d" => Code::KeyD,
        "e" => Code::KeyE, "f" => Code::KeyF, "g" => Code::KeyG, "h" => Code::KeyH,
        "i" => Code::KeyI, "j" => Code::KeyJ, "k" => Code::KeyK, "l" => Code::KeyL,
        "m" => Code::KeyM, "n" => Code::KeyN, "o" => Code::KeyO, "p" => Code::KeyP,
        "q" => Code::KeyQ, "r" => Code::KeyR, "s" => Code::KeyS, "t" => Code::KeyT,
        "u" => Code::KeyU, "v" => Code::KeyV, "w" => Code::KeyW, "x" => Code::KeyX,
        "y" => Code::KeyY, "z" => Code::KeyZ,
        "space" => Code::Space,
        "tab" => Code::Tab,
        "enter" => Code::Enter,
        "esc" | "escape" => Code::Escape,
        "left" => Code::ArrowLeft, "right" => Code::ArrowRight,
        "up" => Code::ArrowUp, "down" => Code::ArrowDown,
        "f1" => Code::F1, "f2" => Code::F2, "f3" => Code::F3, "f4" => Code::F4,
        "f5" => Code::F5, "f6" => Code::F6, "f7" => Code::F7, "f8" => Code::F8,
        "f9" => Code::F9, "f10" => Code::F10, "f11" => Code::F11, "f12" => Code::F12,
        _ => return Err(format!("未知按键：{key}（可用字母/数字/`/space/tab/方向键/F1-F12）")),
    };
    Ok(code)
}

/// Parse "ctrl+shift+k" into a Shortcut. The last segment is the key,
/// everything before it must be modifiers.
pub fn parse_shortcut(spec: &str) -> Result<Shortcut, String> {
    let parts: Vec<&str> = spec.split('+').map(|p| p.trim()).filter(|p| !p.is_empty()).collect();
    if parts.len() < 2 {
        return Err(format!("快捷键「{spec}」需要修饰键+按键，如 ctrl+k"));
    }
    let (key, mods) = parts.split_last().unwrap();
    Ok(Shortcut::new(Some(parse_modifiers(&mods.join("+"))?), parse_code(key)?))
}

/// Normalize a spec for display/storage: lowercase, canonical modifier
/// order ctrl, alt, shift, meta.
pub fn normalize_spec(spec: &str) -> Result<String, String> {
    let shortcut = parse_shortcut(spec)?;
    let mut out: Vec<&str> = Vec::new();
    if shortcut.mods.contains(Modifiers::CONTROL) { out.push("ctrl"); }
    if shortcut.mods.contains(Modifiers::ALT) { out.push("alt"); }
    if shortcut.mods.contains(Modifiers::SHIFT) { out.push("shift"); }
    if shortcut.mods.contains(Modifiers::META) { out.push("meta"); }
    let key = spec.rsplit('+').next().unwrap_or("").trim().to_ascii_lowercase();
    out.push(match key.as_str() {
        "backquote" => "`",
        "escape" => "esc",
        other => other,
    });
    Ok(out.join("+"))
}

pub fn normalize_modifier_spec(spec: &str) -> Result<String, String> {
    let mods = parse_modifiers(spec)?;
    let mut out: Vec<&str> = Vec::new();
    if mods.contains(Modifiers::CONTROL) { out.push("ctrl"); }
    if mods.contains(Modifiers::ALT) { out.push("alt"); }
    if mods.contains(Modifiers::SHIFT) { out.push("shift"); }
    if mods.contains(Modifiers::META) { out.push("meta"); }
    Ok(out.join("+"))
}

/// Validate + normalize the whole set, including conflicts *within* the
/// set (the switch digits must not collide with the other three).
pub fn validate_shortcuts(s: &Shortcuts) -> Result<Shortcuts, String> {
    let out = Shortcuts {
        switch_modifier: normalize_modifier_spec(&s.switch_modifier)?,
        previous: normalize_spec(&s.previous)?,
        palette: normalize_spec(&s.palette)?,
        floating: normalize_spec(&s.floating)?,
    };
    let specs = build_specs(&out)?;
    for i in 0..specs.len() {
        for j in i + 1..specs.len() {
            if specs[i].0 == specs[j].0 {
                return Err(format!(
                    "快捷键冲突：「{}」与「{}」相同，请改一个",
                    specs[i].1, specs[j].1
                ));
            }
        }
    }
    Ok(out)
}

/// All (shortcut, display name, action) triples for a settings set.
pub fn build_specs(s: &Shortcuts) -> Result<Vec<(Shortcut, String, ShortcutAction)>, String> {
    let mods = parse_modifiers(&s.switch_modifier)?;
    let digits = [
        Code::Digit1, Code::Digit2, Code::Digit3, Code::Digit4, Code::Digit5,
        Code::Digit6, Code::Digit7, Code::Digit8, Code::Digit9,
    ];
    let mut out: Vec<(Shortcut, String, ShortcutAction)> = digits
        .into_iter()
        .enumerate()
        .map(|(i, code)| {
            (
                Shortcut::new(Some(mods), code),
                format!("{}+{}", s.switch_modifier, i + 1),
                ShortcutAction::Account(i),
            )
        })
        .collect();
    out.push((parse_shortcut(&s.previous)?, s.previous.clone(), ShortcutAction::Previous));
    out.push((parse_shortcut(&s.palette)?, s.palette.clone(), ShortcutAction::Palette));
    out.push((parse_shortcut(&s.floating)?, s.floating.clone(), ShortcutAction::ToggleFloating));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_stage7() {
        let specs = build_specs(&Shortcuts::default()).unwrap();
        assert_eq!(specs.len(), 12);
        assert_eq!(specs[0].1, "ctrl+1");
        assert_eq!(specs[9].1, "ctrl+`");
        assert_eq!(specs[10].1, "ctrl+k");
        assert_eq!(specs[11].1, "ctrl+shift+m");
        assert_eq!(validate_shortcuts(&Shortcuts::default()).unwrap(), Shortcuts::default());
    }

    #[test]
    fn parse_and_normalize() {
        assert_eq!(normalize_spec("Shift+CTRL+K").unwrap(), "ctrl+shift+k");
        assert_eq!(normalize_spec("alt+backquote").unwrap(), "alt+`");
        assert_eq!(normalize_modifier_spec("shift+ctrl").unwrap(), "ctrl+shift");
        assert!(parse_shortcut("k").is_err(), "无修饰键应拒绝");
        assert!(parse_shortcut("ctrl+banana").is_err());
        assert!(parse_shortcut("hyper+k").is_err());
        assert!(parse_shortcut("").is_err());
    }

    #[test]
    fn internal_conflicts_detected() {
        let mut s = Shortcuts::default();
        s.palette = "ctrl+1".into();
        assert!(validate_shortcuts(&s).is_err(), "与切窗数字冲突");
        let mut s = Shortcuts::default();
        s.floating = s.palette.clone();
        assert!(validate_shortcuts(&s).is_err(), "命令面板与悬浮窗冲突");
        let mut s = Shortcuts::default();
        s.switch_modifier = "alt".into();
        s.palette = "ctrl+1".into();
        assert!(validate_shortcuts(&s).is_ok(), "不同修饰键不冲突");
    }
}
