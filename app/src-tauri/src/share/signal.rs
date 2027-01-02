//! What devices say to each other through the server (its `peer` messages), to ask for and give approval. The same
//! as the Kotlin side (ShareSignal.kt). Nothing of it is trusted: `node` and `to` are the stable IDs of the tailnet
//! nodes, which each side looks up in its own list, and the connection is proven with the certificates.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// `node` is the sender's.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "share", rename_all = "lowercase")]
pub enum Signal {
    /// Asks the node `to` to be controlled from here, by the holder of `cert`. Sent to every connected device until
    /// it is known which one that node is. `add` is new each time the user adds the device, so that a target can
    /// stay quiet about an addition it has refused, and ask about a later one.
    Request {
        node: String,
        to: String,
        cert: String,
        add: String,
    },
    /// The target shows the question to its user.
    Pending {
        node: String,
    },
    /// `peer` is the node which asked.
    Approved {
        node: String,
        cert: String,
        peer: String,
    },
    Denied {
        node: String,
    },
    /// The sender took its approval back, or no longer controls.
    Removed {
        node: String,
    },
}

impl Signal {
    pub fn read(data: &Value) -> Option<Signal> {
        serde_json::from_value(data.clone()).ok()
    }

    pub fn data(&self) -> Value {
        serde_json::to_value(self).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_signals_are_written_as_the_other_side_reads_them() {
        let request = Signal::Request {
            node: "n1".into(),
            to: "n2".into(),
            cert: "AAAA".into(),
            add: "0f".into(),
        };
        let data = serde_json::json!(
            {"share": "request", "node": "n1", "to": "n2", "cert": "AAAA", "add": "0f"}
        );
        assert_eq!(request.data(), data);
        assert_eq!(Signal::read(&data), Some(request));
        assert_eq!(
            Signal::read(&serde_json::json!({"share": "denied", "node": "n2"})),
            Some(Signal::Denied { node: "n2".into() })
        );
        assert_eq!(Signal::read(&serde_json::json!({"share": "other"})), None);
        assert_eq!(Signal::read(&serde_json::json!(1)), None);
    }
}
