//! Whether a device with USB debugging is joined to this PC. Windows gives such a device an "ADB interface" (the
//! one adb itself looks for), and it is there only while the cable is in and debugging is on. Asking for it needs
//! neither adb nor its server.

/// What the look at the interfaces found, compared with the look before.
#[derive(Debug, PartialEq, Eq)]
pub enum Change {
    /// An interface that was not there is there now.
    Arrived,
    /// The last interface is gone.
    Gone,
    Nothing,
}

pub fn change(before: &[String], now: &[String]) -> Change {
    if now.iter().any(|name| !before.contains(name)) {
        Change::Arrived
    } else if !before.is_empty() && now.is_empty() {
        Change::Gone
    } else {
        Change::Nothing
    }
}

/// The names of the ADB interfaces that are there now (`\\?\USB#VID_17EF&PID_7FE2&MI_01#...`).
#[cfg(windows)]
pub fn adb_interfaces() -> Vec<String> {
    use windows_sys::core::GUID;
    use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
        CM_Get_Device_Interface_ListW, CM_Get_Device_Interface_List_SizeW, CR_SUCCESS,
    };
    // The interface class adb uses for every device (usb_windows.cpp: GUID_DEVINTERFACE_ADB)
    const ADB: GUID = GUID {
        data1: 0xF72F_E0D4,
        data2: 0xCBCB,
        data3: 0x407D,
        data4: [0x88, 0x14, 0x9E, 0xD6, 0x73, 0xD0, 0xDD, 0x6B],
    };
    // 0: only the interfaces that are there now (CM_GET_DEVICE_INTERFACE_LIST_PRESENT)
    const PRESENT: u32 = 0;
    // SAFETY: the buffer is as long as the call said it must be
    unsafe {
        let mut length = 0u32;
        if CM_Get_Device_Interface_List_SizeW(&mut length, &ADB, std::ptr::null(), PRESENT)
            != CR_SUCCESS
            || length <= 1
        {
            return Vec::new();
        }
        let mut buffer = vec![0u16; length as usize];
        if CM_Get_Device_Interface_ListW(
            &ADB,
            std::ptr::null(),
            buffer.as_mut_ptr(),
            length,
            PRESENT,
        ) != CR_SUCCESS
        {
            return Vec::new();
        }
        names(&buffer)
    }
}

#[cfg(not(windows))]
pub fn adb_interfaces() -> Vec<String> {
    Vec::new()
}

/// The strings of a list that ends each with a 0 and the whole with another.
fn names(buffer: &[u16]) -> Vec<String> {
    buffer
        .split(|c| *c == 0)
        .filter(|part| !part.is_empty())
        .map(String::from_utf16_lossy)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(names: &[&str]) -> Vec<String> {
        names.iter().map(|n| n.to_string()).collect()
    }

    #[test]
    fn a_new_interface_is_an_arrival_and_the_last_one_going_is_gone() {
        assert_eq!(change(&[], &list(&["a"])), Change::Arrived);
        assert_eq!(change(&list(&["a"]), &list(&["a", "b"])), Change::Arrived);
        // One that stays, and one that goes while another stays: nothing to say
        assert_eq!(change(&list(&["a"]), &list(&["a"])), Change::Nothing);
        assert_eq!(change(&list(&["a", "b"]), &list(&["a"])), Change::Nothing);
        assert_eq!(change(&list(&["a"]), &[]), Change::Gone);
        assert_eq!(change(&[], &[]), Change::Nothing);
        // A device that left and another that came in the same moment is an arrival
        assert_eq!(change(&list(&["a"]), &list(&["b"])), Change::Arrived);
    }

    #[test]
    fn the_list_of_names_is_cut_at_the_zeros() {
        let text = "ab\0cd\0\0".encode_utf16().collect::<Vec<u16>>();
        assert_eq!(names(&text), vec!["ab".to_string(), "cd".to_string()]);
        assert!(names(&[0, 0]).is_empty());
    }
}
