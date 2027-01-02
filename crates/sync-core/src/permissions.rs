//! A file's permissions are compared apart from its content, and bit by bit: what this device
//! changed since both sides agreed keeps its value, and the others take the server's. A bit has
//! only two values, so two changes of permissions never conflict.
//!
//! `here`, `mine`, `target` and `shown` are modes of `0o777`.

use pinohub_sync_protocol::rules::{with_execute, Permissions};
use pinohub_sync_protocol::Content;

use crate::db::BaseEntry;

pub(crate) const EXECUTE: u32 = 0o111;

/// The owner's execute permission: with an ACL the group's bits are its mask.
pub(crate) fn executes(mode: u32) -> bool {
    mode & 0o100 != 0
}

/// The bits of the file here which this device changed since both sides agreed.
pub(crate) fn changed_here(here: u32, base: Option<&BaseEntry>) -> u32 {
    match base.filter(|b| !b.dir) {
        Some(BaseEntry {
            mode: Some(was), ..
        }) => here ^ was,
        // A record without a mode tells of the execute permission only. The other differences
        // from the server, if any, were there before: they stay.
        Some(b) if executes(here) != b.executable => EXECUTE,
        _ => 0,
    }
}

/// What the file here is to have when it takes the server's.
pub(crate) fn target(here: u32, mine: u32, server: &Content) -> u32 {
    match server.mode {
        Some(theirs) => (here & mine) | (theirs & !mine),
        // only the execute permission is known of it
        None if mine & EXECUTE != 0 => here,
        None => with_execute(here, server.executable),
    }
}

/// What is sent of a file whose permissions are `target`. `server`: the live file there; None: the
/// file is new to it. `base`: whether both had agreed on the file.
pub(crate) fn sent(target: u32, mine: u32, base: bool, server: Option<&Content>) -> Permissions {
    let says = match server {
        None => true,
        Some(c) => c.mode.is_some() || (base && mine != 0),
    };
    Permissions {
        executable: executes(target),
        mode: says.then_some(target),
    }
}

/// Whether the server lacks something of what this device changed.
pub(crate) fn unsent(target: u32, mine: u32, base: Option<&BaseEntry>, server: &Content) -> bool {
    match server.mode {
        Some(theirs) => (target ^ theirs) & mine != 0,
        None => {
            mine != 0
                && (base.is_some_and(|b| b.mode.is_some()) || executes(target) != server.executable)
        }
    }
}

/// What is recorded of a file which took the server's permissions, was to get `target` and shows
/// `shown`: what it shows, so that what the storage did not take is not sent as a change. The bits
/// of this device's which the server has yet to get are recorded the other way round, so that the
/// next cycle sees them as changed here.
pub(crate) fn agreed(shown: u32, target: u32, mine: u32, server: &Content) -> u32 {
    let lacking = match server.mode {
        Some(theirs) => target ^ theirs,
        None if executes(target) == server.executable => !EXECUTE,
        None => !0,
    };
    (shown ^ (mine & lacking & !(target ^ shown))) & 0o777
}

#[cfg(test)]
mod tests {
    use super::*;

    fn server(mode: Option<u32>, executable: bool) -> Content {
        Content {
            hash: String::new(),
            size: 0,
            executable: mode.map_or(executable, executes),
            mode,
            modified_ms: 0,
            edited_ms: None,
        }
    }

    fn base(mode: Option<u32>, executable: bool) -> BaseEntry {
        BaseEntry {
            dir: false,
            hash: String::new(),
            executable,
            mode,
            version: String::new(),
            synced_ms: 0,
        }
    }

    #[test]
    fn a_bit_changed_here_keeps_its_value() {
        let was = base(Some(0o644), false);
        // here the group got to write, there the others lost reading
        let mine = changed_here(0o664, Some(&was));
        assert_eq!(mine, 0o020);
        let theirs = server(Some(0o640), false);
        let target = target(0o664, mine, &theirs);
        assert_eq!(target, 0o660);
        assert!(unsent(target, mine, Some(&was), &theirs));
        assert_eq!(agreed(target, target, mine, &theirs), 0o640);
        // both made the same change: nothing is left to send
        let same = server(Some(0o664), false);
        assert!(!unsent(0o664, mine, Some(&was), &same));
        assert_eq!(agreed(0o664, 0o664, mine, &same), 0o664);
    }

    #[test]
    fn a_record_without_a_mode_tells_of_execute_only() {
        let was = base(None, false);
        assert_eq!(changed_here(0o666, Some(&was)), 0);
        assert_eq!(changed_here(0o777, Some(&was)), EXECUTE);
        // the server has none either: the file stays as it is
        let none = server(None, false);
        assert_eq!(target(0o666, 0, &none), 0o666);
        assert!(!unsent(0o666, 0, Some(&was), &none));
        assert_eq!(agreed(0o666, 0o666, 0, &none), 0o666);
        // the server has one: the file takes it
        assert_eq!(target(0o666, 0, &server(Some(0o600), false)), 0o600);
    }

    #[test]
    fn a_change_which_the_server_lacks_is_still_seen_after_it_took_content() {
        // here 600 was set, there only the content changed, and the server knows of no mode
        let was = base(Some(0o664), false);
        let mine = changed_here(0o600, Some(&was));
        let none = server(None, false);
        assert_eq!(target(0o600, mine, &none), 0o600);
        let record = base(Some(agreed(0o600, 0o600, mine, &none)), false);
        assert_eq!(changed_here(0o600, Some(&record)), mine);
        // the execute permission likewise
        let mine = changed_here(0o764, Some(&was));
        let record = base(Some(agreed(0o764, 0o764, mine, &none)), false);
        assert_eq!(changed_here(0o764, Some(&record)), mine);
        assert!(unsent(0o764, mine, Some(&record), &none));
    }

    #[test]
    fn what_the_storage_did_not_take_is_not_sent() {
        let was = base(Some(0o644), false);
        let theirs = server(Some(0o666), false);
        // it was to be 666 and stayed 644
        let record = base(Some(agreed(0o644, 0o666, 0, &theirs)), false);
        assert_eq!(changed_here(0o644, Some(&record)), 0);
        assert_eq!(changed_here(0o644, Some(&was)), 0);
    }

    #[test]
    fn a_mode_is_sent_when_it_says_something() {
        let none = server(None, false);
        let some = server(Some(0o644), false);
        // a new file
        assert_eq!(sent(0o600, 0, false, None).mode, Some(0o600));
        // content alone, of a file whose permissions no device set
        assert_eq!(sent(0o600, 0, true, Some(&none)).mode, None);
        assert_eq!(sent(0o600, 0o064, true, Some(&none)).mode, Some(0o600));
        assert_eq!(sent(0o644, 0, true, Some(&some)).mode, Some(0o644));
        // joined with a file which can be executed
        assert_eq!(sent(0o755, EXECUTE, false, Some(&none)).mode, None);
        assert!(sent(0o755, EXECUTE, false, Some(&none)).executable);
    }
}
