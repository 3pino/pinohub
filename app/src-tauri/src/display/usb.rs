//! Whether a device with USB debugging is joined to this PC. Such a device has an "ADB interface" (the one adb
//! itself looks for), and it is there only while the cable is in and debugging is on. Asking the OS for it needs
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

/// The ADB interfaces that are there now (`1-2:1.1 HA2PPYVH`: where it is plugged in, and the device's number).
#[cfg(not(windows))]
pub fn adb_interfaces() -> Vec<String> {
    interfaces_in(std::path::Path::new("/sys/bus/usb/devices"))
}

/// [adb_interfaces] of the devices that `root` lists, as sysfs does.
#[cfg(not(windows))]
fn interfaces_in(root: &std::path::Path) -> Vec<String> {
    let read = |path: std::path::PathBuf| {
        std::fs::read_to_string(path)
            .map(|text| text.trim().to_string())
            .unwrap_or_default()
    };
    let Ok(entries) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    let mut found: Vec<String> = entries
        .filter_map(|entry| {
            let name = entry.ok()?.file_name().into_string().ok()?;
            // An interface is `<device>:<configuration>.<interface>`
            let (device, _) = name.split_once(':')?;
            let is = |file: &str, value: &str| read(root.join(&name).join(file)) == value;
            // adb's class, subclass and protocol (adb.h: ADB_CLASS, ADB_SUBCLASS, ADB_PROTOCOL)
            let adb = is("bInterfaceClass", "ff")
                && is("bInterfaceSubClass", "42")
                && is("bInterfaceProtocol", "01");
            adb.then(|| format!("{name} {}", read(root.join(device).join("serial"))))
        })
        .collect();
    found.sort();
    found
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

    #[cfg(not(windows))]
    #[test]
    fn the_adb_interfaces_are_found_by_their_class() {
        let root = std::env::temp_dir().join(format!("pinohub-usb-{}", std::process::id()));
        let put = |dir: &str, files: &[(&str, &str)]| {
            std::fs::create_dir_all(root.join(dir)).unwrap();
            for (name, value) in files {
                std::fs::write(root.join(dir).join(name), format!("{value}\n")).unwrap();
            }
        };
        let interface = |class: &'static str, subclass: &'static str| {
            [
                ("bInterfaceClass", class),
                ("bInterfaceSubClass", subclass),
                ("bInterfaceProtocol", "01"),
            ]
        };
        put("1-2", &[("serial", "HA2PPYVH")]);
        put("1-2:1.0", &interface("ff", "ff"));
        put("1-2:1.1", &interface("ff", "42"));
        put("1-3:1.0", &interface("08", "06"));
        assert_eq!(interfaces_in(&root), list(&["1-2:1.1 HA2PPYVH"]));
        std::fs::remove_dir_all(&root).unwrap();
        assert!(interfaces_in(&root).is_empty());
    }

    #[test]
    fn the_list_of_names_is_cut_at_the_zeros() {
        let text = "ab\0cd\0\0".encode_utf16().collect::<Vec<u16>>();
        assert_eq!(names(&text), vec!["ab".to_string(), "cd".to_string()]);
        assert!(names(&[0, 0]).is_empty());
    }
}
