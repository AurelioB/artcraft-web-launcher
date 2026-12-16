//! Validation of an extracted release before publication: static content checks, then a fetch
//! through the server's own file-serving code on a private loopback listener.

use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};
use std::sync::LazyLock;
use std::time::Duration;

use regex::Regex;
use sha2::{Digest, Sha256};

use crate::fsutil::walk_tree;
use crate::github::USER_AGENT;
use crate::precompress::{self, MIN_BYTES as COMPRESS_MIN_BYTES};

const WASM_MAGIC: &[u8] = b"\0asm";
const GZIP_MAGIC: &[u8] = b"\x1f\x8b";
/// Suffixes of WebAssembly modules. Some apps ship theirs gzipped (their page fetches the file
/// and inflates it with `DecompressionStream`), FigCraft under a `.wasm.bin` name.
const WASM_SUFFIXES: &[&str] = &[".wasm", ".wasm.bin"];
const NATIVE_MAGICS: &[&[u8]] = &[
    b"\x7fELF",
    b"\xfe\xed\xfa\xce",
    b"\xfe\xed\xfa\xcf",
    b"\xce\xfa\xed\xfe",
    b"\xcf\xfa\xed\xfe",
];
/// Files whose quoted asset references are checked against the release contents.
const SCANNED: &[&str] = &["index.html", "sw.js"];
const JS_TYPES: &[&str] = &["text/javascript", "application/javascript"];

static REF_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"["'`]([^"'`\s<>()]+?\.(?:m?js|wasm|css|png|svg|ico|webmanifest|json|jpe?g|webp|gif|woff2?|ttf|otf))(?:\?[^"'`\s]*)?["'`]"#)
        .unwrap()
});
static LINK_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?is)<link\b[^>]*>").unwrap());
static ATTR_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?is)\s(rel|href)\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"'>]+))"#).unwrap()
});

#[derive(Debug)]
pub enum ValidationError {
    /// The release cannot be served safely as published.
    Invalid(String),
    /// The private candidate listener could not be reached; try again later.
    Unavailable(String),
}

impl std::fmt::Display for ValidationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ValidationError::Invalid(m) | ValidationError::Unavailable(m) => f.write_str(m),
        }
    }
}

impl std::error::Error for ValidationError {}

fn invalid<T>(msg: impl Into<String>) -> Result<T, ValidationError> {
    Err(ValidationError::Invalid(msg.into()))
}

#[derive(Debug, Default)]
pub struct Report {
    pub wasm_files: Vec<String>,
    /// WebAssembly modules shipped gzipped, to be served byte for byte without `Content-Encoding`.
    pub gzipped_wasm: Vec<String>,
    /// WebAssembly modules large enough that the server must compress them.
    pub compressible: Vec<String>,
    pub js_files: Vec<String>,
    pub references: Vec<String>,
    /// The page's own icon (see [`favicon`]), relative to the release root.
    pub favicon: Option<String>,
    pub warnings: Vec<String>,
}

fn head(path: &Path, n: usize) -> io::Result<Vec<u8>> {
    let mut buf = Vec::with_capacity(n);
    File::open(path)?.take(n as u64).read_to_end(&mut buf)?;
    Ok(buf)
}

fn is_native_binary(path: &Path) -> io::Result<bool> {
    let h = head(path, 64)?;
    if NATIVE_MAGICS.iter().any(|m| h.starts_with(m)) {
        return Ok(true);
    }
    if h.starts_with(b"MZ") && h.len() >= 0x40 {
        let pe = u32::from_le_bytes(h[0x3c..0x40].try_into().unwrap()) as u64;
        let mut f = File::open(path)?;
        let mut sig = [0u8; 4];
        if io::Seek::seek(&mut f, io::SeekFrom::Start(pe)).is_ok() && f.read_exact(&mut sig).is_ok()
        {
            return Ok(&sig == b"PE\0\0");
        }
    }
    Ok(false)
}

