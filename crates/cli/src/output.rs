/// Untrusted text is never written raw to a terminal. Newlines are escaped to keep one line.
/// Never use this for JSON output; pass raw values to `json_value`.
#[cfg(test)]
pub fn escape_human(input: &str) -> String {
    let mut safe = String::with_capacity(input.len());
    for c in input.chars() {
        match c {
            '\n' => safe.push_str("\\n"),
            '\r' => safe.push_str("\\r"),
            '\t' => safe.push_str("\\t"),
            '\\' => safe.push_str("\\\\"),
            '\u{0000}'..='\u{001f}'
            | '\u{007f}'..='\u{009f}'
            | '\u{200e}'..='\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2066}'..='\u{2069}' => {
                safe.push_str(&format!("\\u{{{:X}}}", c as u32));
            }
            _ => safe.push(c),
        }
    }
    safe
}

/// Same as `escape_human` but keeps newlines, tabs and backslashes for multi-line output.
pub fn escape_human_multiline(text: &str) -> String {
    let mut safe = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\n' | '\t' => safe.push(c),
            '\u{200e}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' => {
                safe.push_str(&format!("\\u{{{:X}}}", c as u32));
            }
            c if c.is_control() => safe.push_str(&format!("\\u{{{:X}}}", c as u32)),
            _ => safe.push(c),
        }
    }
    safe
}

pub fn json_value<T: serde::Serialize>(value: &T) -> Result<String, serde_json::Error> {
    let json = serde_json::to_string(value)?;
    // serde_json escapes C0, while C1 and bidi controls stay raw UTF-8.
    let mut safe = String::with_capacity(json.len());
    for c in json.chars() {
        if c.is_control()
            || matches!(
                c,
                '\u{200e}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
            )
        {
            safe.push_str(&format!("\\u{:04X}", c as u32));
        } else {
            safe.push(c);
        }
    }
    Ok(safe)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizes_terminal_sequences_and_direction_changes_in_human_output() {
        let unsafe_text = "こんにちは\u{1b}[31m\r上書き\n次\t\u{85}\u{202e}etc\\a";
        let sanitized = escape_human(unsafe_text);
        assert_eq!(
            sanitized,
            "こんにちは\\u{1B}[31m\\r上書き\\n次\\t\\u{85}\\u{202E}etc\\\\a"
        );
        assert!(!sanitized.chars().any(|c| c.is_control()));
    }

    #[test]
    fn multiline_output_keeps_layout_and_escapes_other_controls() {
        let text = "<p a=\"\\\">\n\t日本語\r\u{1b}[2J\u{85}\u{7f}\u{200e}\u{202e}\u{2066}</p>";
        assert_eq!(
            escape_human_multiline(text),
            "<p a=\"\\\">\n\t日本語\\u{D}\\u{1B}[2J\\u{85}\\u{7F}\\u{200E}\\u{202E}\\u{2066}</p>"
        );
    }

    #[test]
    fn json_preserves_original_data_with_json_escapes() {
        let value = serde_json::json!({ "text": "生\u{1b}[2J\n続き\u{009b}\u{202e}" });
        let json = json_value(&value).unwrap();
        assert!(!json.contains('\u{1b}'));
        assert!(!json.contains('\u{009b}'));
        assert!(!json.contains('\u{202e}'));
        assert!(json.contains("\\u001b"));
        assert!(json.contains("\\u009B"));
        assert!(json.contains("\\u202E"));
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&json).unwrap()["text"],
            "生\u{1b}[2J\n続き\u{009b}\u{202e}"
        );
    }
}
