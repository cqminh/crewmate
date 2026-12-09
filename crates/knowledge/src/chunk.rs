//! Cắt tài liệu thành đoạn ≤ ~1.200 ký tự theo tiêu đề markdown (`#`) và đoạn văn (cách nhau dòng trống).
//! Mỗi đoạn mang tiêu đề "Tài liệu › Mục" để tự đủ nghĩa khi đưa vào prompt.

/// Độ dài tối đa 1 đoạn (ký tự).
pub const MAX_CHUNK: usize = 1200;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chunk {
    pub heading: String,
    pub content: String,
}

pub fn split(title: &str, content: &str) -> Vec<Chunk> {
    let mut out = Vec::new();
    let mut section: Option<String> = None;
    let mut buf = String::new();
    let mut para = String::new();

    let heading = |section: &Option<String>| match section {
        Some(s) => format!("{title} › {s}"),
        None => title.to_owned(),
    };
    let flush = |buf: &mut String, out: &mut Vec<Chunk>, section: &Option<String>| {
        let text = buf.trim();
        if !text.is_empty() {
            out.push(Chunk {
                heading: heading(section),
                content: text.to_owned(),
            });
        }
        buf.clear();
    };
    // Thêm 1 đoạn văn vào đoạn đang gom; quá dài thì đóng đoạn, đoạn văn quá dài thì cắt nhỏ.
    let push_para =
        |para: &str, buf: &mut String, out: &mut Vec<Chunk>, section: &Option<String>| {
            let para = para.trim();
            if para.is_empty() {
                return;
            }
            if !buf.is_empty() && len(buf) + 2 + len(para) > MAX_CHUNK {
                flush(buf, out, section);
            }
            for piece in pieces(para) {
                if !buf.is_empty() && len(buf) + 2 + len(piece) > MAX_CHUNK {
                    flush(buf, out, section);
                }
                if !buf.is_empty() {
                    buf.push_str("\n\n");
                }
                buf.push_str(piece);
            }
        };

    for line in content.lines() {
        let t = line.trim_end();
        if let Some(h) = markdown_heading(t) {
            push_para(&para, &mut buf, &mut out, &section);
            para.clear();
            flush(&mut buf, &mut out, &section);
            section = Some(h.to_owned());
        } else if t.trim().is_empty() {
            push_para(&para, &mut buf, &mut out, &section);
            para.clear();
        } else {
            if !para.is_empty() {
                para.push('\n');
            }
            para.push_str(t);
        }
    }
    push_para(&para, &mut buf, &mut out, &section);
    flush(&mut buf, &mut out, &section);
    out
}

fn len(s: &str) -> usize {
    s.chars().count()
}

fn markdown_heading(line: &str) -> Option<&str> {
    let rest = line.trim_start().strip_prefix('#')?;
    let rest = rest.trim_start_matches('#');
    rest.starts_with(' ')
        .then(|| rest.trim())
        .filter(|h| !h.is_empty())
}

/// Cắt đoạn văn dài thành mảnh ≤ MAX_CHUNK, ưu tiên cắt sau dấu câu / xuống dòng, rồi khoảng trắng.
fn pieces(para: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = para;
    while len(rest) > MAX_CHUNK {
        // Vị trí byte của ký tự thứ MAX_CHUNK.
        let limit = rest
            .char_indices()
            .nth(MAX_CHUNK)
            .map_or(rest.len(), |(i, _)| i);
        let window = &rest[..limit];
        let cut = window
            .rfind(['\n', '.', '!', '?', ';'])
            .filter(|&i| i > limit / 2)
            .map(|i| i + 1)
            .or_else(|| window.rfind(' ').filter(|&i| i > limit / 2))
            .unwrap_or(limit);
        let (head, tail) = rest.split_at(cut);
        out.push(head.trim());
        rest = tail.trim_start();
    }
    if !rest.trim().is_empty() {
        out.push(rest.trim());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_by_markdown_headings() {
        let doc = "Giới thiệu chung.\n\n# Giao hàng\nGiao nội thành 2 giờ.\n\nPhí 30k.\n\n## Đổi trả\nĐổi trong 24h.";
        let chunks = split("Chính sách", doc);
        assert_eq!(
            chunks,
            vec![
                Chunk {
                    heading: "Chính sách".into(),
                    content: "Giới thiệu chung.".into()
                },
                Chunk {
                    heading: "Chính sách › Giao hàng".into(),
                    content: "Giao nội thành 2 giờ.\n\nPhí 30k.".into()
                },
                Chunk {
                    heading: "Chính sách › Đổi trả".into(),
                    content: "Đổi trong 24h.".into()
                },
            ]
        );
    }

    #[test]
    fn hashtag_is_not_a_heading() {
        assert_eq!(markdown_heading("#hoahong đẹp"), None);
        assert_eq!(markdown_heading("### Mục 3"), Some("Mục 3"));
        assert_eq!(markdown_heading("#   "), None);
    }

    #[test]
    fn long_text_is_cut_under_the_limit() {
        let sentence = "Hoa hồng Đà Lạt tươi mỗi ngày, giao tận nơi trong nội thành. ";
        let para = sentence.repeat(60); // ~3.700 ký tự, 1 đoạn văn
        let doc = format!("{para}\n\n{para}");
        let chunks = split("FAQ", &doc);
        assert!(chunks.len() >= 6, "{}", chunks.len());
        for c in &chunks {
            assert!(len(&c.content) <= MAX_CHUNK, "{}", len(&c.content));
            assert!(
                c.content.ends_with('.'),
                "cắt giữa câu: {:?}",
                &c.content[c.content.len() - 20..]
            );
        }
        let total: usize = chunks.iter().map(|c| len(&c.content)).sum();
        assert!(total >= len(&para) * 2 - 200);
    }

    #[test]
    fn short_paragraphs_are_grouped() {
        let doc = (1..=50)
            .map(|i| format!("Hỏi {i}: Có giao không?\nĐáp: Có."))
            .collect::<Vec<_>>()
            .join("\n\n");
        let chunks = split("FAQ", &doc);
        assert!(chunks.len() < 5);
        assert!(chunks.iter().all(|c| len(&c.content) <= MAX_CHUNK));
    }

    #[test]
    fn empty_doc_has_no_chunk() {
        assert!(split("Trống", "\n\n  \n").is_empty());
    }
}
