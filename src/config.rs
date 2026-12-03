//! User configuration file loading and the narrow language write-back.
//!
//! rustnet reads an optional TOML file for settings that do not fit the
//! command line, including the color theme, optional popup shadow, and
//! initial connection view:
//!
//! ```toml
//! # ~/.config/rustnet/config.toml
//! [theme]
//! name = "tokyo-night"
//!
//! [theme.overrides]
//! accent = "#ff9e64"
//! border = "darkgray"
//!
//! [view]
//! group_by_process = true
//! mirrored_traffic_graph = true
//! rate_unit = "bits"
//! lang = "zh"
//! ```
//!
//! Loading never fails: a missing file yields the defaults silently, and an
//! unreadable or invalid file yields the defaults after a single stderr
//! warning (emitted before the terminal enters raw mode). Overrides that
//! leave text unreadable on its background are reported the same way by the
//! contrast guard in `ui::theme`, which warns but never changes a color.
//!
//! The file is otherwise read-only. The single exception is the interface
//! language: [`persist_lang`] rewrites just the `lang` key under `[view]`
//! when the user switches language in the TUI. It preserves every other byte
//! of the file (comments, key order, unknown keys), replaces the file
//! atomically, refuses to write as root or through a symlink, and never
//! touches a config whose structure it cannot read with certainty.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::Deserialize;

/// Raw on-disk schema. Unknown keys are ignored for
/// forward compatibility.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct RawConfig {
    theme: RawTheme,
    ui: RawUi,
    view: RawView,
}

#[derive(Debug, Deserialize)]
#[serde(default)]
struct RawView {
    group_by_process: bool,
    mirrored_traffic_graph: bool,
    rate_unit: Option<String>,
    lang: Option<String>,
}

impl Default for RawView {
    fn default() -> Self {
        Self {
            group_by_process: false,
            mirrored_traffic_graph: true,
            rate_unit: None,
            lang: None,
        }
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct RawTheme {
    name: Option<String>,
    /// BTreeMap so warnings about bad overrides come out in a stable order.
    overrides: BTreeMap<String, String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct RawUi {
    popup_shadow: bool,
}

/// Parsed user configuration. Override values are validated later by
/// `ThemeSpec::set_token`, not here.
#[derive(Debug, PartialEq)]
pub struct UserConfig {
    pub theme: Option<String>,
    pub popup_shadow: bool,
    pub overrides: Vec<(String, String)>,
    pub group_by_process: bool,
    pub mirrored_traffic_graph: bool,
    pub rate_unit: Option<String>,
    pub lang: Option<String>,
}

impl Default for UserConfig {
    fn default() -> Self {
        Self {
            theme: None,
            popup_shadow: false,
            overrides: Vec::new(),
            group_by_process: false,
            mirrored_traffic_graph: true,
            rate_unit: None,
            lang: None,
        }
    }
}

/// Load the user configuration. Never panics, never fails: missing file is
/// a silent default; an unreadable file or parse error prints one stderr
/// warning naming the path and falls back to the default.
pub fn load() -> UserConfig {
    let Some(path) = config_path() else {
        return UserConfig::default();
    };
    let contents = match read_config(&path) {
        Ok(contents) => contents,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return UserConfig::default(),
        Err(e) => {
            eprintln!("rustnet: cannot read {}: {e}", path.display());
            return UserConfig::default();
        }
    };
    match parse(&contents) {
        Ok(config) => config,
        Err(e) => {
            eprintln!("rustnet: invalid config {}: {e}", path.display());
            UserConfig::default()
        }
    }
}

/// Read the config file. Under sudo the read happens with root privileges
/// (before the privilege drop) at a path inside the invoking user's home,
/// so a config not owned by that user is refused: following a planted
/// symlink there would otherwise turn rustnet into a root file oracle.
/// The owner comes from fstat on the opened file, leaving no window
/// between check and read.
fn read_config(path: &Path) -> std::io::Result<String> {
    #[cfg(not(windows))]
    {
        use std::io::Read as _;
        use std::os::unix::fs::MetadataExt as _;
        let mut file = std::fs::File::open(path)?;
        if let Some(uid) = sudo_uid() {
            let owner = file.metadata()?.uid();
            if owner != uid {
                return Err(std::io::Error::other(format!(
                    "owned by uid {owner}, not the invoking user (uid {uid})"
                )));
            }
        }
        let mut contents = String::new();
        file.read_to_string(&mut contents)?;
        Ok(contents)
    }
    #[cfg(windows)]
    {
        std::fs::read_to_string(path)
    }
}

/// Pure parsing core, unit-testable without the filesystem.
fn parse(contents: &str) -> Result<UserConfig, String> {
    // Not `e.to_string()`: the toml Display echoes the offending source
    // line, and the file may have been read with root privileges, so its
    // contents must never be reflected back to the caller's terminal.
    let raw: RawConfig = toml::from_str(contents).map_err(|e| match e.span() {
        Some(span) => {
            let clamped = span.start.min(contents.len());
            let line = contents[..clamped].bytes().filter(|&b| b == b'\n').count() + 1;
            format!("{} (line {line})", e.message())
        }
        None => e.message().to_string(),
    })?;
    Ok(UserConfig {
        theme: raw.theme.name,
        popup_shadow: raw.ui.popup_shadow,
        overrides: raw.theme.overrides.into_iter().collect(),
        group_by_process: raw.view.group_by_process,
        mirrored_traffic_graph: raw.view.mirrored_traffic_graph,
        rate_unit: raw.view.rate_unit,
        lang: raw.view.lang,
    })
}

/// Platform config file location, from environment variables only:
/// `%APPDATA%\rustnet\config.toml` on Windows, otherwise
/// `$XDG_CONFIG_HOME/rustnet/config.toml` (when set and non-empty) or
/// `$HOME/.config/rustnet/config.toml`. `None` when the relevant
/// environment variables are unset.
/// Home directory of the user who invoked `sudo`, when running under it.
/// `None` when not under sudo, when the invoking user is root anyway (their
/// own HOME is then correct), or when the passwd lookup yields nothing.
#[cfg(not(windows))]
fn invoking_user_home() -> Option<PathBuf> {
    sudo_uid()?;
    let user = std::env::var("SUDO_USER").ok().filter(|u| !u.is_empty())?;
    // Read the home field straight out of the passwd database rather than
    // assuming /home/<user>: it is wrong for root, for macOS (/Users), and
    // for anyone with a relocated home.
    let passwd = std::fs::read_to_string("/etc/passwd").ok()?;
    passwd_home(&passwd, &user)
}

/// Whether the process still runs with root privileges. RustNet drops them
/// after initialization, so this is only true under `--no-uid-drop`,
/// `--no-sandbox`, or on platforms without a privilege drop.
#[cfg(unix)]
fn running_as_root() -> bool {
    unsafe { libc::geteuid() == 0 }
}

#[cfg(not(unix))]
fn running_as_root() -> bool {
    false
}

/// Save the interface language to the user config file so a runtime
/// language switch survives a restart.
///
/// The write is deliberately narrow: only `lang` under `[view]` is touched,
/// and every other byte of the file (comments, key order, unknown keys) is
/// preserved verbatim. The file is replaced atomically through a temporary
/// file in the same directory, so a crash mid-write cannot truncate it.
///
/// Failures are returned to the caller, which treats them as non-fatal: the
/// language still switches for the current session.
pub(crate) fn persist_lang(lang: &str) -> std::io::Result<()> {
    let Some(path) = config_path() else {
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "no config directory is available",
        ));
    };
    // Writing the invoking user's config as root would leave a root-owned
    // file behind, which `read_config` then refuses to read on the next
    // start. Skip instead of breaking the user's configuration.
    if running_as_root() {
        return Err(std::io::Error::other(
            "refusing to write the config file as root",
        ));
    }
    // A symlinked config is a deliberate user setup; replacing it with a
    // regular file would silently break that setup.
    if let Ok(metadata) = std::fs::symlink_metadata(&path)
        && metadata.file_type().is_symlink()
    {
        return Err(std::io::Error::other(
            "the config file is a symlink; write it manually to change the language",
        ));
    }
    let contents = match std::fs::read_to_string(&path) {
        Ok(contents) => contents,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e),
    };
    let patched = patch_view_lang(&contents, lang).map_err(|reason| {
        std::io::Error::other(format!("cannot update {}: {reason}", path.display()))
    })?;
    write_config_atomically(&path, &patched)
        .map_err(|e| std::io::Error::other(format!("{}: {e}", path.display())))
}

