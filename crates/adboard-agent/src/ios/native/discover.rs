//! Finding iPhones on USB without Python: Apple's USB service (usbmuxd) lists the phones, and lockdown answers
//! a few questions (name, model, iOS version) without a pairing.

use super::super::pmd3::UsbPhone;
use idevice::{
    lockdown::LockdownClient,
    usbmuxd::{Connection, UsbmuxdAddr, UsbmuxdConnection},
    IdeviceService,
};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

/// What lockdown told us about a phone, kept so the 3-second poll does not ask again.
/// (name, model, iOS version)
type Info = (String, String, String);

fn known() -> &'static Mutex<HashMap<String, Info>> {
    static KNOWN: OnceLock<Mutex<HashMap<String, Info>>> = OnceLock::new();
    KNOWN.get_or_init(Default::default)
}

fn text(v: Result<plist::Value, idevice::IdeviceError>) -> String {
    v.ok()
        .and_then(|v| v.as_string().map(str::to_owned))
        .unwrap_or_default()
}

/// The phones on USB. `trusted` is true when Apple's USB service holds a pairing record for the phone.
pub async fn list_usb() -> Result<Vec<UsbPhone>, String> {
    let mut mux = UsbmuxdConnection::default()
        .await
        .map_err(|e| format!("Apple's USB service (usbmuxd) is not reachable: {e:?}"))?;
    let devices = mux
        .get_devices()
        .await
        .map_err(|e| format!("cannot list the USB devices: {e:?}"))?;
    let mut out = Vec::new();
    for device in devices
        .into_iter()
        .filter(|d| d.connection_type == Connection::Usb)
    {
        let trusted = mux.get_pair_record(&device.udid).await.is_ok();
        let cached = known()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&device.udid)
            .cloned();
        let (name, product_type, version) = match cached {
            Some(info) if !info.2.is_empty() => info,
            _ => {
                let provider = device.to_provider(UsbmuxdAddr::default(), "ADBoard");
                let info = match tokio::time::timeout(
                    Duration::from_secs(5),
                    LockdownClient::connect(&provider),
                )
                .await
                {
                    Ok(Ok(mut lockdown)) => (
                        text(lockdown.get_value(Some("DeviceName"), None).await),
                        text(lockdown.get_value(Some("ProductType"), None).await),
                        text(lockdown.get_value(Some("ProductVersion"), None).await),
                    ),
                    _ => Default::default(),
                };
                known()
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(device.udid.clone(), info.clone());
                info
            }
        };
        out.push(UsbPhone {
            udid: device.udid,
            name: if name.is_empty() {
                "iPhone".into()
            } else {
                name
            },
            product_type,
            version,
            trusted,
        });
    }
    Ok(out)
}