fn sha256_reader(mut r: impl Read, limit: u64) -> io::Result<Option<[u8; 32]>> {
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    let mut total = 0u64;
    loop {
        let n = r.read(&mut buf)?;
        if n == 0 {
            return Ok(Some(h.finalize().into()));
        }
        total += n as u64;
        if total > limit {
            return Ok(None);
        }
        h.update(&buf[..n]);
    }
}

#[derive(Debug, PartialEq)]
enum WasmKind {
    Plain,
    Gzipped,
}

/// Whether `path` holds a WebAssembly module, either as is or as a complete gzip stream of one
/// (inflated within `limit` bytes, its checksum verified).
fn wasm_kind(path: &Path, limit: u64) -> io::Result<Option<WasmKind>> {
    let h = head(path, 4)?;
    if h == WASM_MAGIC {
        return Ok(Some(WasmKind::Plain));
    }
    if !h.starts_with(GZIP_MAGIC) {
        return Ok(None);
    }
    let mut dec = flate2::read::MultiGzDecoder::new(io::BufReader::new(File::open(path)?));
    let mut magic = Vec::with_capacity(4);
    if (&mut dec).take(4).read_to_end(&mut magic).is_err() || magic != WASM_MAGIC {
        return Ok(None);
    }
    Ok(match sha256_reader(dec, limit.saturating_sub(4)) {
        Ok(Some(_)) => Some(WasmKind::Gzipped),
        _ => None,
    })
}

/// The server answers with a precompressed `.gz`/`.br` copy instead of the original, so the copy
/// must decompress to exactly the original bytes.
fn precompressed_matches(copy: &Path, original: &Path, limit: u64) -> bool {
    let decoded = match precompress::decoder(copy).map(|d| d.map(|r| sha256_reader(r, limit))) {
        Ok(Some(Ok(Some(d)))) => d,
        _ => return false,
    };
    matches!(File::open(original).and_then(|f| sha256_reader(f, u64::MAX)), Ok(Some(d)) if d == decoded)
}

fn rel_string(root: &Path, p: &Path) -> String {
    p.strip_prefix(root)
        .unwrap_or(p)
        .to_string_lossy()
        .into_owned()
}

/// Resolve `reference` (relative to `base_dir`) lexically, refusing to leave `root`.
fn resolve(root: &Path, base_dir: &Path, reference: &str) -> Option<PathBuf> {
    let mut parts: Vec<String> = base_dir
        .strip_prefix(root)
        .ok()?
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    for c in Path::new(reference).components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                parts.pop()?;
            }
            Component::Normal(s) => parts.push(s.to_string_lossy().into_owned()),
            _ => return None,
        }
    }
    Some(parts.iter().collect())
}

/// String methods whose argument is compared with a URL rather than requested, e.g. EffectCraft
/// 0.19.0's `sw.js` skipping its optional config file with
/// `url.pathname.endsWith("/effectcraft-config.json")`.
const COMPARISONS: &[&str] = &[
    "endsWith",
    "startsWith",
    "includes",
    "indexOf",
    "lastIndexOf",
];

/// Whether the literal that follows `before` is the argument of `.<comparison>(`.
fn is_comparison_operand(before: &str) -> bool {
    let Some(call) = before.trim_end().strip_suffix('(') else {
        return false;
    };
    let call = call.trim_end();
    COMPARISONS.iter().any(|m| {
        call.strip_suffix(m)
            .is_some_and(|object| object.trim_end().ends_with('.'))
    })
}

/// Quoted asset paths in `text`: the files a page or service worker may request. Literals that
/// are only compared with URLs are not requests and are left out.
pub fn references(text: &str) -> Vec<String> {
    let mut refs: Vec<String> = REF_RE
        .captures_iter(text)
        .filter(|c| !is_comparison_operand(&text[..c.get(0).unwrap().start()]))
        .map(|c| c[1].to_string())
        .collect();
    refs.sort();
    refs.dedup();
    refs
}

