//! pinohub's own messages from the server, as notifications on a PC: a clip someone sent and the test
//! message. The same words as Android (push/Messages.kt). A PC notification has no buttons: the clip
//! is copied or saved on the Clip screen. A text from the user's own other device goes on the clipboard
//! without a notification (`clipsync`).

use serde_json::Value;

/// A notification to show.
#[derive(Debug, PartialEq)]
pub struct Notice {
    pub title: String,
    pub body: String,
}

/// What to show for a message to pinohub (`app == "pinohub"`); `None`: nothing (a clip sent from this
/// PC, a clip taken back, a type this version does not know).
pub fn notice(data: &Value, own_device: &str, login: &str) -> Option<Notice> {
    match data.get("type").and_then(Value::as_str)? {
        "test" => Some(Notice {
            title: "pinohub".into(),
            body: "サーバーからの通知を受け取りました".into(),
        }),
        "clip" => clip(data.get("clip")?, own_device, login),
        _ => None,
    }
}

fn clip(c: &Value, own_device: &str, login: &str) -> Option<Notice> {
    let s = |k: &str| c.get(k).and_then(Value::as_str).unwrap_or("");
    if s("id").is_empty() {
        return None;
    }
    if !own_device.is_empty() && s("fromDevice") == own_device {
        return None;
    }
    if is_synced_text(c, own_device, login) {
        return None;
    }
    let title = if !login.is_empty() && s("from") == login {
        // The user's other device: by its name when the server says it
        match s("fromDeviceName") {
            "" => "他のデバイスから".to_owned(),
            name => format!("{name} から"),
        }
    } else {
        let name = if s("fromName").is_empty() {
            s("from")
        } else {
            s("fromName")
        };
        format!("{name} から")
    };
    let body = match (s("kind"), c.get("text").and_then(Value::as_str)) {
        ("text", Some(text)) => text.chars().take(500).collect(),
        ("text", None) => "テキスト".to_owned(),
        _ if !s("name").is_empty() => s("name").to_owned(),
        ("image", _) => "画像".to_owned(),
        _ => "ファイル".to_owned(),
    };
    Some(Notice { title, body })
}

/// The clip of a message about a text which came without it (a large one): its text is read before the notification,
/// so that it shows as a small one's does.
pub fn textless(data: &Value) -> Option<&Value> {
    let clip = data.get("clip")?;
    (data["type"] == "clip" && clip["kind"] == "text" && !clip["text"].is_string()).then_some(clip)
}

/// The message of [`textless`] with the text which was read.
pub fn with_text(data: &Value, text: String) -> Value {
    let mut data = data.clone();
    data["clip"]["text"] = text.into();
    data
}

/// A text the user copied on another of their devices: it goes on this PC's clipboard, with no notification.
pub fn is_synced_text(c: &Value, own_device: &str, login: &str) -> bool {
    let s = |k: &str| c.get(k).and_then(Value::as_str).unwrap_or("");
    !login.is_empty()
        && s("from") == login
        && s("kind") == "text"
        && !s("id").is_empty()
        && (own_device.is_empty() || s("fromDevice") != own_device)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn msg(clip: Value) -> Value {
        json!({"type": "clip", "clip": clip})
    }

    #[test]
    fn a_large_text_shows_as_a_small_one_once_read() {
        let large =
            msg(json!({"id": "1", "from": "bob", "fromName": "Bob", "kind": "text", "text": null}));
        assert!(textless(&large).is_some());
        let read = with_text(&large, "長い".repeat(600));
        assert!(textless(&read).is_none());
        assert_eq!(
            notice(&read, "me", "alice").unwrap().body,
            "長い".repeat(250)
        );
        // Nothing to read: a text which came with the message, a file, another message
        for other in [
            msg(json!({"id": "1", "kind": "text", "text": "hi"})),
            msg(json!({"id": "1", "kind": "file"})),
            json!({"type": "clip_deleted", "id": "1"}),
        ] {
            assert!(textless(&other).is_none(), "{other}");
        }
    }

    #[test]
    fn the_test_message_is_shown() {
        let n = notice(&json!({"type": "test"}), "me", "alice").unwrap();
        assert_eq!(n.title, "pinohub");
    }

    #[test]
    fn a_clip_says_who_and_what() {
        let text = msg(
            json!({"id": "1", "from": "bob", "fromName": "Bob", "fromDevice": "x", "kind": "text", "text": "hi"}),
        );
        assert_eq!(
            notice(&text, "me", "alice"),
            Some(Notice {
                title: "Bob から".into(),
                body: "hi".into()
            })
        );
        let file = msg(
            json!({"id": "2", "from": "alice", "fromDevice": "phone", "kind": "file", "name": "a.pdf"}),
        );
        assert_eq!(
            notice(&file, "me", "alice"),
            Some(Notice {
                title: "他のデバイスから".into(),
                body: "a.pdf".into()
            })
        );
        // The device's name, when the server says it
        let named = msg(
            json!({"id": "5", "from": "alice", "fromDevice": "phone", "fromDeviceName": "Pixel 9a", "kind": "file", "name": "a.pdf"}),
        );
        assert_eq!(
            notice(&named, "me", "alice").unwrap().title,
            "Pixel 9a から"
        );
        let image = msg(json!({"id": "3", "from": "bob", "kind": "image", "name": ""}));
        assert_eq!(notice(&image, "me", "alice").unwrap().body, "画像");
        assert_eq!(notice(&image, "me", "alice").unwrap().title, "bob から");
        let long = msg(json!({"id": "4", "from": "bob", "kind": "text", "text": "あ".repeat(600)}));
        assert_eq!(
            notice(&long, "me", "alice").unwrap().body.chars().count(),
            500
        );
    }

    #[test]
    fn a_text_from_my_other_device_is_not_shown() {
        let c = json!({"id": "1", "from": "alice", "fromDevice": "phone", "kind": "text", "text": "hi"});
        assert!(is_synced_text(&c, "me", "alice"));
        assert_eq!(notice(&msg(c), "me", "alice"), None);
        // A friend's text is shown, and not put on the clipboard
        let c = json!({"id": "2", "from": "bob", "fromDevice": "x", "kind": "text", "text": "hi"});
        assert!(!is_synced_text(&c, "me", "alice"));
        assert!(notice(&msg(c), "me", "alice").is_some());
        // Not before the login is known
        let c = json!({"id": "3", "from": "alice", "fromDevice": "phone", "kind": "text", "text": "hi"});
        assert!(!is_synced_text(&c, "me", ""));
    }

    #[test]
    fn nothing_for_own_clips_and_other_messages() {
        let own = msg(
            json!({"id": "1", "from": "alice", "fromDevice": "me", "kind": "text", "text": "hi"}),
        );
        assert_eq!(notice(&own, "me", "alice"), None);
        assert_eq!(
            notice(&json!({"type": "clip_deleted", "id": "1"}), "me", "alice"),
            None
        );
        assert_eq!(notice(&json!({"type": "later"}), "me", "alice"), None);
        assert_eq!(notice(&msg(json!({"kind": "text"})), "me", "alice"), None);
    }
}