/// Set `lang` under the `[view]` table while preserving the rest of the
/// file byte for byte.
///
/// Pure function: no filesystem access, so the parsing rules are covered by
/// unit tests. The file is scanned as TOML rather than as plain text, so a
/// table header inside a multi-line string is never mistaken for a table and
/// a `lang` key inside such a string is never rewritten. When the structure
/// cannot be determined with certainty, the patch is refused instead of
/// risking a duplicate table that would break the whole config file.
fn patch_view_lang(contents: &str, lang: &str) -> Result<String, String> {
    // A config that does not parse is left alone: rewriting it would only
    // add a second problem to the file the user already has to fix.
    if !contents.trim().is_empty() {
        toml::from_str::<toml::Value>(contents)
            .map_err(|_| "the config file is not valid TOML; fix it by hand".to_string())?;
    }
    let (bom, body) = split_bom(contents);
    let lines: Vec<&str> = body.split_inclusive('\n').collect();
    let eol = detect_eol(body);
    let scans = scan_toml(body);

    let mut view_header: Option<usize> = None;
    // Last non-empty line of the `[view]` table: the new key joins the other
    // view keys instead of jumping to the top of the table.
    let mut view_last_content: Option<usize> = None;
    // The root table can also define `view` through dotted keys
    // (`view.lang = "en"`), which is a different table than `[view]`.
    let mut root_view_dotted = false;
    let mut root_last_content: Option<usize> = None;
    let mut inline_view_table = false;
    let mut lang_line: Option<(usize, usize)> = None;

    let mut current_table: Option<String> = None;
    for (index, scan) in scans.iter().enumerate() {
        match scan {
            TomlLine::TableHeader(name) => {
                if name == "view" && view_header.is_none() {
                    view_header = Some(index);
                }
                current_table = Some(name.clone());
            }
            TomlLine::KeyValue {
                path,
                value_start,
                opens_multiline,
            } => {
                if current_table.as_deref() == Some("view") {
                    if path.len() == 1 && path[0] == "lang" {
                        lang_line = Some((index, *value_start));
                    }
                    if !opens_multiline {
                        view_last_content = Some(index);
                    }
                } else if current_table.is_none() {
                    if path.first().map(String::as_str) == Some("view") {
                        root_view_dotted = true;
                        if path.len() == 2 && path[1] == "lang" {
                            lang_line = Some((index, *value_start));
                        }
                        if path.len() == 1 {
                            inline_view_table = true;
                        }
                    }
                    if !opens_multiline {
                        root_last_content = Some(index);
                    }
                }
            }
            TomlLine::Content => {
                if current_table.as_deref() == Some("view") {
                    view_last_content = Some(index);
                } else if current_table.is_none() {
                    root_last_content = Some(index);
                }
            }
            TomlLine::Empty | TomlLine::MultilineString => {}
        }
    }

    if inline_view_table {
        return Err(
            "the config defines `view` as an inline table; set `lang` in it by hand".to_string(),
        );
    }

    let literal = toml_string_literal(lang);
    let mut patched = String::with_capacity(body.len() + literal.len() + eol.len());
    match lang_line {
        Some((index, value_start)) => {
            for (position, line) in lines.iter().enumerate() {
                if position != index {
                    patched.push_str(line);
                    continue;
                }
                // Keep the key, the spacing, the trailing comment, and the
                // line ending; only the value is replaced.
                let text = line.trim_end_matches(['\n', '\r']);
                let ending = &line[text.len()..];
                let comment_start = trailing_comment_start(text);
                let value_region_end = comment_start.unwrap_or(text.len());
                let after_eq = &text[value_start..];
                let spacing_len = after_eq.len() - after_eq.trim_start().len();
                let value_start = value_start + spacing_len;
                let region = &text[value_start..value_region_end];
                let value = region.trim_end();
                if value.starts_with("\"\"\"") || value.starts_with("'''") {
                    return Err(
                        "the `lang` value is a multi-line string; set it by hand".to_string()
                    );
                }
                patched.push_str(&text[..value_start]);
                patched.push_str(&literal);
                patched.push_str(&text[value_start + value.len()..]);
                patched.push_str(ending);
            }
        }
        None => {
            // No `lang` key yet: add one next to the other view keys.
            let (anchor, key) = match (view_header, root_view_dotted, root_last_content) {
                (Some(header), _, _) => (Some(view_last_content.unwrap_or(header)), "lang"),
                (None, true, Some(last)) => (Some(last), "view.lang"),
                _ => {
                    // No view table at all: append one.
                    patched.push_str(body);
                    if !body.is_empty() && !body.ends_with('\n') {
                        patched.push_str(eol);
                    }
                    if !body.is_empty() {
                        patched.push_str(eol);
                    }
                    patched.push_str("[view]");
                    patched.push_str(eol);
                    patched.push_str(&format!("lang = {literal}"));
                    patched.push_str(eol);
                    patched.insert_str(0, bom);
                    verify_patched_config(&patched, lang)?;
                    return Ok(patched);
                }
            };
            let assignment = format!("{key} = {literal}");
            for (position, line) in lines.iter().enumerate() {
                patched.push_str(line);
                if Some(position) == anchor {
                    if !line.ends_with('\n') {
                        patched.push_str(eol);
                    }
                    patched.push_str(&assignment);
                    patched.push_str(eol);
                }
            }
        }
    }
    patched.insert_str(0, bom);
    verify_patched_config(&patched, lang)?;
    Ok(patched)
}