/// Static checks on an extracted site rooted at `root`.
pub fn validate_tree(root: &Path, icon: &str, limit: u64) -> Result<Report, ValidationError> {
    let io_err = |e: io::Error| ValidationError::Invalid(format!("cannot inspect release: {e}"));
    let mut report = Report::default();
    if !root.join("index.html").is_file() {
        return invalid("entry page index.html is missing");
    }
    let mut paths = walk_tree(root).map_err(io_err)?;
    paths.sort();
    for p in &paths {
        let meta = fs::symlink_metadata(p).map_err(io_err)?;
        let rel = rel_string(root, p);
        if meta.file_type().is_symlink() {
            return invalid(format!("{rel}: symbolic links are not allowed"));
        }
        if !meta.is_file() {
            continue;
        }
        if is_native_binary(p).map_err(io_err)? {
            return invalid(format!(
                "{rel}: native executable or library in a web release (unexpected layout; if it is unused build output, exclude it in the app's manifest entry)"
            ));
        }
        if WASM_SUFFIXES.iter().any(|s| rel.ends_with(s)) {
            match wasm_kind(p, limit).map_err(io_err)? {
                Some(WasmKind::Plain) => {
                    if meta.len() >= COMPRESS_MIN_BYTES {
                        report.compressible.push(rel.clone());
                    }
                }
                Some(WasmKind::Gzipped) => report.gzipped_wasm.push(rel.clone()),
                None => return invalid(format!("{rel}: not a WebAssembly module")),
            }
            report.wasm_files.push(rel.clone());
        } else if rel.ends_with(".js") || rel.ends_with(".mjs") {
            report.js_files.push(rel.clone());
        }
        if let Some(orig) = rel.strip_suffix(".gz").or_else(|| rel.strip_suffix(".br")) {
            let original = root.join(orig);
            if original.is_file() && !precompressed_matches(p, &original, limit) {
                return invalid(format!("{rel}: precompressed copy does not match {orig}"));
            }
        }
    }
    if report.wasm_files.is_empty() {
        return invalid("no WebAssembly module found");
    }

    let mut scan: Vec<(PathBuf, Vec<String>)> = Vec::new();
    for name in SCANNED {
        let p = root.join(name);
        if p.is_file() {
            let text = fs::read_to_string(&p).unwrap_or_default();
            if *name == "index.html" {
                report.favicon = favicon(root, &text);
            }
            scan.push((p, references(&text)));
        }
    }
    let manifest = root.join("manifest.webmanifest");
    if manifest.is_file() {
        let v: serde_json::Value = serde_json::from_slice(&fs::read(&manifest).map_err(io_err)?)
            .map_err(|e| {
                ValidationError::Invalid(format!("manifest.webmanifest: invalid JSON: {e}"))
            })?;
        for key in ["start_url", "scope"] {
            if v.get(key)
                .and_then(|s| s.as_str())
                .is_some_and(|s| s.starts_with('/'))
            {
                return invalid(format!(
                    "manifest.webmanifest: {key} is root-absolute; the app needs path-prefix support"
                ));
            }
        }
        let icons = v
            .get("icons")
            .and_then(|i| i.as_array())
            .cloned()
            .unwrap_or_default();
        let srcs = icons
            .iter()
            .filter_map(|i| i.get("src")?.as_str().map(str::to_string))
            .collect();
        scan.push((manifest, srcs));
    }
    for (file, refs) in scan {
        let name = rel_string(root, &file);
        for r in refs {
            if r.starts_with("http://")
                || r.starts_with("https://")
                || r.starts_with("data:")
                || r.starts_with("blob:")
                || r.starts_with("//")
            {
                continue;
            }
            if r.starts_with('/') {
                return invalid(format!(
                    "{name} references {r:?} with a root-absolute URL; it cannot be served under a path prefix"
                ));
            }
            let Some(target) = resolve(root, file.parent().unwrap(), &r) else {
                return invalid(format!("{name} references {r:?} outside the release"));
            };
            if !root.join(&target).is_file() {
                return invalid(format!(
                    "{name} references {r:?}, which is not in the release"
                ));
            }
            report
                .references
                .push(target.to_string_lossy().into_owned());
        }
    }
    report.references.sort();
    report.references.dedup();
    if !icon.is_empty() && !root.join(icon).is_file() {
        report.warnings.push(format!(
            "configured icon {icon:?} not found; the launcher shows a monogram"
        ));
    }
    Ok(report)
}

