//! Windows timeout detection and recovery (TDR) check for the host GPU,
//! read once when the Vulkan backend starts.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Tdr {
    pub(crate) level: Option<u32>,
    pub(crate) delay: Option<u32>,
    pub(crate) ddi_delay: Option<u32>,
}

const KEY: &str = r"SYSTEM\CurrentControlSet\Control\GraphicsDrivers";

impl Tdr {
    pub(crate) fn read() -> Self {
        Self {
            level: dword("TdrLevel"),
            delay: dword("TdrDelay"),
            ddi_delay: dword("TdrDdiDelay"),
        }
    }

    pub(crate) fn warning(&self) -> Option<&'static [&'static str]> {
        match self.level {
            Some(0) => Some(&[
                "WARNING: WINDOWS TDR LEVEL IS 0 (OFF)",
                "A SLOW GPU FRAME WILL FREEZE YOUR DESKTOP",
                "DELETE TdrLevel OR SET IT TO 3 IN REGISTRY",
            ]),
            Some(1) => Some(&[
                "WARNING: WINDOWS TDR LEVEL IS 1 (BSOD)",
                "A GPU TIMEOUT WILL BLUESCREEN WINDOWS",
                "DELETE TdrLevel OR SET IT TO 3 IN REGISTRY",
            ]),
            _ => None,
        }
    }
}

#[cfg(windows)]
fn dword(name: &str) -> Option<u32> {
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RegGetValueW};
    let key: Vec<u16> = KEY.encode_utf16().chain(std::iter::once(0)).collect();
    let name: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    let mut value = 0u32;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: NUL-terminated UTF-16 strings outlive the call; value is a 4-byte DWORD out-buffer.
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            (&raw mut value).cast(),
            &mut size,
        )
    };
    (status == ERROR_SUCCESS).then_some(value)
}

#[cfg(not(windows))]
fn dword(_name: &str) -> Option<u32> {
    None
}

fn shown(value: Option<u32>) -> String {
    value.map_or_else(|| "default".to_owned(), |v| v.to_string())
}

pub(crate) fn log() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let tdr = Tdr::read();
        eprintln!(
            "vkback: GPU timeout detection (TdrLevel={}, TdrDelay={}, TdrDdiDelay={})",
            shown(tdr.level),
            shown(tdr.delay),
            shown(tdr.ddi_delay)
        );
        if let Some(lines) = tdr.warning() {
            eprintln!("vkback: WARNING - {}", lines.join("; "));
            crate::present::start_notice::add(lines);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn level(level: Option<u32>) -> Tdr {
        Tdr { level, ..Tdr::default() }
    }

    #[test]
    fn off_and_bugcheck_warn() {
        assert!(level(Some(0)).warning().is_some_and(|l| l[0].contains("0")));
        assert!(level(Some(1)).warning().is_some_and(|l| l[0].contains("1")));
    }

    #[test]
    fn recovery_and_default_do_not_warn() {
        for l in [None, Some(2), Some(3)] {
            assert_eq!(level(l).warning(), None);
        }
    }

    #[test]
    fn missing_value_reads_as_default() {
        assert_eq!(dword("VkbTestNoSuchValue"), None);
    }

    #[test]
    fn shown_names_default() {
        assert_eq!(shown(None), "default");
        assert_eq!(shown(Some(60)), "60");
    }
}