/// Reject a patch that would not produce a valid config file.
///
/// The file is scanned as text, so an exotic construct (an array of tables
/// named `view`, a table name written with escapes, a key written with
/// escapes) can slip past the scan. Parsing the result and checking that the
/// language really landed turns such a case into a refusal instead of a
/// config file that no longer parses.
///
/// The parse error is not reported: it quotes the offending source line, and
/// the config may hold values the user does not want echoed to the terminal.
fn verify_patched_config(patched: &str, lang: &str) -> Result<(), String> {
    let value: toml::Value = toml::from_str(patched)
        .map_err(|_| "the updated config would not be valid TOML".to_string())?;
    let stored = value
        .get("view")
        .and_then(|view| view.get("lang"))
        .and_then(|value| value.as_str());
    if stored != Some(lang) {
        return Err("the updated config would not set the language; refusing to write".to_string());
    }
    Ok(())
}

/// A UTF-8 byte order mark, which TOML parsers accept but plain text
/// matching does not.
fn split_bom(contents: &str) -> (&str, &str) {
    match contents.strip_prefix('\u{feff}') {
        Some(rest) => ("\u{feff}", rest),
        None => ("", contents),
    }
}

/// The structure of one TOML line.
#[derive(Debug, PartialEq)]
enum TomlLine {
    /// Blank line or comment.
    Empty,
    /// A table header such as `[view]`.
    TableHeader(String),
    /// A key assignment; `path` is the dotted key path and `value_start` the
    /// byte offset just after the `=`.
    KeyValue {
        path: Vec<String>,
        value_start: usize,
        /// The value opens a multi-line string that continues on the next
        /// lines, so no key may be inserted after this line.
        opens_multiline: bool,
    },
    /// Anything else on a table level, such as a comment.
    Content,
    /// The contents of a multi-line string.
    MultilineString,
}

