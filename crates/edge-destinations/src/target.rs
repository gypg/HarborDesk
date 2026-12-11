use std::path::{Component, Path, Prefix};

/// Produce a *single browser URL*, never an executable or a Shell parsing command.
/// Local files are limited to browser-readable document types. Escape URL delimiters in filenames.
pub fn document_url(raw: &str) -> Result<String, String> {
    if raw.is_empty() || raw.len() > 32768 || raw.chars().any(char::is_control) {
        return Err("系统项目的地址无效。".into());
    }
    if let Some((scheme, rest)) = raw.split_once("://") {
        if !(scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")) {
            return Err("只支持网页或本地文档。".into());
        }
        let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
        if authority.is_empty()
            || authority.starts_with(':')
            || authority.contains('@')
            || raw.contains('\\')
            || raw.chars().any(char::is_whitespace)
        {
            return Err("网页地址缺少有效主机，或包含不支持的凭据或字符。".into());
        }
        return Ok(raw.into());
    }
    let local_disk = |p: &Path| {
        p.is_absolute()
            && matches!(p.components().next(), Some(Component::Prefix(x)) if matches!(x.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
    };
    let path = Path::new(raw);
    let document = |p: &Path| {
        p.extension().and_then(|s| s.to_str()).is_some_and(|s| {
            ["htm", "html", "pdf", "txt", "png", "jpg", "jpeg", "webp"]
                .iter()
                .any(|v| s.eq_ignore_ascii_case(v))
        })
    };
    if !local_disk(path) || !document(path) {
        return Err("此项目不是支持的本地文档或网页。".into());
    }
    let path = path
        .canonicalize()
        .map_err(|_| "本地文档已移动或无法读取。")?;
    if !local_disk(&path) || !document(&path) || !path.is_file() {
        return Err("文档不是本地普通文件。".into());
    }
    let s = path.to_str().ok_or("文档路径无法显示。")?;
    let s = s.strip_prefix(r"\\?\").unwrap_or(s);
    if s.as_bytes().get(1) != Some(&b':') || s[2..].contains(':') {
        return Err("文档路径无效。".into());
    }
    let mut url = String::from("file:///");
    for &b in s.as_bytes() {
        match b {
            b'\\' | b'/' => url.push('/'),
            b':' | b'-' | b'_' | b'.' | b'~' | b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' => {
                url.push(b as char)
            }
            _ => {
                use std::fmt::Write;
                write!(url, "%{b:02X}").unwrap();
            }
        }
    }
    Ok(url)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn permits_web_documents_and_rejects_shell_commands_and_options() {
        let url = "https://example.invalid/one?q=a%20b&lang=en#part";
        assert_eq!(document_url(url).unwrap(), url);
        for bad in [
            "--load-extension=x",
            "javascript:alert(1)",
            "shell:AppsFolder",
            "https:///missing",
            "https://reader@example.invalid",
            "https://a\r\nx",
            r"\\server\a\x.pdf",
            r"C:\Windows\notepad.exe",
        ] {
            assert!(document_url(bad).is_err(), "{bad:?}");
        }
    }
    #[test]
    fn local_unicode_filename_is_one_encoded_file_url() {
        let p = std::env::temp_dir().join(format!("HarborEdgeDoc-{}", std::process::id()));
        std::fs::create_dir(&p).unwrap();
        let f = p.join("档 #%.txt");
        std::fs::write(&f, b"fixture").unwrap();
        let url = document_url(f.to_str().unwrap()).unwrap();
        assert!(url.starts_with("file:///"));
        assert!(url.ends_with("/%E6%A1%A3%20%23%25.txt"));
        std::fs::remove_file(&f).unwrap();
        assert!(document_url(f.to_str().unwrap()).is_err());
        std::fs::remove_dir(p).unwrap();
    }
}
