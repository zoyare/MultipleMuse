//! Launch-at-sign-in (stage 3, P1-8), default off.
//!
//! Implementation choice: the per-user registry Run key, driven through
//! the built-in `reg.exe`. This is the simplest reliable mechanism on
//! Windows — no extra plugin dependency, no admin rights, and the state
//! the UI shows is read back from the registry itself, so it cannot drift
//! from what Windows will actually do. (The Tauri autostart plugin does
//! the same registry write under the hood on Windows.)

use std::path::Path;

pub const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
pub const VALUE_NAME: &str = "MultipleMuse";

/// Registry value data for the Run key: the quoted executable path.
pub fn run_value(exe: &Path) -> String {
    format!("\"{}\"", exe.display())
}

/// Extract our value from `reg query` output, if present.
/// Typical line: `    MultipleMuse    REG_SZ    "C:\...\multiple-muse.exe"`
pub fn parse_query_output(output: &str) -> Option<String> {
    for line in output.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix(VALUE_NAME) {
            let rest = rest.trim_start();
            if let Some(value) = rest.strip_prefix("REG_SZ") {
                return Some(value.trim().to_string());
            }
            if let Some(value) = rest.strip_prefix("REG_EXPAND_SZ") {
                return Some(value.trim().to_string());
            }
        }
    }
    None
}

/// Enabled means: a Run value exists and points at this executable
/// (a stale path from a moved install does not count).
pub fn is_enabled_from_query(output: &str, exe: &Path) -> bool {
    match parse_query_output(output) {
        Some(value) => value
            .trim_matches('"')
            .eq_ignore_ascii_case(&exe.to_string_lossy()),
        None => false,
    }
}

fn current_exe() -> Result<std::path::PathBuf, String> {
    std::env::current_exe().map_err(|e| format!("无法确定程序路径：{e}"))
}

/// `reg.exe` without flashing a console window (this is a GUI app;
/// spawning a console child otherwise pops a black window briefly,
/// including the query that runs at every startup).
#[cfg(windows)]
fn reg_command() -> std::process::Command {
    use std::os::windows::process::CommandExt;
    let mut cmd = std::process::Command::new("reg");
    cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    cmd
}

/// Actual autostart state, read from the registry.
#[cfg(windows)]
pub fn query() -> bool {
    let Ok(exe) = current_exe() else { return false };
    let output = reg_command()
        .args(["query", RUN_KEY, "/v", VALUE_NAME])
        .output();
    match output {
        Ok(out) => is_enabled_from_query(&String::from_utf8_lossy(&out.stdout), &exe),
        Err(_) => false,
    }
}

#[cfg(not(windows))]
pub fn query() -> bool {
    false
}

/// Turn autostart on/off and return the state read back afterwards.
#[cfg(windows)]
pub fn set(enabled: bool) -> Result<bool, String> {
    let exe = current_exe()?;
    let status = if enabled {
        reg_command()
            .args([
                "add", RUN_KEY, "/v", VALUE_NAME, "/t", "REG_SZ", "/d",
                &run_value(&exe), "/f",
            ])
            .status()
    } else {
        reg_command()
            .args(["delete", RUN_KEY, "/v", VALUE_NAME, "/f"])
            .status()
    }
    .map_err(|e| format!("调用 reg.exe 失败：{e}"))?;
    let actual = query();
    if actual != enabled {
        return Err(format!(
            "开机自启{}失败（reg.exe 退出码 {:?}），当前状态未改变",
            if enabled { "开启" } else { "关闭" },
            status.code()
        ));
    }
    Ok(actual)
}

#[cfg(not(windows))]
pub fn set(_enabled: bool) -> Result<bool, String> {
    Err("开机自启仅支持 Windows".into())
}

/// If the stored preference says autostart is on but the registry entry is
/// missing or points at an old path (app moved / green build relocated),
/// rewrite it for the current executable. Best-effort, never fatal.
pub fn reconcile(preference_on: bool) {
    if preference_on && !query() {
        let _ = set(true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    const SAMPLE: &str = "\r\nHKEY_CURRENT_USER\\Software\\Microsoft\\Windows\\CurrentVersion\\Run\r\n    MultipleMuse    REG_SZ    \"C:\\Apps\\MultipleMuse\\multiple-muse.exe\"\r\n    OtherApp    REG_SZ    \"C:\\other.exe\"\r\n";

    #[test]
    fn parses_reg_query_output() {
        assert_eq!(
            parse_query_output(SAMPLE).as_deref(),
            Some("\"C:\\Apps\\MultipleMuse\\multiple-muse.exe\"")
        );
        assert_eq!(parse_query_output("ERROR: The system was unable to find"), None);
        assert_eq!(parse_query_output(""), None);
    }

    #[test]
    fn enabled_only_when_value_points_at_this_exe() {
        let exe = PathBuf::from(r"C:\Apps\MultipleMuse\multiple-muse.exe");
        assert!(is_enabled_from_query(SAMPLE, &exe));
        let moved = PathBuf::from(r"D:\Elsewhere\multiple-muse.exe");
        assert!(!is_enabled_from_query(SAMPLE, &moved), "旧路径不算已开启");
        assert!(!is_enabled_from_query("", &exe));
    }

    #[test]
    fn run_value_is_quoted_path() {
        assert_eq!(
            run_value(Path::new(r"C:\Program Files\MM\multiple-muse.exe")),
            "\"C:\\Program Files\\MM\\multiple-muse.exe\""
        );
    }
}