/// Scan the file as TOML. Multi-line strings are tracked so their contents
/// are never read as a table header or a key assignment.
fn scan_toml(body: &str) -> Vec<TomlLine> {
    let mut result = Vec::new();
    let mut open_delimiter: Option<&'static str> = None;
    for line in body.split_inclusive('\n') {
        let text = line.trim_end_matches(['\n', '\r']);
        if let Some(delimiter) = open_delimiter {
            if closes_multiline(text, delimiter) {
                open_delimiter = None;
            }
            result.push(TomlLine::MultilineString);
            continue;
        }
        match scan_line(text) {
            LineScan::Empty => result.push(TomlLine::Empty),
            LineScan::TableHeader(name) => result.push(TomlLine::TableHeader(name)),
            LineScan::KeyValue { path, value_start } => {
                let opens_multiline = open_multiline_delimiter(&text[value_start..]).is_some();
                if let Some(delimiter) = open_multiline_delimiter(&text[value_start..]) {
                    open_delimiter = Some(delimiter);
                }
                result.push(TomlLine::KeyValue {
                    path,
                    value_start,
                    opens_multiline,
                });
            }
            LineScan::Other => result.push(TomlLine::Content),
        }
    }
    result
}

/// The structure of a single TOML line.
enum LineScan {
    Empty,
    TableHeader(String),
    KeyValue {
        path: Vec<String>,
        value_start: usize,
    },
    Other,
}

/// Classify one line of TOML.
fn scan_line(text: &str) -> LineScan {
    let trimmed = text.trim_start();
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return LineScan::Empty;
    }
    if trimmed.starts_with('[') {
        return match parse_table_name(trimmed) {
            Some(name) => LineScan::TableHeader(name),
            None => LineScan::Other,
        };
    }
    match find_assignment(text) {
        Some((value_start, key_text)) => match parse_key_path(key_text) {
            Some(path) => LineScan::KeyValue { path, value_start },
            None => LineScan::Other,
        },
        None => LineScan::Other,
    }
}

/// Parse the name of a table header such as `[view]` or `["view"]`.
fn parse_table_name(text: &str) -> Option<String> {
    let rest = text.strip_prefix('[')?;
    // An array of tables (`[[name]]`) is not a plain table.
    if rest.starts_with('[') {
        return None;
    }
    let rest = rest.trim_start();
    if let Some(rest) = rest.strip_prefix('"') {
        let (name, _) = parse_basic_string(rest)?;
        return Some(name);
    }
    if let Some(rest) = rest.strip_prefix('\'') {
        let (name, _) = parse_literal_string(rest)?;
        return Some(name);
    }
    let end = rest.find(']')?;
    let name = rest[..end].trim();
    if name.is_empty() {
        return None;
    }
    Some(name.to_string())
}

/// Find the `=` that separates a key from its value, ignoring `=` characters
/// inside string literals. Returns the offset just after the `=` and the key
/// text in front of it.
fn find_assignment(text: &str) -> Option<(usize, &str)> {
    let bytes = text.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'"' => {
                let (_, consumed) = parse_basic_string(&text[index + 1..])?;
                index += consumed + 1;
            }
            b'\'' => {
                let (_, consumed) = parse_literal_string(&text[index + 1..])?;
                index += consumed + 1;
            }
            b'=' => return Some((index + 1, &text[..index])),
            _ => index += 1,
        }
    }
    None
}

/// Split a dotted key path into its segments, honoring quoted segments.
fn parse_key_path(text: &str) -> Option<Vec<String>> {
    let mut path = Vec::new();
    let mut rest = text.trim();
    loop {
        let (segment, remainder) = split_key_segment(rest)?;
        path.push(segment);
        let remainder = remainder.trim_start();
        match remainder.strip_prefix('.') {
            Some(next) => rest = next.trim_start(),
            None => {
                if remainder.is_empty() {
                    return Some(path);
                }
                return None;
            }
        }
    }
}

/// Split the first key segment from the rest of a dotted key path.
fn split_key_segment(text: &str) -> Option<(String, &str)> {
    if let Some(rest) = text.strip_prefix('"') {
        let (name, consumed) = parse_basic_string(rest)?;
        return Some((name, &rest[consumed..]));
    }
    if let Some(rest) = text.strip_prefix('\'') {
        let (name, consumed) = parse_literal_string(rest)?;
        return Some((name, &rest[consumed..]));
    }
    let end = text.find('.').unwrap_or(text.len());
    let segment = text[..end].trim();
    if segment.is_empty() {
        return None;
    }
    Some((segment.to_string(), &text[end..]))
}

/// Parse a basic string body (the text after the opening quote). Returns the
/// unescaped value and the number of bytes consumed, including the closing
/// quote.
fn parse_basic_string(text: &str) -> Option<(String, usize)> {
    let bytes = text.as_bytes();
    let mut value = String::new();
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'"' => return Some((value, index + 1)),
            b'\\' => {
                let escaped = *bytes.get(index + 1)?;
                let replacement = match escaped {
                    b'n' => '\n',
                    b't' => '\t',
                    b'r' => '\r',
                    b'"' => '"',
                    b'\\' => '\\',
                    other => other as char,
                };
                value.push(replacement);
                index += 2;
            }
            other => {
                value.push(other as char);
                index += 1;
            }
        }
    }
    None
}

