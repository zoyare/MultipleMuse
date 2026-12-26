//! Download support for account windows (stage 9, hardened v0.12.2).
//!
//! Native downloads route through `on_download` in lib.rs. Chat
//! attachments (the user's zip) may instead arrive as blob:/data:
//! URLs or a showSaveFilePicker call, which never raise a native
//! download event in some engines; the injected script intercepts
//! those and hands the bytes to the host in base64 chunks, which
//! land here too. Either way: pick the target directory (user
//! setting, else system Downloads), sanitize + de-duplicate the
//! name, write, and report start/finish/failure with a reason.

use serde::Serialize;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadRecord {
    pub id: String,
    pub account_id: String,
    pub account_name: String,
    pub file_name: String,
    pub path: String,
    /// "started" | "finished" | "failed"
    pub status: String,
    /// Human-readable source/reason, e.g. "附件下载 · 1.2 MB" or the
    /// failure cause. Never contains a signed URL or file content.
    #[serde(default)]
    pub detail: String,
    pub updated_at: u128,
}

/// Characters Windows forbids in file names, plus path separators and
/// control characters. Replaced with '_' so a hostile or odd server
/// supplied name can never escape the download directory.
pub fn sanitize_file_name(raw: &str) -> String {
    let base = raw.rsplit(['/', '\\']).next().unwrap_or(raw);
    let mut out: String = base
        .chars()
        .map(|c| {
            if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
                || (c as u32) < 0x20
            {
                '_'
            } else {
                c
            }
        })
        .collect();
    // Windows also strips trailing dots/spaces; do it ourselves so the
    // recorded path matches the file actually written.
    while out.ends_with(['.', ' ']) {
        out.pop();
    }
    // Reserved device names (CON, PRN, AUX, NUL, COM1.., LPT1..).
    let stem = out.split('.').next().unwrap_or("").to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ((stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.len() == 4
            && stem.as_bytes()[3].is_ascii_digit());
    if reserved {
        out = format!("_{out}");
    }
    if out.is_empty() || out == "." || out == ".." {
        out = "download".into();
    }
    // Keep the name comfortably below MAX_PATH component limits while
    // preserving the extension.
    if out.chars().count() > 120 {
        let (stem, ext) = split_extension(&out);
        let keep = 120usize.saturating_sub(ext.chars().count());
        let stem: String = stem.chars().take(keep).collect();
        out = format!("{stem}{ext}");
    }
    out
}

fn split_extension(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        // A leading dot (".gitignore") is not an extension separator.
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    }
}

/// First free path for `file_name` inside `dir`: "a.zip", then
/// "a (1).zip", ... Never overwrites. A path is free when it does
/// not exist on disk AND is not in `reserved` (targets of downloads
/// already in flight whose file the engine has not created yet).
///
/// v0.12.2: this used to reserve by creating the empty target file.
/// Microsoft documents that an existing ResultFilePath is
/// overwritten, but an empty placeholder is indistinguishable from
/// a failed download to the user, and some engines treat an
/// existing destination as an error and save nothing. In-memory
/// reservation gives the same race protection with no placeholder.
pub fn unique_path(
    dir: &Path,
    file_name: &str,
    reserved: &std::collections::HashSet<PathBuf>,
) -> PathBuf {
    let free = |candidate: &PathBuf| !candidate.exists() && !reserved.contains(candidate);
    let candidate = dir.join(file_name);
    if free(&candidate) {
        return candidate;
    }
    let (stem, ext) = split_extension(file_name);
    for n in 1..10_000 {
        let candidate = dir.join(format!("{stem} ({n}){ext}"));
        if free(&candidate) {
            return candidate;
        }
    }
    dir.join(format!("{stem} ({}){ext}", crate::store::now_ms()))
}