/// The entry page's icon: the first `<link rel="icon">` (or `"shortcut icon"`) whose `href` is a
/// plain relative path to a file inside the release. URLs with a scheme, a query, a fragment,
/// percent-escapes or a root-absolute path, and paths leaving the release, are ignored, so the
/// result can be appended to the release's URL as is.
pub fn favicon(root: &Path, index_html: &str) -> Option<String> {
    LINK_RE.find_iter(index_html).find_map(|tag| {
        let (mut rel, mut href) = ("", "");
        for c in ATTR_RE.captures_iter(tag.as_str()) {
            let value = (2..=4).find_map(|i| c.get(i)).map_or("", |m| m.as_str());
            match c[1].to_ascii_lowercase().as_str() {
                "rel" => rel = value,
                _ => href = value,
            }
        }
        if !rel
            .split_ascii_whitespace()
            .any(|t| t.eq_ignore_ascii_case("icon"))
        {
            return None;
        }
        let href = href.trim();
        if href.is_empty()
            || href.starts_with('/')
            || !href
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-/".contains(&b))
        {
            return None;
        }
        let target = resolve(root, root, href)?;
        root.join(&target)
            .is_file()
            .then(|| target.to_string_lossy().into_owned())
    })
}

fn encode_path(rel: &str) -> String {
    rel.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// Fetch the staged candidate at `base_url` (which maps to the staged site and ends with '/')
/// through the same code that will serve it: MIME types, compressed delivery under a nested path
/// and reachability of referenced files.
pub fn check_serving(
    base_url: &str,
    report: &Report,
    timeout: Duration,
) -> Result<(), ValidationError> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(timeout))
        .max_redirects(0)
        .user_agent(USER_AGENT)
        .build()
        .new_agent();
    let get = |rel: &str, compressed: bool| -> Result<(String, Option<String>), ValidationError> {
        let url = format!("{base_url}{}", encode_path(rel));
        let mut req = agent.get(&url);
        if compressed {
            req = req.header("Accept-Encoding", "br, gzip");
        }
        let mut resp = req.call().map_err(|e| {
            ValidationError::Unavailable(format!(
                "serving check: candidate listener unreachable ({e})"
            ))
        })?;
        let status = resp.status().as_u16();
        if status != 200 {
            return invalid(format!(
                "serving check: {} returned HTTP {status}",
                if rel.is_empty() { "./" } else { rel }
            ));
        }
        let header = |k: &str| {
            resp.headers()
                .get(k)
                .and_then(|v| v.to_str().ok())
                .map(str::to_string)
        };
        let ctype = header("content-type")
            .unwrap_or_default()
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        let encoding = header("content-encoding");
        let _ = resp
            .body_mut()
            .as_reader()
            .take(1 << 16)
            .read_to_end(&mut Vec::new());
        Ok((ctype, encoding))
    };
    let (ctype, _) = get("", false)?;
    if ctype != "text/html" {
        return invalid(format!("serving check: entry page served as {ctype}"));
    }
    for rel in &report.wasm_files {
        let (ctype, enc) = get(rel, true)?;
        if report.gzipped_wasm.contains(rel) {
            // The page fetches these and inflates them itself (and may check the integrity of
            // the gzipped bytes): they must arrive exactly as shipped. A `.wasm.bin` name has no
            // WebAssembly MIME type; the page reads it as bytes.
            if let Some(enc) = enc {
                return invalid(format!(
                    "serving check: {rel} is already gzipped but is served with Content-Encoding {enc}"
                ));
            }
            if rel.ends_with(".wasm.bin") && ctype == "application/octet-stream" {
                continue;
            }
        }
        if ctype != "application/wasm" {
            return invalid(format!(
                "serving check: {rel} served as {ctype}, expected application/wasm"
            ));
        }
        if report.compressible.contains(rel) && !matches!(enc.as_deref(), Some("br" | "gzip")) {
            return invalid(format!("serving check: {rel} is not served compressed"));
        }
    }
    for rel in &report.js_files {
        let (ctype, _) = get(rel, false)?;
        if !JS_TYPES.contains(&ctype.as_str()) {
            return invalid(format!(
                "serving check: {rel} served as {ctype}, expected text/javascript"
            ));
        }
    }
    for rel in report
        .references
        .iter()
        .filter(|r| !report.wasm_files.contains(r) && !report.js_files.contains(r))
    {
        get(rel, false)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn site(files: &[(&str, &[u8])]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for (name, data) in files {
            let p = dir.path().join(name);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, data).unwrap();
        }
        dir
    }

    const INDEX: &[u8] = b"<script type=module>import init from './app.js'; await init({ module_or_path: './app_bg.wasm' });</script>";

    #[test]
    fn only_modules_at_or_above_the_compression_threshold_must_be_compressed() {
        let mut small = b"\0asm".to_vec();
        small.resize(COMPRESS_MIN_BYTES as usize - 1, 0);
        let mut large = b"\0asm".to_vec();
        large.resize(COMPRESS_MIN_BYTES as usize, 0);
        let d = site(&[
            ("index.html", b"<html>"),
            ("small.wasm", &small),
            ("large.wasm", &large),
        ]);
        let r = validate_tree(d.path(), "", 1 << 30).unwrap();
        assert_eq!(r.compressible, ["large.wasm"]);
    }

    #[test]
    fn favicon_is_a_plain_relative_path_inside_the_release() {
        let d = site(&[
            ("wordcraft-fa59e09a3f921e03.ico", b"i"),
            ("img/ai.storyteller.deckcraft-74e9.png", b"p"),
            ("secret.txt", b"s"),
        ]);
        let found = |html: &str| favicon(d.path(), html);
        // Hashed names as the Craft apps ship them, any attribute order and quoting.
        assert_eq!(
            found(
                r#"<link rel="icon" href="./wordcraft-fa59e09a3f921e03.ico" integrity="sha384-x">"#
            )
            .as_deref(),
            Some("wordcraft-fa59e09a3f921e03.ico")
        );
        assert_eq!(
            found("<LINK href=img/ai.storyteller.deckcraft-74e9.png REL='shortcut icon'>")
                .as_deref(),
            Some("img/ai.storyteller.deckcraft-74e9.png")
        );
        // The first usable link wins; unusable ones are skipped.
        assert_eq!(
            found(
                r#"<link rel="icon" href="https://evil.example/x.ico">
                <link rel="icon" href="missing.ico">
                <link rel="icon" href="./wordcraft-fa59e09a3f921e03.ico">"#
            )
            .as_deref(),
            Some("wordcraft-fa59e09a3f921e03.ico")
        );
        // No icon link (CADCraft), other rels, and unsafe references give nothing.
        for html in [
            "<html><head><title>CADCraft</title></head></html>",
            r#"<link rel="stylesheet" href="secret.txt">"#,
            r#"<link data-rel="icon" href="secret.txt">"#,
            r#"<link rel="apple-touch-icon" href="secret.txt">"#,
            r#"<link rel="icon" href="/secret.txt">"#,
            r#"<link rel="icon" href="../secret.txt">"#,
            r#"<link rel="icon" href="secret.txt?v=1">"#,
            r#"<link rel="icon" href="secret.txt#x">"#,
            r#"<link rel="icon" href="secret%2etxt">"#,
            r#"<link rel="icon" href="data:image/png;base64,AA==">"#,
            r#"<link rel="icon" href="javascript:alert(1)">"#,
            r#"<link rel="icon" href="img">"#,
        ] {
            assert_eq!(found(html), None, "{html}");
        }
    }

    #[test]
    fn valid_site_lists_assets_and_references() {
        let d = site(&[
            ("index.html", INDEX),
            ("app.js", b"x"),
            ("app_bg.wasm", b"\0asm\x01\0\0\0"),
        ]);
        let r = validate_tree(d.path(), "", 1 << 30).unwrap();
        assert_eq!(r.wasm_files, ["app_bg.wasm"]);
        assert_eq!(r.references, ["app.js", "app_bg.wasm"]);
    }

    #[test]
    fn root_absolute_and_missing_references_are_rejected() {
        let d = site(&[
            ("index.html", b"<script src=\"/app.js\"></script>"),
            ("app.js", b"x"),
            ("a.wasm", b"\0asm"),
        ]);
        let e = validate_tree(d.path(), "", 1 << 30)
            .unwrap_err()
            .to_string();
        assert!(e.contains("root-absolute"), "{e}");
        let d = site(&[
            ("index.html", b"<script src=\"./gone.js?v=1\"></script>"),
            ("a.wasm", b"\0asm"),
        ]);
        let e = validate_tree(d.path(), "", 1 << 30)
            .unwrap_err()
            .to_string();
        assert!(e.contains("not in the release"), "{e}");
        let d = site(&[
            ("index.html", b"<img src=\"../../x.png\">"),
            ("a.wasm", b"\0asm"),
        ]);
        let e = validate_tree(d.path(), "", 1 << 30)
            .unwrap_err()
            .to_string();
        assert!(e.contains("outside the release"), "{e}");
    }

    #[test]
    fn literals_compared_with_urls_are_not_references() {
        // EffectCraft 0.19.0: the service worker leaves an optional, absent config file alone.
        let sw = br#"self.addEventListener("fetch", (event) => {
  const url = new URL(event.request.url);
  if (url.pathname.endsWith("/effectcraft-config.json")) return;
  if (url.pathname .startsWith ( '/api/x.json' )) return;
  importScripts("./worker.js");
});"#;
        let d = site(&[
            ("index.html", INDEX),
            ("app.js", b"x"),
            ("app_bg.wasm", b"\0asm\x01\0\0\0"),
            ("sw.js", sw),
            ("worker.js", b"x"),
        ]);
        let r = validate_tree(d.path(), "", 1 << 30).unwrap();
        assert_eq!(r.references, ["app.js", "app_bg.wasm", "worker.js"]);
        // A request for the same path is still refused, also as a call named like a method.
        for sw in [
            &b"importScripts('/effectcraft-config.json')"[..],
            b"fetch(\"/effectcraft-config.json\")",
            b"endsWith(\"/effectcraft-config.json\")",
        ] {
            let d = site(&[
                ("index.html", INDEX),
                ("app.js", b"x"),
                ("app_bg.wasm", b"\0asm"),
                ("sw.js", sw),
            ]);
            let e = validate_tree(d.path(), "", 1 << 30)
                .unwrap_err()
                .to_string();
            assert!(e.contains("root-absolute"), "{e}");
        }
    }

    #[test]
    fn native_binaries_bad_wasm_and_mismatched_gzip_are_rejected() {
        let d = site(&[
            ("index.html", b"<html>"),
            ("a.wasm", b"\0asm"),
            ("deps/lib.so", b"\x7fELF\x02\x01"),
        ]);
        assert!(
            validate_tree(d.path(), "", 1 << 30)
                .unwrap_err()
                .to_string()
                .contains("native executable")
        );
        let d = site(&[("index.html", b"<html>"), ("a.wasm", b"<html>404</html>")]);
        assert!(
            validate_tree(d.path(), "", 1 << 30)
                .unwrap_err()
                .to_string()
                .contains("not a WebAssembly")
        );
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        io::Write::write_all(&mut gz, b"different").unwrap();
        let gz = gz.finish().unwrap();
        let d = site(&[
            ("index.html", b"<html>"),
            ("a.wasm", b"\0asm"),
            ("a.js", b"original"),
            ("a.js.gz", &gz),
        ]);
        assert!(
            validate_tree(d.path(), "", 1 << 30)
                .unwrap_err()
                .to_string()
                .contains("does not match")
        );
        let d = site(&[("index.html", b"<html>")]);
        assert!(
            validate_tree(d.path(), "", 1 << 30)
                .unwrap_err()
                .to_string()
                .contains("no WebAssembly")
        );
    }

    fn gzip(data: &[u8]) -> Vec<u8> {
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        io::Write::write_all(&mut gz, data).unwrap();
        gz.finish().unwrap()
    }

    #[test]
    fn gzipped_modules_are_accepted_under_wasm_and_wasm_bin_names() {
        let mut module = b"\0asm\x01\0\0\0".to_vec();
        module.resize(4 * COMPRESS_MIN_BYTES as usize, 0);
        let gz = gzip(&module);
        let d = site(&[
            ("index.html", b"<html>"),
            ("a_bg.wasm", &gz),
            ("b_bg.wasm.bin", &gz),
            ("c_bg.wasm.bin", &module),
        ]);
        let r = validate_tree(d.path(), "", 1 << 30).unwrap();
        assert_eq!(
            r.wasm_files,
            ["a_bg.wasm", "b_bg.wasm.bin", "c_bg.wasm.bin"]
        );
        assert_eq!(r.gzipped_wasm, ["a_bg.wasm", "b_bg.wasm.bin"]);
        assert_eq!(r.compressible, ["c_bg.wasm.bin"]);
    }

    #[test]
    fn gzipped_modules_must_inflate_completely_to_webassembly_within_the_limit() {
        let module = b"\0asm\x01\0\0\0".repeat(1000);
        let gz = gzip(&module);
        let not_wasm = gzip(b"<html>404</html>");
        let truncated = &gz[..gz.len() - 6];
        let mut corrupt = gz.clone();
        let n = corrupt.len();
        corrupt[n - 8] ^= 0xff; // CRC32
        for (name, data) in [
            ("a.wasm", &not_wasm[..]),
            ("a.wasm.bin", &not_wasm[..]),
            ("a.wasm", truncated),
            ("a.wasm", &corrupt[..]),
            ("a.wasm.bin", b"<html>404</html>"),
        ] {
            let d = site(&[("index.html", b"<html>"), (name, data)]);
            let e = validate_tree(d.path(), "", 1 << 30)
                .unwrap_err()
                .to_string();
            assert!(e.contains("not a WebAssembly module"), "{name}: {e}");
        }
        let d = site(&[("index.html", b"<html>"), ("a.wasm", &gz)]);
        assert!(validate_tree(d.path(), "", module.len() as u64).is_ok());
        let e = validate_tree(d.path(), "", module.len() as u64 - 1)
            .unwrap_err()
            .to_string();
        assert!(e.contains("not a WebAssembly module"), "{e}");
    }

    #[test]
    fn gzipped_modules_are_served_as_shipped() {
        let staging = tempfile::tempdir().unwrap();
        let root = staging.path().join("cand/site");
        fs::create_dir_all(&root).unwrap();
        let gz = gzip(&b"\0asm\x01\0\0\0".repeat(1000));
        for (name, data) in [
            ("index.html", INDEX),
            ("app.js", b"export default function init() {}"),
            ("app_bg.wasm", &gz),
            ("fig_bg.wasm.bin", &gz),
        ] {
            fs::write(root.join(name), data).unwrap();
        }
        let report = validate_tree(&root, "", 1 << 30).unwrap();
        precompress::precompress_tree(&root).unwrap();
        let base = format!(
            "{}cand/site/",
            crate::candidate::base_url(staging.path()).unwrap()
        );
        check_serving(&base, &report, Duration::from_secs(10)).unwrap();

        // A compressed copy would make the server add a layer the page does not expect.
        fs::write(root.join("app_bg.wasm.gz"), gzip(&gz)).unwrap();
        let e = check_serving(&base, &report, Duration::from_secs(10))
            .unwrap_err()
            .to_string();
        assert!(e.contains("app_bg.wasm is already gzipped"), "{e}");
    }
}