/// Parse a literal string body (the text after the opening quote). Returns the
/// value and the number of bytes consumed, including the closing quote.
fn parse_literal_string(text: &str) -> Option<(String, usize)> {
    let end = text.find('\'')?;
    Some((text[..end].to_string(), end + 1))
}

/// The delimiter of a multi-line string that this line opens, when the string
/// does not close on the same line.
fn open_multiline_delimiter(value: &str) -> Option<&'static str> {
    let value = value.trim_start();
    if let Some(rest) = value.strip_prefix("\"\"\"") {
        if closes_basic_multiline(rest) {
            return None;
        }
        return Some("\"\"\"");
    }
    if let Some(rest) = value.strip_prefix("'''") {
        if rest.contains("'''") {
            return None;
        }
        return Some("'''");
    }
    None
}

/// Whether a line closes the given multi-line string.
fn closes_multiline(line: &str, delimiter: &str) -> bool {
    if delimiter == "'''" {
        line.contains("'''")
    } else {
        closes_basic_multiline(line)
    }
}

/// Whether the text contains an unescaped `"""` sequence.
fn closes_basic_multiline(text: &str) -> bool {
    let bytes = text.as_bytes();
    let mut index = 0;
    while index + 3 <= bytes.len() {
        if bytes[index..index + 3] == *b"\"\"\"" {
            let backslashes = bytes[..index]
                .iter()
                .rev()
                .take_while(|byte| **byte == b'\\')
                .count();
            if backslashes % 2 == 0 {
                return true;
            }
        }
        index += 1;
    }
    false
}

/// The byte offset of the trailing comment of a line, ignoring `#` inside
/// string literals.
fn trailing_comment_start(body: &str) -> Option<usize> {
    let bytes = body.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'"' => {
                let (_, consumed) = parse_basic_string(&body[index + 1..])?;
                index += consumed + 1;
            }
            b'\'' => {
                let (_, consumed) = parse_literal_string(&body[index + 1..])?;
                index += consumed + 1;
            }
            b'#' => return Some(index),
            _ => index += 1,
        }
    }
    None
}

/// Render a value as a TOML basic string.
fn toml_string_literal(value: &str) -> String {
    let mut literal = String::with_capacity(value.len() + 2);
    literal.push('"');
    for character in value.chars() {
        match character {
            '"' => literal.push_str("\\\""),
            '\\' => literal.push_str("\\\\"),
            '\n' => literal.push_str("\\n"),
            '\r' => literal.push_str("\\r"),
            '\t' => literal.push_str("\\t"),
            other => literal.push(other),
        }
    }
    literal.push('"');
    literal
}

/// The line ending used by the file, defaulting to `\n`.
fn detect_eol(contents: &str) -> &'static str {
    if contents.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    }
}

/// Replace the config file atomically: write a temporary file next to the
/// target, flush it, then rename it over the original.
fn write_config_atomically(path: &Path, contents: &str) -> std::io::Result<()> {
    use std::io::Write as _;

    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent)?;

    // Keep the original permissions; a new file stays owner-only because the
    // config can carry theme overrides the user does not want world-readable.
    #[cfg(unix)]
    let mode = {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::metadata(path)
            .ok()
            .map(|metadata| metadata.permissions().mode())
            .unwrap_or(0o600)
    };

    let file_name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "config.toml".to_string());
    // The temporary name carries the process id and a timestamp so a leftover
    // file from a killed process cannot block the next write.
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or(0);
    let temp_path = parent.join(format!(".{file_name}.{}.{stamp}.tmp", std::process::id()));

    let result = (|| -> std::io::Result<()> {
        // `create_new` refuses an existing path, so a planted symlink or file
        // at the temporary name is never followed or overwritten.
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            // Restrict the file at creation, so the temporary copy is never
            // readable by other users.
            options.mode(mode);
        }
        let mut file = options.open(&temp_path)?;
        file.write_all(contents.as_bytes())?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&temp_path, path)?;
        // Flush the directory entry so the rename survives a crash.
        #[cfg(unix)]
        {
            if let Ok(dir) = std::fs::File::open(parent) {
                let _ = dir.sync_all();
            }
        }
        Ok(())
    })();

    if result.is_err() {
        let _ = std::fs::remove_file(&temp_path);
    }
    result
}

/// The uid that invoked `sudo`, when running under it. `None` when not
/// under sudo or when the invoker was root anyway.
#[cfg(not(windows))]
fn sudo_uid() -> Option<u32> {
    let uid: u32 = std::env::var("SUDO_UID").ok()?.parse().ok()?;
    (uid != 0).then_some(uid)
}

/// Home directory field for `user` in the contents of a passwd file.
#[cfg(not(windows))]
fn passwd_home(passwd: &str, user: &str) -> Option<PathBuf> {
    passwd.lines().find_map(|line| {
        let mut fields = line.split(':');
        if fields.next()? != user {
            return None;
        }
        // name:passwd:uid:gid:gecos:home:shell, so home is four past passwd.
        let home = fields.nth(4)?;
        (!home.is_empty()).then(|| PathBuf::from(home))
    })
}

fn config_path() -> Option<PathBuf> {
    config_dir().map(|dir| dir.join("config.toml"))
}

