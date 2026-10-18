use crate::{AppError, Result, id, validation};
use base64::{Engine, engine::general_purpose::STANDARD};
use office_oxide::{Document, DocumentFormat};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::io::{Cursor, Read};

const MAX_FILE_BYTES: usize = 4 * 1024 * 1024;
const MAX_BATCH_BYTES: usize = 6 * 1024 * 1024;
const MAX_DOCUMENTS: usize = 100;
const MAX_PACKAGE_BYTES: u64 = 16 * 1024 * 1024;
const CFB_MAGIC: &[u8] = b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1";

pub fn import_documents(body: &Value) -> Result<Vec<Value>> {
    let documents = body["documents"]
        .as_array()
        .filter(|items| !items.is_empty() && items.len() <= MAX_DOCUMENTS)
        .ok_or_else(|| AppError::bad("document_count", "每次导入需要 1–100 个文档"))?;
    let split = body.get("split").unwrap_or(&Value::Null);
    let split = if split.is_null() {
        "optimization"
    } else {
        split
            .as_str()
            .filter(|value| ["optimization", "validation", "test"].contains(value))
            .ok_or_else(|| AppError::bad("invalid_split", "数据划分非法"))?
    };
    let mut total_bytes = 0;
    let mut samples = Vec::with_capacity(documents.len());
    for document in documents {
        let filename = validation::required(document, "name")?;
        // The name is data only: no uploaded file is written to a host path.
        if filename.len() > 255
            || filename.chars().any(char::is_control)
            || filename.contains(['/', '\\'])
            || filename == "."
            || filename == ".."
        {
            return Err(AppError::bad(
                "document_filename",
                "文档名称须为不含路径的文件名，最多 255 字节",
            ));
        }
        let extension = filename
            .rsplit('.')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        if !["docx", "doc", "docs", "md", "markdown", "txt"].contains(&extension.as_str()) {
            return Err(AppError::bad(
                "document_format",
                format!("{filename}：不支持的文档格式"),
            ));
        }
        let encoded = validation::required(document, "content_base64")?;
        if encoded.len() > MAX_FILE_BYTES.div_ceil(3) * 4 {
            return Err(file_error(filename, "单个文件不能超过 4 MiB"));
        }
        let bytes = STANDARD
            .decode(encoded)
            .map_err(|_| file_error(filename, "文件内容不是合法 Base64"))?;
        total_bytes += bytes.len();
        if bytes.len() > MAX_FILE_BYTES || total_bytes > MAX_BATCH_BYTES {
            return Err(file_error(filename, "单文件上限 4 MiB，整批上限 6 MiB"));
        }
        let (article, source_format) = match extension.as_str() {
            "txt" | "md" | "markdown" => (
                decode_text(&bytes).map_err(|_| {
                    file_error(
                        filename,
                        "文本须为 UTF-8 或带 BOM 的 UTF-16，且不能包含二进制内容",
                    )
                })?,
                if extension == "txt" {
                    "txt"
                } else {
                    "markdown"
                },
            ),
            _ => {
                let format = if bytes.starts_with(b"PK\x03\x04") {
                    if extension == "doc" {
                        return Err(file_error(filename, "文件是 DOCX，请使用 .docx 扩展名"));
                    }
                    preflight_docx(&bytes).map_err(|error| file_error(filename, &error))?;
                    DocumentFormat::Docx
                } else if bytes.starts_with(CFB_MAGIC) {
                    if extension == "docx" {
                        return Err(file_error(filename, "DOCX 格式不匹配或文档已加密"));
                    }
                    DocumentFormat::Doc
                } else {
                    return Err(file_error(filename, "文件不是支持的 Word DOC 或 DOCX 文档"));
                };
                let parsed = Document::from_reader(Cursor::new(bytes.clone()), format)
                    .map_err(|_| file_error(filename, "Word 文档损坏、已加密或格式不受支持"))?;
                if parsed.format() != format {
                    return Err(file_error(filename, "文件内容不是 Word 文档"));
                }
                if parsed.as_doc().is_some_and(|doc| !doc.text_complete()) {
                    return Err(file_error(filename, "Word 文档正文不完整或文件已截断"));
                }
                (
                    parsed.plain_text(),
                    if format == DocumentFormat::Docx {
                        "docx"
                    } else {
                        "doc"
                    },
                )
            }
        };
        if article.trim().is_empty() {
            return Err(file_error(filename, "文档没有可提取的正文"));
        }
        if article.len() > 500_000 {
            return Err(file_error(filename, "提取正文不能超过 500 KB"));
        }
        let sample_id = id();
        let source_hash = format!("{:x}", Sha256::digest(&bytes));
        samples.push(json!({
            "id": sample_id,
            "input": {"article": article}, "target": {}, "split": split,
            "group_key": format!("document-{source_hash}"),
            "metadata": {"original_filename": filename, "source_format": source_format,
                "source_bytes": bytes.len(), "source_hash": source_hash, "reference_status": "missing"}
        }));
    }
    // Use the same validation and content hashes as JSONL, before any database write.
    validation::import_samples(
        &samples
            .iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join("\n"),
        &Value::Null,
    )
}

fn file_error(filename: &str, message: &str) -> AppError {
    AppError::bad("document_parse", format!("{filename}：{message}"))
}

fn decode_text(bytes: &[u8]) -> std::result::Result<String, ()> {
    let decoded = if bytes.starts_with(&[0xff, 0xfe]) || bytes.starts_with(&[0xfe, 0xff]) {
        if !bytes.len().is_multiple_of(2) {
            return Err(());
        }
        let little_endian = bytes[0] == 0xff;
        let units: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|pair| {
                if little_endian {
                    u16::from_le_bytes([pair[0], pair[1]])
                } else {
                    u16::from_be_bytes([pair[0], pair[1]])
                }
            })
            .collect();
        String::from_utf16(&units).map_err(|_| ())?
    } else {
        std::str::from_utf8(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(bytes))
            .map_err(|_| ())?
            .to_owned()
    };
    if decoded
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
    {
        return Err(());
    }
    Ok(decoded.replace("\r\n", "\n").replace('\r', "\n"))
}

fn preflight_docx(bytes: &[u8]) -> std::result::Result<(), String> {
    let mut archive =
        zip::ZipArchive::new(Cursor::new(bytes)).map_err(|_| "DOCX 压缩包损坏".to_owned())?;
    if archive.len() > 256 {
        return Err("DOCX 包含过多文件（最多 256 项）".into());
    }
    let mut total = 0u64;
    let mut has_document = false;
    for index in 0..archive.len() {
        let mut entry = archive
            .by_index(index)
            .map_err(|_| "DOCX 压缩包无法读取".to_owned())?;
        total = total.checked_add(entry.size()).ok_or("DOCX 解压大小溢出")?;
        if total > MAX_PACKAGE_BYTES {
            return Err("DOCX 解压内容不能超过 16 MiB".into());
        }
        if entry.name().map_err(|_| "DOCX 包含非法文件名".to_owned())? == "word/document.xml"
        {
            has_document = true;
        }
        // Verify actual decompression and CRC with a hard bound; never extract paths.
        let copied = std::io::copy(
            &mut entry.by_ref().take(MAX_PACKAGE_BYTES + 1),
            &mut std::io::sink(),
        )
        .map_err(|_| "DOCX 压缩包损坏或已加密".to_owned())?;
        if copied != entry.size() || copied > MAX_PACKAGE_BYTES {
            return Err("DOCX 解压大小不合法".into());
        }
    }
    if !has_document {
        return Err("DOCX 缺少 word/document.xml 正文".into());
    }
    Ok(())
}