/// File name for a download. Preference order: the name the engine
/// proposed (`destination`, carries Content-Disposition / the
/// download attribute), a `filename=`/`name=` query parameter on
/// signed attachment URLs, the last URL path segment, then a
/// generic name with an extension guessed from a data: MIME type.
/// Always sanitized; a generic proposed name ("download", a bare
/// UUID from a blob: URL) never beats a real name in the URL.
pub fn download_file_name(proposed: Option<&Path>, url: &str) -> String {
    let proposed_name = proposed
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .map(sanitize_file_name);
    if let Some(name) = &proposed_name {
        if !is_generic_name(name) {
            return name.clone();
        }
    }
    if let Some(name) = url_query_file_name(url) {
        return name;
    }
    let path = url.split(['?', '#']).next().unwrap_or("");
    // blob:https://host/<uuid> and data:<mime>;base64,... have no
    // usable path segment; skip straight to the generic fallback.
    if !path.starts_with("blob:") && !path.starts_with("data:") {
        let segment = path.rsplit('/').next().unwrap_or("");
        let decoded = percent_decode(segment);
        if !decoded.trim().is_empty() && !is_generic_name(&sanitize_file_name(&decoded)) {
            return sanitize_file_name(&decoded);
        }
    }
    if let Some(name) = proposed_name {
        return name;
    }
    match data_url_extension(url) {
        Some(ext) => format!("download.{ext}"),
        None => "download".into(),
    }
}

/// Names engines invent when the page gave none: "download", a bare
/// UUID (blob: object id), or a name with no stem.
fn is_generic_name(name: &str) -> bool {
    let (stem, _) = split_extension(name);
    if stem.eq_ignore_ascii_case("download") || stem.is_empty() {
        return true;
    }
    // UUID shape 8-4-4-4-12 hex.
    let parts: Vec<&str> = stem.split('-').collect();
    parts.len() == 5
        && [8, 4, 4, 4, 12].iter().zip(&parts).all(|(len, part)| {
            part.len() == *len && part.chars().all(|c| c.is_ascii_hexdigit())
        })
}

fn url_query_file_name(url: &str) -> Option<String> {
    let query = url.split('?').nth(1)?.split('#').next()?;
    for pair in query.split('&') {
        let (key, value) = pair.split_once('=')?;
        if matches!(key, "filename" | "fileName" | "name" | "download") {
            let decoded = percent_decode(&value.replace('+', " "));
            let name = sanitize_file_name(decoded.trim());
            if !is_generic_name(&name) {
                return Some(name);
            }
        }
    }
    None
}

fn data_url_extension(url: &str) -> Option<&'static str> {
    let mime = url.strip_prefix("data:")?.split([';', ',']).next()?;
    Some(match mime.trim().to_ascii_lowercase().as_str() {
        "application/zip" | "application/x-zip-compressed" => "zip",
        "application/pdf" => "pdf",
        "application/json" => "json",
        "text/plain" => "txt",
        "text/html" => "html",
        "text/csv" => "csv",
        "image/png" => "png",
        "image/jpeg" => "jpg",
        "image/gif" => "gif",
        "image/webp" => "webp",
        "audio/mpeg" => "mp3",
        "video/mp4" => "mp4",
        _ => return None,
    })
}

/// Decode standard base64 (with padding, whitespace tolerated).
/// Used for blob/data attachment chunks handed over by the injected
/// script; implemented locally to avoid a new dependency for one
/// small, well-specified codec.
pub fn base64_decode(input: &str) -> Result<Vec<u8>, String> {
    fn value(byte: u8) -> Option<u32> {
        Some(match byte {
            b'A'..=b'Z' => (byte - b'A') as u32,
            b'a'..=b'z' => (byte - b'a' + 26) as u32,
            b'0'..=b'9' => (byte - b'0' + 52) as u32,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        })
    }
    let bytes: Vec<u8> = input.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if bytes.is_empty() {
        return Ok(Vec::new());
    }
    if bytes.len() % 4 != 0 {
        return Err("base64 长度不正确".into());
    }
    let padding = bytes.iter().rev().take_while(|&&b| b == b'=').count();
    if padding > 2
        || bytes[..bytes.len() - padding].contains(&b'=')
    {
        return Err("base64 填充不正确".into());
    }
    let mut out = Vec::with_capacity(bytes.len() / 4 * 3);
    for (index, chunk) in bytes.chunks(4).enumerate() {
        let last = index == bytes.len() / 4 - 1;
        let mut acc: u32 = 0;
        for (i, &byte) in chunk.iter().enumerate() {
            if byte == b'=' {
                if !last || i < 2 {
                    return Err("base64 填充位置不正确".into());
                }
            } else {
                acc |= value(byte).ok_or("base64 含非法字符")? << (18 - 6 * i);
            }
        }
        out.push((acc >> 16) as u8);
        if !(last && padding >= 2) {
            out.push((acc >> 8) as u8);
        }
        if !(last && padding >= 1) {
            out.push(acc as u8);
        }
    }
    Ok(out)
}