/// Directory that holds the user config file. `None` when the relevant
/// environment variables are unset.
pub fn config_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        std::env::var_os("APPDATA")
            .filter(|v| !v.is_empty())
            .map(|appdata| PathBuf::from(appdata).join("rustnet"))
    }
    #[cfg(not(windows))]
    {
        // Under `sudo rustnet`, which the docs recommend, sudo's env_reset
        // clears XDG_CONFIG_HOME and many distros point HOME at /root, so
        // both would resolve to root's config rather than the config of the
        // person who ran the command. rustnet already drops back to
        // SUDO_UID/SUDO_GID after initialization, so it knows who that is:
        // resolve their home the same way and read their config.
        if let Some(home) = invoking_user_home() {
            return Some(home.join(".config").join("rustnet"));
        }
        if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
            return Some(PathBuf::from(xdg).join("rustnet"));
        }
        std::env::var_os("HOME")
            .filter(|v| !v.is_empty())
            .map(|home| PathBuf::from(home).join(".config").join("rustnet"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(not(windows))]
    fn passwd_home_reads_the_home_field_not_a_guessed_path() {
        let passwd = "root:x:0:0:root:/root:/bin/bash\n\
                      marco:x:1000:1000:Marco:/home/marco:/usr/bin/fish\n\
                      relocated:x:1001:1001::/srv/people/relocated:/bin/sh\n\
                      noshell:x:1002:1002:::\n";
        assert_eq!(
            passwd_home(passwd, "marco"),
            Some(PathBuf::from("/home/marco"))
        );
        // A home outside /home is exactly why the field is read, not guessed.
        assert_eq!(
            passwd_home(passwd, "relocated"),
            Some(PathBuf::from("/srv/people/relocated"))
        );
        assert_eq!(passwd_home(passwd, "root"), Some(PathBuf::from("/root")));
        // An empty home field is not a usable answer.
        assert_eq!(passwd_home(passwd, "noshell"), None);
        assert_eq!(passwd_home(passwd, "absent"), None);
    }

    #[test]
    fn popup_shadow_is_opt_in_and_validated() {
        assert!(!parse("").unwrap().popup_shadow);
        assert!(parse("[ui]\npopup_shadow = true").unwrap().popup_shadow);
        assert!(!parse("[ui]\npopup_shadow = false").unwrap().popup_shadow);
        assert!(parse("[ui]\npopup_shadow = 'yes'").is_err());
    }

    #[test]
    fn parses_theme_name_and_overrides() {
        let config = parse(
            r##"
[theme]
name = "tokyo-night"

[theme.overrides]
accent = "#ff9e64"
border = "darkgray"
selection_bg = "#3b4261"
"##,
        )
        .unwrap();
        assert_eq!(config.theme.as_deref(), Some("tokyo-night"));
        assert_eq!(
            config.overrides,
            vec![
                ("accent".to_string(), "#ff9e64".to_string()),
                ("border".to_string(), "darkgray".to_string()),
                ("selection_bg".to_string(), "#3b4261".to_string()),
            ]
        );
    }

    #[test]
    fn empty_input_yields_default() {
        assert_eq!(parse("").unwrap(), UserConfig::default());
    }

    #[test]
    fn view_grouping_defaults_to_flat_and_accepts_booleans() {
        for input in [
            "",
            "[view]",
            "[theme]\nname = \"nord\"",
            "[view]\ngroup_by_process = false",
        ] {
            assert!(!parse(input).unwrap().group_by_process);
        }
        let config = parse(
            "[theme]\nname = \"nord\"\n[ui]\npopup_shadow = true\n[view]\ngroup_by_process = true",
        )
        .unwrap();
        assert!(config.group_by_process);
        assert!(config.popup_shadow);
        assert_eq!(config.theme.as_deref(), Some("nord"));
        assert!(parse("[view]\ngroup_by_process = \"true\"").is_err());
    }

    #[test]
    fn mirrored_traffic_graph_defaults_to_true_and_accepts_booleans() {
        for input in ["", "[view]", "[view]\nmirrored_traffic_graph = true"] {
            assert!(parse(input).unwrap().mirrored_traffic_graph);
        }
        let off = parse("[view]\nmirrored_traffic_graph = false").unwrap();
        assert!(!off.mirrored_traffic_graph);
        assert!(parse("[view]\nmirrored_traffic_graph = \"no\"").is_err());
    }

    #[test]
    fn rate_unit_defaults_to_none_and_accepts_strings() {
        for input in ["", "[view]"] {
            assert_eq!(parse(input).unwrap().rate_unit, None);
        }
        for unit in ["bytes", "bits"] {
            let config = parse(&format!("[view]\nrate_unit = \"{unit}\"")).unwrap();
            assert_eq!(config.rate_unit.as_deref(), Some(unit));
        }
        assert!(parse("[view]\nrate_unit = 123").is_err());
    }

    #[test]
    fn theme_name_without_overrides() {
        let config = parse("[theme]\nname = \"nord\"\n").unwrap();
        assert_eq!(config.theme.as_deref(), Some("nord"));
        assert!(config.overrides.is_empty());
    }

    #[test]
    fn invalid_toml_is_an_error() {
        let err = parse("not [valid toml").unwrap_err();
        assert!(!err.is_empty());
    }

    #[test]
    fn parse_error_never_echoes_file_contents() {
        // A parse error on a file rustnet was never meant to read (here a
        // shadow-style line) must not quote the offending source back.
        let err = parse("root:$6$hunter2$abcdef:19000:0:99999:7:::").unwrap_err();
        assert!(!err.contains("hunter2"), "{err}");
        // The line number alone is fine and expected.
        let err = parse("[theme]\nname = not-quoted\n").unwrap_err();
        assert!(err.contains("(line 2)"), "{err}");
        assert!(!err.contains("not-quoted"), "{err}");
    }

    #[test]
    fn unknown_keys_are_ignored() {
        let config = parse(
            r#"
[capture]
foo = 1

[view]
unknown = "x"

[theme]
name = "gruvbox"
unknown = "x"
"#,
        )
        .unwrap();
        assert_eq!(config.theme.as_deref(), Some("gruvbox"));
        assert!(config.overrides.is_empty());
    }

    #[test]
    fn patch_view_lang_replaces_an_existing_key() {
        let patched = patch_view_lang("[view]\nlang = \"en\"\n", "zh").unwrap();
        assert_eq!(patched, "[view]\nlang = \"zh\"\n");
    }

    #[test]
    fn patch_view_lang_keeps_comments_and_unknown_keys() {
        let original = "\
# rustnet config
[theme]
name = \"nord\"  # keep me

[view]
group_by_process = true
lang = \"en\"  # the language
unknown = \"x\"
";
        let patched = patch_view_lang(original, "zh").unwrap();
        assert_eq!(
            patched,
            "\
# rustnet config
[theme]
name = \"nord\"  # keep me

[view]
group_by_process = true
lang = \"zh\"  # the language
unknown = \"x\"
"
        );
    }

    #[test]
    fn patch_view_lang_inserts_into_an_existing_view_table() {
        let patched = patch_view_lang(
            "[theme]\nname = \"nord\"\n\n[view]\nrate_unit = \"bits\"\n",
            "zh",
        )
        .unwrap();
        assert_eq!(
            patched,
            "[theme]\nname = \"nord\"\n\n[view]\nrate_unit = \"bits\"\nlang = \"zh\"\n"
        );
    }

    #[test]
    fn patch_view_lang_appends_a_view_table_when_missing() {
        let patched = patch_view_lang("[theme]\nname = \"nord\"\n", "zh").unwrap();
        assert_eq!(
            patched,
            "[theme]\nname = \"nord\"\n\n[view]\nlang = \"zh\"\n"
        );
        assert_eq!(parse(&patched).unwrap().lang.as_deref(), Some("zh"));
    }

    #[test]
    fn patch_view_lang_creates_a_config_from_nothing() {
        let patched = patch_view_lang("", "zh").unwrap();
        assert_eq!(patched, "[view]\nlang = \"zh\"\n");
        assert_eq!(parse(&patched).unwrap().lang.as_deref(), Some("zh"));
    }

    #[test]
    fn patch_view_lang_leaves_other_tables_alone() {
        let original = "[view]\nlang = \"en\"\n\n[other]\nlang = \"keep\"\n";
        let patched = patch_view_lang(original, "zh").unwrap();
        assert_eq!(
            patched,
            "[view]\nlang = \"zh\"\n\n[other]\nlang = \"keep\"\n"
        );
    }

    #[test]
    fn patch_view_lang_keeps_crlf_line_endings() {
        let patched = patch_view_lang("[view]\r\nlang = \"en\"\r\n", "zh").unwrap();
        assert_eq!(patched, "[view]\r\nlang = \"zh\"\r\n");
    }

    #[test]
    fn patch_view_lang_handles_a_view_header_without_a_line_ending() {
        let patched = patch_view_lang("[view]", "zh").unwrap();
        assert_eq!(patched, "[view]\nlang = \"zh\"\n");
    }

    #[test]
    fn patch_view_lang_does_not_match_a_similar_key() {
        let patched = patch_view_lang("[view]\nlanguage = \"en\"\n", "zh").unwrap();
        assert_eq!(patched, "[view]\nlanguage = \"en\"\nlang = \"zh\"\n");
    }

    #[test]
    fn patch_view_lang_patches_a_dotted_root_key() {
        let patched = patch_view_lang("view.lang = \"en\"\n", "zh").unwrap();
        assert_eq!(patched, "view.lang = \"zh\"\n");
        assert_eq!(parse(&patched).unwrap().lang.as_deref(), Some("zh"));
    }

    #[test]
    fn patch_view_lang_adds_a_dotted_root_key_next_to_the_others() {
        let original = "view.group_by_process = true\n\n[theme]\nname = \"nord\"\n";
        let patched = patch_view_lang(original, "zh").unwrap();
        assert_eq!(
            patched,
            "view.group_by_process = true\nview.lang = \"zh\"\n\n[theme]\nname = \"nord\"\n"
        );
        let config = parse(&patched).unwrap();
        assert_eq!(config.lang.as_deref(), Some("zh"));
        assert!(config.group_by_process);
    }

    #[test]
    fn patch_view_lang_handles_a_commented_table_header() {
        // `[view] # comment` is the same table as `[view]`; appending a second
        // `[view]` table would make the whole file invalid.
        let original = "[view] # my settings\nlang = \"en\"\n";
        let patched = patch_view_lang(original, "zh").unwrap();
        assert_eq!(patched, "[view] # my settings\nlang = \"zh\"\n");
        assert_eq!(parse(&patched).unwrap().lang.as_deref(), Some("zh"));
    }

    #[test]
    fn patch_view_lang_handles_spaces_inside_the_table_header() {
        let original = "[ view ]\nlang = \"en\"\n";
        let patched = patch_view_lang(original, "zh").unwrap();
        assert_eq!(patched, "[ view ]\nlang = \"zh\"\n");
        assert_eq!(parse(&patched).unwrap().lang.as_deref(), Some("zh"));
    }

    #[test]
    fn patch_view_lang_handles_a_quoted_table_header() {
        let original = "[\"view\"]\nlang = \"en\"\n";
        let patched = patch_view_lang(original, "zh").unwrap();
        assert_eq!(patched, "[\"view\"]\nlang = \"zh\"\n");
        assert_eq!(parse(&patched).unwrap().lang.as_deref(), Some("zh"));
    }

    #[test]
    fn patch_view_lang_handles_a_byte_order_mark() {
        let original = "\u{feff}[view]\nlang = \"en\"\n";
        let patched = patch_view_lang(original, "zh").unwrap();
        assert_eq!(patched, "\u{feff}[view]\nlang = \"zh\"\n");
        assert_eq!(parse(&patched).unwrap().lang.as_deref(), Some("zh"));
    }

    #[test]
    fn patch_view_lang_never_touches_a_multi_line_string() {
        // The new key is placed before the multi-line string, never inside it.
        let original = "[view]\nnote = \"\"\"\nlang = \"en\"\n[not-a-table]\n\"\"\"\n";
        let patched = patch_view_lang(original, "zh").unwrap();
        assert_eq!(
            patched,
            "[view]\nlang = \"zh\"\nnote = \"\"\"\nlang = \"en\"\n[not-a-table]\n\"\"\"\n"
        );
    }

    #[test]
    fn patch_view_lang_refuses_an_inline_view_table() {
        let original = "view = { lang = \"en\" }\n";
        assert!(patch_view_lang(original, "zh").is_err());
    }

    #[test]
    fn patch_view_lang_refuses_an_array_of_tables_named_view() {
        let original = "[[view]]\nname = \"x\"\n";
        assert!(patch_view_lang(original, "zh").is_err());
    }

    #[test]
    fn patch_view_lang_refuses_a_table_name_written_with_escapes() {
        // "vi\u0065w" is the table `view`; adding a `[view]` table would
        // duplicate it.
        let original = "[\"vi\\u0065w\"]\nlang = \"en\"\n";
        assert!(patch_view_lang(original, "zh").is_err());
    }

    #[test]
    fn patch_view_lang_refuses_a_key_written_with_escapes() {
        let original = "[view]\n\"l\\u0061ng\" = \"en\"\n";
        assert!(patch_view_lang(original, "zh").is_err());
    }

    #[test]
    fn patch_view_lang_refuses_a_dotted_key_with_a_multi_line_value() {
        let original = "view.note = \"\"\"\ntext\n\"\"\"\n";
        assert!(patch_view_lang(original, "zh").is_err());
    }

    #[test]
    fn patch_view_lang_refuses_a_broken_config() {
        let original = "[view\nlang = \"en\"\n";
        assert!(patch_view_lang(original, "zh").is_err());
    }

    #[test]
    fn patch_view_lang_refuses_a_multi_line_lang_value() {
        let original = "[view]\nlang = \"\"\"en\"\"\"\n";
        assert!(patch_view_lang(original, "zh").is_err());
    }

    #[test]
    fn patch_view_lang_ignores_a_view_sub_table() {
        let original = "[view]\nrate_unit = \"bits\"\n\n[view.extra]\nlang = \"keep\"\n";
        let patched = patch_view_lang(original, "zh").unwrap();
        assert_eq!(
            patched,
            "[view]\nrate_unit = \"bits\"\nlang = \"zh\"\n\n[view.extra]\nlang = \"keep\"\n"
        );
    }

    #[test]
    fn patched_config_still_parses() {
        let original = "[theme]\nname = \"nord\"\n\n[view]\ngroup_by_process = true\n";
        let patched = patch_view_lang(original, "zh").unwrap();
        let config = parse(&patched).unwrap();
        assert_eq!(config.lang.as_deref(), Some("zh"));
        assert!(config.group_by_process);
        assert_eq!(config.theme.as_deref(), Some("nord"));
    }

    #[test]
    fn write_config_atomically_replaces_the_file_and_keeps_permissions() {
        let dir = std::env::temp_dir().join(format!(
            "rustnet-config-test-{}-{}",
            std::process::id(),
            line!()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        std::fs::write(&path, "[view]\nlang = \"en\"\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o640)).unwrap();
        }

        write_config_atomically(&path, "[view]\nlang = \"zh\"\n").unwrap();
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "[view]\nlang = \"zh\"\n"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o640, "permissions must survive the rewrite");
        }
        // No temporary file is left behind.
        let leftovers: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name != "config.toml")
            .collect();
        assert!(leftovers.is_empty(), "leftover files: {leftovers:?}");

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn write_config_atomically_creates_a_new_file_owner_only() {
        let dir = std::env::temp_dir().join(format!(
            "rustnet-config-new-{}-{}",
            std::process::id(),
            line!()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");

        write_config_atomically(&path, "[view]\nlang = \"zh\"\n").unwrap();
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "[view]\nlang = \"zh\"\n"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "a new config must not be world-readable");
        }

        std::fs::remove_dir_all(&dir).unwrap();
    }
}