/// Human-readable byte size for download records.
pub fn format_size(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(b) = u8::from_str_radix(hex, 16) {
                    out.push(b);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Default download folder: `Downloads` at the root of the drive
/// the program itself lives on (user choice, v0.12.2 — the system
/// Downloads folder silently landed on C: where space is tight and
/// files went unfound). Pure string logic so Windows paths are
/// testable on any platform; UNC and non-Windows paths return None.
pub fn exe_drive_downloads(exe_path: &str) -> Option<PathBuf> {
    let bytes = exe_path.as_bytes();
    if bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/')
    {
        let drive = (bytes[0] as char).to_ascii_uppercase();
        return Some(PathBuf::from(format!("{drive}:\\Downloads")));
    }
    None
}

fn ensure_writable_dir(dir: &PathBuf) -> Result<(), String> {
    std::fs::create_dir_all(dir)
        .map_err(|e| format!("下载目录不可用（{}）：{e}", dir.display()))?;
    if !dir.is_dir() {
        return Err(format!("下载目录不是文件夹（{}）", dir.display()));
    }
    // Probe writability now so a read-only/full directory fails
    // with a clear record instead of a silently cancelled download.
    let probe = dir.join(format!(".mm-write-probe-{}", uuid::Uuid::new_v4()));
    match std::fs::OpenOptions::new().write(true).create_new(true).open(&probe) {
        Ok(_) => {
            let _ = std::fs::remove_file(&probe);
            Ok(())
        }
        Err(e) => Err(format!("下载目录不可写（{}）：{e}", dir.display())),
    }
}

/// Resolve where downloads go. Priority: the user's setting when
/// set (created if missing; failure is a visible error, never a
/// silent redirect), otherwise `<exe drive>:\\Downloads`
/// (auto-created), falling back to the system Downloads folder
/// with an explanatory note when the drive folder cannot be used.
/// Returns (dir, fallback_note).
pub fn resolve_download_dir(
    configured: &str,
    system_downloads: Option<PathBuf>,
    exe_path: Option<&str>,
) -> Result<(PathBuf, Option<String>), String> {
    if !configured.trim().is_empty() {
        let dir = PathBuf::from(configured.trim());
        ensure_writable_dir(&dir)?;
        return Ok((dir, None));
    }
    if let Some(dir) = exe_path.and_then(exe_drive_downloads) {
        match ensure_writable_dir(&dir) {
            Ok(()) => return Ok((dir, None)),
            Err(e) => {
                if let Some(system) = system_downloads {
                    ensure_writable_dir(&system)?;
                    return Ok((
                        system,
                        Some(format!("程序所在盘 Downloads 不可用（{e}），已回退系统下载文件夹")),
                    ));
                }
                return Err(e);
            }
        }
    }
    let dir = system_downloads
        .ok_or_else(|| "找不到可用的下载文件夹，请在设置里指定下载目录".to_string())?;
    ensure_writable_dir(&dir)?;
    Ok((dir, Some("未能判定程序所在盘，已使用系统下载文件夹".into())))
}

/// What the settings page shows as the current download folder,
/// without creating anything.
pub fn download_dir_display(
    configured: &str,
    system_downloads: Option<PathBuf>,
    exe_path: Option<&str>,
) -> String {
    if !configured.trim().is_empty() {
        return configured.trim().to_string();
    }
    if let Some(dir) = exe_path.and_then(exe_drive_downloads) {
        return dir.to_string_lossy().to_string();
    }
    system_downloads
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir()
            .join(format!("mm-dl-{tag}-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn sanitize_strips_path_and_illegal_chars() {
        assert_eq!(sanitize_file_name("../../etc/passwd"), "passwd");
        assert_eq!(sanitize_file_name(r"C:\evil\a<b>:c?.zip"), "a_b__c_.zip");
        assert_eq!(sanitize_file_name("报告 .pdf "), "报告 .pdf");
        assert_eq!(sanitize_file_name(""), "download");
        assert_eq!(sanitize_file_name("..."), "download");
        assert_eq!(sanitize_file_name("CON.txt"), "_CON.txt");
        assert_eq!(sanitize_file_name("com1"), "_com1");
        assert_eq!(sanitize_file_name("console.txt"), "console.txt");
    }

    #[test]
    fn sanitize_caps_long_names_keeping_extension() {
        let long = format!("{}.zip", "a".repeat(300));
        let out = sanitize_file_name(&long);
        assert!(out.chars().count() <= 180);
        assert!(out.ends_with(".zip"));
    }

    #[test]
    fn unique_path_never_overwrites_and_creates_no_placeholder() {
        let dir = temp_dir("unique");
        let none = std::collections::HashSet::new();
        assert_eq!(unique_path(&dir, "a.zip", &none), dir.join("a.zip"));
        // v0.12.2: choosing a target must not create an empty file
        // (indistinguishable from a failed download; some engines
        // refuse an existing destination).
        assert!(!dir.join("a.zip").exists(), "不得预留空文件");
        std::fs::write(dir.join("a.zip"), b"x").unwrap();
        assert_eq!(unique_path(&dir, "a.zip", &none), dir.join("a (1).zip"));
        assert!(!dir.join("a (1).zip").exists());
        std::fs::write(dir.join("a (1).zip"), b"x").unwrap();
        assert_eq!(unique_path(&dir, "a.zip", &none), dir.join("a (2).zip"));
        // In-flight reservation (file not created yet) also counts.
        let reserved: std::collections::HashSet<PathBuf> =
            [dir.join("b.zip"), dir.join("b (1).zip")].into_iter().collect();
        assert_eq!(unique_path(&dir, "b.zip", &reserved), dir.join("b (2).zip"));
        // No extension and dotfiles behave too.
        std::fs::write(dir.join("README"), b"x").unwrap();
        assert_eq!(unique_path(&dir, "README", &none), dir.join("README (1)"));
        std::fs::write(dir.join(".gitignore"), b"x").unwrap();
        assert_eq!(unique_path(&dir, ".gitignore", &none), dir.join(".gitignore (1)"));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn file_name_prefers_proposed_then_url() {
        let proposed = Path::new("/tmp/附件 报告.pdf");
        assert_eq!(download_file_name(Some(proposed), "https://x/other.bin"), "附件 报告.pdf");
        assert_eq!(
            download_file_name(None, "https://x/files/%E6%8A%A5%E5%91%8A.zip?sig=abc"),
            "报告.zip"
        );
        assert_eq!(download_file_name(None, "https://x/"), "download");
        assert_eq!(download_file_name(None, ""), "download");
    }

    #[test]
    fn file_name_signed_and_blob_attachments() {
        // Signed attachment URL: real name in the query wins over a
        // generic engine proposal.
        let generic = Path::new("/tmp/download");
        assert_eq!(
            download_file_name(
                Some(generic),
                "https://cdn.example.com/f/9f2?filename=multiple-muse-v0.12.0.zip&sig=secret"
            ),
            "multiple-muse-v0.12.0.zip"
        );
        // blob: object id is not a file name; the download
        // attribute (proposed) is.
        let named = Path::new("/tmp/聊天附件.zip");
        assert_eq!(
            download_file_name(Some(named), "blob:https://muse.ai/550e8400-e29b-41d4-a716-446655440000"),
            "聊天附件.zip"
        );
        assert_eq!(
            download_file_name(None, "blob:https://muse.ai/550e8400-e29b-41d4-a716-446655440000"),
            "download"
        );
        let uuid_named = Path::new("/tmp/550e8400-e29b-41d4-a716-446655440000");
        assert_eq!(
            download_file_name(Some(uuid_named), "https://x/files/报告.zip"),
            "报告.zip"
        );
        // data: URLs get an extension from the MIME type.
        assert_eq!(download_file_name(None, "data:application/zip;base64,UEs="), "download.zip");
        assert_eq!(download_file_name(None, "data:image/png;base64,iVBOR"), "download.png");
        assert_eq!(download_file_name(None, "data:application/octet-stream;base64,AA=="), "download");
    }

    #[test]
    fn base64_decode_round_trips_and_rejects_garbage() {
        assert_eq!(base64_decode("").unwrap(), Vec::<u8>::new());
        assert_eq!(base64_decode("UEsDBA==").unwrap(), b"PK\x03\x04");
        assert_eq!(base64_decode("aGVsbG8=").unwrap(), b"hello");
        assert_eq!(base64_decode("aGVs\n bG8=").unwrap(), b"hello");
        assert_eq!(base64_decode("/w==").unwrap(), vec![255]);
        assert!(base64_decode("abc").is_err(), "长度非 4 倍数");
        assert!(base64_decode("ab=c").is_err(), "填充位置");
        assert!(base64_decode("a!===").is_err(), "非法字符");
        assert!(base64_decode("====").is_err(), "填充过多");
    }

    #[test]
    fn format_size_is_human_readable() {
        assert_eq!(format_size(0), "0 B");
        assert_eq!(format_size(512), "512 B");
        assert_eq!(format_size(1536), "1.5 KB");
        assert_eq!(format_size(5 * 1024 * 1024), "5.0 MB");
    }

    #[test]
    fn exe_drive_downloads_extracts_drive() {
        assert_eq!(
            exe_drive_downloads(r"E:\cargo-target\debug\multiple-muse.exe"),
            Some(PathBuf::from(r"E:\Downloads"))
        );
        assert_eq!(
            exe_drive_downloads("c:/Users/x/AppData/multiple-muse.exe"),
            Some(PathBuf::from(r"C:\Downloads"))
        );
        assert_eq!(exe_drive_downloads(r"\\server\share\app.exe"), None);
        assert_eq!(exe_drive_downloads("/home/user/multiple-muse"), None);
        assert_eq!(exe_drive_downloads(""), None);
    }

    #[test]
    fn resolve_dir_setting_wins_then_exe_drive_then_system() {
        let base = temp_dir("resolve");
        let custom = base.join("custom/nested");
        let (got, note) =
            resolve_download_dir(custom.to_str().unwrap(), None, Some(r"E:\app.exe")).unwrap();
        assert_eq!(got, custom);
        assert!(note.is_none());
        assert!(got.is_dir());
        // No setting + no exe drive: system folder, with a note.
        let system = base.join("Downloads");
        let (got, note) = resolve_download_dir("  ", Some(system.clone()), None).unwrap();
        assert_eq!(got, system);
        assert!(note.is_some());
        assert!(resolve_download_dir("", None, None).is_err());
        // A file where the configured directory should be is a
        // clear error, not a silently dropped download.
        let file = base.join("not-a-dir");
        std::fs::write(&file, b"x").unwrap();
        assert!(resolve_download_dir(file.to_str().unwrap(), None, None).is_err());
        // Display: setting wins; otherwise exe-drive default shown.
        assert_eq!(
            download_dir_display("", None, Some(r"E:\cargo-target\debug\multiple-muse.exe")),
            r"E:\Downloads"
        );
        assert_eq!(download_dir_display(" D:\\dl ", None, Some(r"E:\app.exe")), r"D:\dl");
        std::fs::remove_dir_all(&base).ok();
    }
}
